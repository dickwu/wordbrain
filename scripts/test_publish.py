"""Exercise release guards and version commits in disposable local Git repos."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


PUBLISH = Path(__file__).with_name("publish.sh")


class PublishTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="wordbrain-publish-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / "repo"
        self.root.mkdir()
        (self.root / "scripts").mkdir()
        (self.root / "src-tauri").mkdir()
        shutil.copy(PUBLISH, self.root / "scripts/publish.sh")
        for name in ("package.json", "src-tauri/tauri.conf.json"):
            (self.root / name).write_text(json.dumps({"version": "1.0.0"}) + "\n")
        (self.root / "src-tauri/Cargo.toml").write_text(
            '[package]\nname = "wordbrain"\nversion = "1.0.0"\n'
        )
        (self.root / "src-tauri/Cargo.lock").write_text('version = "1.0.0"\n')
        self.env = dict(os.environ)
        self.env.update({
            "GIT_AUTHOR_NAME": "Release test", "GIT_AUTHOR_EMAIL": "test@example.invalid",
            "GIT_COMMITTER_NAME": "Release test", "GIT_COMMITTER_EMAIL": "test@example.invalid",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
        })
        self.git("init", "-b", "main")
        self.git("add", ".")
        self.git("commit", "-m", "Provide a disposable release fixture")
        self.remote = Path(self.temp.name) / "remote.git"
        self.git("init", "--bare", str(self.remote))
        self.git("remote", "add", "origin", str(self.remote))
        self.git("push", "-u", "origin", "main")
        fake_bin = Path(self.temp.name) / "bin"
        fake_bin.mkdir()
        # Only package tools are stubbed; all Git commits, tags, and pushes use
        # disposable real repositories. Production Rust locking is checked separately.
        (fake_bin / "cargo").write_text(
            '#!/bin/sh\nif [ "$1" = update ]; then\n'
            'sed -n \'s/^version = /version = /p\' Cargo.toml > Cargo.lock\nfi\n'
        )
        (fake_bin / "bun").write_text('#!/bin/sh\nexit 0\n')
        for tool in fake_bin.iterdir():
            tool.chmod(0o755)
        self.env["PATH"] = str(fake_bin) + os.pathsep + self.env["PATH"]

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.root, env=self.env, text=True,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True,
        ).stdout.strip()

    def publish(self, version):
        return subprocess.run(
            ["bash", "scripts/publish.sh", version, "--ci"], cwd=self.root,
            env=self.env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )

    def assert_untouched_failure(self, version):
        before = self.git("rev-parse", "HEAD")
        result = self.publish(version)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertEqual(self.git("rev-parse", "HEAD"), before, result.stdout)
        self.assertEqual(self.git("status", "--porcelain"), "", result.stdout)

    def test_existing_local_tag_does_not_edit_or_commit(self):
        self.git("tag", "v1.1.0")
        self.assert_untouched_failure("1.1.0")

    def test_existing_remote_tag_does_not_edit_or_commit(self):
        self.git("tag", "v1.1.0")
        self.git("push", "origin", "v1.1.0")
        self.git("tag", "-d", "v1.1.0")
        self.assert_untouched_failure("1.1.0")

    def test_older_version_does_not_edit_or_commit(self):
        self.assert_untouched_failure("0.9.0")

    def test_release_commits_lock_and_decision_record(self):
        result = self.publish("1.1.0")
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.root / "src-tauri/Cargo.lock").read_text(), 'version = "1.1.0"\n')
        message = self.git("log", "-1", "--format=%B")
        self.assertIn("Constraint:", message)
        self.assertIn("Tested:", message)
        self.assertEqual(self.git("status", "--porcelain"), "")
        remote_head = self.git("ls-remote", "origin", "refs/heads/main").split()[0]
        self.assertEqual(remote_head, self.git("rev-parse", "HEAD"))


if __name__ == "__main__":
    unittest.main()
