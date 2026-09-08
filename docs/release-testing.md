# WordBrain release validation

Run releases from a clean, reviewed checkout. `scripts/publish.sh <new-version> --ci`
updates app/Tauri/Cargo versions and Cargo.lock, commits the version decision,
and pushes the branch and tag atomically. GitHub Actions builds all three desktop
platforms, publishes the release, and triggers the Homebrew cask update.

## Before tagging

```bash
bun install --frozen-lockfile
bun run format:check
bun run test
bunx tsc --noEmit
bun run build
python3 scripts/test_publish.py
bash -n scripts/publish.sh
cd src-tauri
cargo fmt --check
cargo check --locked
cargo test --locked
```

The publish regression tests use disposable local Git repositories. They verify
that duplicate local/remote tags and older versions leave files and commits
untouched, and that a successful version commit includes the refreshed lockfile.
Their package tools are stubs; the real locked Cargo checks above remain required.

For desktop acceptance, launch a debug build with `WORDBRAIN_DATA_DIR` pointing at
a disposable directory. Verify first launch, legacy migration, persisted review
and practice sessions, offline answers, and restart behavior using the scenarios
in [the memory test specification](wordbrain-memory-test-spec.md). Do not point a
development migration at a user's live database.

## Signing and updater checks

Keep the existing signing key. GitHub's `TAURI_SIGNING_PRIVATE_KEY` secret contains
the key file's raw contents; do not add another base64 layer or print private keys
to logs. The public key in `tauri.conf.json` must continue matching existing installs.

`bundle.createUpdaterArtifacts: true` generates updater signatures alongside
bundles. The published manifest currently supports macOS, with `darwin-aarch64`
and `darwin-x86_64` pointing to the same universal `.app.tar.gz`. Windows MSI and
Linux DEB/AppImage downloads remain available. See [Tauri's updater documentation](https://v2.tauri.app/plugin/updater/).

Use `scripts/test-updater.sh` only after checking its seed/target arguments and
local artifact paths. It can check key parity and a signing fixture when local
key tooling is available; it does not establish that an installed app downloaded,
verified, installed, and restarted into the published release.

## After tagging

1. Watch the `release` run for the exact new tag and commit. All macOS universal,
   Windows, and Linux build jobs and the publish job must succeed.
2. Download `latest.json` from that release and check the version, nonempty macOS
   signatures, and URLs resolving to the same release's updater artifact.
3. Verify the release contains a universal DMG, app archive/signature, Windows MSI,
   Linux DEB, and AppImage. Do not infer successful publication from a pushed tag.
4. Watch `Update Homebrew Cask`; verify `dickwu/homebrew-tap/Casks/wordbrain.rb`
   has the new version and the published DMG's SHA-256.
5. Record whether an actual in-app install/restart was tested. Keep manifest,
   signature, and installation evidence distinct.

For a failed build before publication, repair the branch and retry only when the
workflow still builds the intended commit. Never move an already published tag.
After the new app has written to `wordbrain-v2.db`, use a forward fix; restoring
the old database would discard subsequent learning data.
