//! SRS persistence tests for full-card scheduling, legacy migration, and the
//! redesigned separation between memory evidence and manual familiarity labels.
//!
//! The ts-fsrs scheduling math lives on the renderer; these tests fabricate
//! plausible `SchedulingUpdate` values and verify Rust persists them exactly,
//! including revision, idempotency, and migration failure boundaries.

use std::hash::{Hash, Hasher};
use std::process::Command;

use tempfile::TempDir;
use turso::Builder;
use wordbrain_lib::db::{
    migrations, schema,
    srs::{
        add_to_srs_on_conn, apply_rating_on_conn, apply_rating_with_operation_on_conn,
        count_due_on_conn, is_in_srs_on_conn, list_due_on_conn,
        update_learning_card_prompt_on_conn, CardKind, PromptEditKind, SchedulingUpdate,
        UpdateLearningCardPromptInput, DEFAULT_GRADUATION_REPS,
    },
};

async fn open(path: &std::path::Path) -> turso::Connection {
    let db = Builder::new_local(path.to_str().expect("utf8 path"))
        .build()
        .await
        .expect("build turso db");
    let conn = db.connect().expect("connect turso db");
    let _ = conn.execute("PRAGMA foreign_keys = ON;", ()).await;
    conn
}

fn file_hash(path: &std::path::Path) -> u64 {
    let bytes = std::fs::read(path).expect("read db main file");
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

async fn consume_pragma_rows(conn: &turso::Connection, sql: &str) {
    let mut rows = conn.query(sql, ()).await.unwrap();
    while rows.next().await.unwrap().is_some() {}
}

async fn create_legacy_schema(conn: &turso::Connection) {
    conn.execute_batch(
        "
        CREATE TABLE words (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          lemma TEXT NOT NULL UNIQUE,
          pos TEXT,
          state TEXT NOT NULL DEFAULT 'unknown',
          state_source TEXT,
          freq_rank INTEGER,
          exposure_count INTEGER NOT NULL DEFAULT 0,
          usage_count INTEGER NOT NULL DEFAULT 0,
          first_seen_at INTEGER,
          marked_known_at INTEGER,
          user_note TEXT,
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL
        );
        CREATE TABLE known_names (
          name TEXT PRIMARY KEY,
          source TEXT NOT NULL DEFAULT 'builtin',
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL
        );
        CREATE TABLE word_surfaces (
          surface TEXT PRIMARY KEY,
          lemma_id INTEGER NOT NULL
        );
        CREATE TABLE materials (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          title TEXT NOT NULL,
          source_kind TEXT NOT NULL,
          origin_path TEXT,
          tiptap_json TEXT NOT NULL,
          raw_text TEXT NOT NULL,
          total_tokens INTEGER NOT NULL,
          unique_tokens INTEGER NOT NULL,
          unknown_count_at_import INTEGER NOT NULL,
          parent_material_id INTEGER,
          chapter_index INTEGER,
          mcq_payload TEXT,
          created_at INTEGER NOT NULL,
          read_at INTEGER
        );
        CREATE TABLE word_materials (
          word_id INTEGER NOT NULL,
          material_id INTEGER NOT NULL,
          occurrence_count INTEGER NOT NULL,
          first_position INTEGER NOT NULL,
          sentence_preview TEXT,
          PRIMARY KEY (word_id, material_id)
        );
        CREATE TABLE srs_schedule (
          word_id INTEGER PRIMARY KEY,
          stability REAL NOT NULL,
          difficulty REAL NOT NULL,
          elapsed_days INTEGER NOT NULL,
          scheduled_days INTEGER NOT NULL,
          reps INTEGER NOT NULL DEFAULT 0,
          lapses INTEGER NOT NULL DEFAULT 0,
          last_review INTEGER,
          due INTEGER NOT NULL
        );
        CREATE TABLE srs_review_log (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          word_id INTEGER NOT NULL,
          rating INTEGER NOT NULL,
          reviewed_at INTEGER NOT NULL,
          prev_stability REAL,
          new_stability REAL
        );
        CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
        CREATE TABLE lookup_history (
          lemma TEXT PRIMARY KEY,
          lookup_count INTEGER NOT NULL DEFAULT 1,
          first_looked_up_at INTEGER NOT NULL,
          last_looked_up_at INTEGER NOT NULL
        );
        CREATE TABLE word_usage_log (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          word_id INTEGER NOT NULL,
          surface TEXT NOT NULL,
          occurred_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        ",
    )
    .await
    .unwrap();
}

fn create_python_sqlite_legacy_fixture(path: &std::path::Path) {
    let script = r#"
import sqlite3
import sys

conn = sqlite3.connect(sys.argv[1])
conn.executescript("""
CREATE TABLE words (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  lemma TEXT NOT NULL UNIQUE,
  pos TEXT,
  state TEXT NOT NULL DEFAULT 'unknown',
  state_source TEXT,
  freq_rank INTEGER,
  exposure_count INTEGER NOT NULL DEFAULT 0,
  usage_count INTEGER NOT NULL DEFAULT 0,
  first_seen_at INTEGER,
  marked_known_at INTEGER,
  user_note TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE known_names (
  name TEXT PRIMARY KEY,
  source TEXT NOT NULL DEFAULT 'builtin',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE word_surfaces (surface TEXT PRIMARY KEY, lemma_id INTEGER NOT NULL);
CREATE TABLE materials (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  title TEXT NOT NULL,
  source_kind TEXT NOT NULL,
  origin_path TEXT,
  tiptap_json TEXT NOT NULL,
  raw_text TEXT NOT NULL,
  total_tokens INTEGER NOT NULL,
  unique_tokens INTEGER NOT NULL,
  unknown_count_at_import INTEGER NOT NULL,
  parent_material_id INTEGER,
  chapter_index INTEGER,
  mcq_payload TEXT,
  created_at INTEGER NOT NULL,
  read_at INTEGER
);
CREATE TABLE word_materials (
  word_id INTEGER NOT NULL,
  material_id INTEGER NOT NULL,
  occurrence_count INTEGER NOT NULL,
  first_position INTEGER NOT NULL,
  sentence_preview TEXT,
  PRIMARY KEY (word_id, material_id)
);
CREATE TABLE srs_schedule (
  word_id INTEGER PRIMARY KEY,
  stability REAL NOT NULL,
  difficulty REAL NOT NULL,
  elapsed_days INTEGER NOT NULL,
  scheduled_days INTEGER NOT NULL,
  reps INTEGER NOT NULL DEFAULT 0,
  lapses INTEGER NOT NULL DEFAULT 0,
  last_review INTEGER,
  due INTEGER NOT NULL
);
CREATE TABLE srs_review_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  word_id INTEGER NOT NULL,
  rating INTEGER NOT NULL,
  reviewed_at INTEGER NOT NULL,
  prev_stability REAL,
  new_stability REAL
);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE lookup_history (
  lemma TEXT PRIMARY KEY,
  lookup_count INTEGER NOT NULL DEFAULT 1,
  first_looked_up_at INTEGER NOT NULL,
  last_looked_up_at INTEGER NOT NULL
);
CREATE TABLE word_usage_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  word_id INTEGER NOT NULL,
  surface TEXT NOT NULL,
  occurred_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
INSERT INTO words
  (id, lemma, state, state_source, usage_count, first_seen_at, marked_known_at, user_note, created_at, updated_at)
VALUES
  (1, 'python-alpha', 'known', 'manual', 3, 1000, 2000, 'py-note', 1, 2),
  (2, 'python-beta', 'learning', 'srs', 0, NULL, NULL, NULL, 3, 4);
INSERT INTO materials
  (id, title, source_kind, tiptap_json, raw_text, total_tokens, unique_tokens, unknown_count_at_import, created_at)
VALUES (1, 'Python fixture', 'paste', '{}', 'python alpha beta', 3, 2, 2, 10);
INSERT INTO word_materials
  (word_id, material_id, occurrence_count, first_position, sentence_preview)
VALUES (1, 1, 1, 0, 'python alpha'), (2, 1, 1, 7, 'python beta');
INSERT INTO srs_schedule
  (word_id, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, last_review, due)
VALUES
  (1, 1.0, 5.0, 0, 1, 0, 0, NULL, 5000),
  (2, 2.0, 6.0, 3, 5, 4, 1, 4000, 7000);
INSERT INTO srs_review_log
  (id, word_id, rating, reviewed_at, prev_stability, new_stability)
VALUES (1, 2, 3, 4000, 1.0, 2.0);
INSERT INTO settings (key, value, updated_at) VALUES ('theme', '"dark"', 9);
INSERT INTO lookup_history (lemma, lookup_count, first_looked_up_at, last_looked_up_at)
VALUES ('python-alpha', 2, 11, 12);
INSERT INTO word_usage_log (id, word_id, surface, occurred_at)
VALUES (1, 1, 'story_review', '2026-01-01 00:00:00');
""")
conn.commit()
conn.close()
"#;
    let python = if cfg!(target_os = "windows") {
        "python"
    } else {
        "python3"
    };
    let output = Command::new(python)
        .arg("-c")
        .arg(script)
        .arg(path)
        .output()
        .expect("run python sqlite fixture creator");
    assert!(
        output.status.success(),
        "python sqlite fixture failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn seed_legacy_memory_fixture(conn: &turso::Connection) {
    conn.execute(
        "INSERT INTO words \
         (id, lemma, state, state_source, usage_count, first_seen_at, marked_known_at, user_note, created_at, updated_at) \
         VALUES (1, 'alpha', 'known', 'manual', 7, 1000, 2000, 'note', 1, 2),
                (2, 'beta', 'learning', 'srs', 1, NULL, NULL, NULL, 3, 4),
                (3, 'gamma', 'unknown', NULL, 0, 3000, NULL, NULL, 5, 6)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO known_names (name, source, created_at, updated_at) VALUES ('Ada', 'manual', 10, 11)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO word_surfaces (surface, lemma_id) VALUES ('alphas', 1)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO materials \
         (id, title, source_kind, origin_path, tiptap_json, raw_text, total_tokens, unique_tokens, \
          unknown_count_at_import, parent_material_id, chapter_index, mcq_payload, created_at, read_at) \
         VALUES (1, 'Doc', 'paste', NULL, '{}', 'alpha beta', 2, 2, 1, NULL, NULL, NULL, 100, 200)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO word_materials \
         (word_id, material_id, occurrence_count, first_position, sentence_preview) \
         VALUES (1, 1, 1, 0, 'alpha beta'), (2, 1, 1, 6, 'alpha beta')",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES ('theme', '\"dark\"', 12)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO lookup_history \
         (lemma, lookup_count, first_looked_up_at, last_looked_up_at) \
         VALUES ('alpha', 2, 300, 400)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO word_usage_log (id, word_id, surface, occurred_at) \
         VALUES (1, 1, 'story_review', '2026-01-01 00:00:00')",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO srs_schedule \
         (word_id, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, last_review, due) \
         VALUES (1, 0.0, 5.0, 0, 0, 0, 0, NULL, 5000),
                (2, 3.0, 4.0, 2, 5, 4, 1, 6000, 7000)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO srs_review_log (id, word_id, rating, reviewed_at, prev_stability, new_stability) \
         VALUES (1, 2, 3, 6000, 1.0, 3.0),
                (2, 2, 1, 6500, 3.0, 1.2)",
        (),
    )
    .await
    .unwrap();
}

async fn seed_many_legacy_srs_rows(conn: &turso::Connection, count: i64) {
    for offset in 0..count {
        let id = 1_000 + offset;
        let lemma = format!("bulk-{id}");
        conn.execute(
            "INSERT INTO words (id, lemma, state, created_at, updated_at) VALUES (?1, ?2, 'learning', ?3, ?3)",
            turso::params![id, lemma, id],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO srs_schedule \
             (word_id, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, last_review, due) \
             VALUES (?1, 1.0, 5.0, 0, 1, 1, 0, ?2, ?3)",
            turso::params![id, 10_000 + id, 20_000 + id],
        )
        .await
        .unwrap();
    }
}

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const RATING_GOOD: i64 = 3;

#[tokio::test]
async fn three_goods_across_seven_days_do_not_auto_promote_word_to_known_via_srs() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");

    // t0 = a fixed epoch ms so the simulated clock is deterministic.
    // Choose a value well past 1970 so `window_start` never goes negative.
    let t0: i64 = 1_700_000_000_000;
    let lemma = "perspicacious";

    // --- Add the word to SRS. Word has never been seen; add_to_srs should
    //     upsert it with state='learning', state_source='srs'. ---
    let added = add_to_srs_on_conn(&conn, lemma, t0)
        .await
        .expect("add to srs");
    assert!(!added.already_scheduled);
    assert_eq!(added.due, t0, "initial due must equal now");
    assert_eq!(
        count_due_on_conn(&conn, t0).await.unwrap(),
        1,
        "one card due at t0"
    );

    // Confirm the word state was initialised correctly.
    {
        let mut rows = conn
            .query(
                "SELECT state, state_source FROM words WHERE lemma = ?1",
                turso::params![lemma],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().expect("row");
        let state: String = row.get(0).unwrap();
        let source: String = row.get(1).unwrap();
        assert_eq!(state, "learning");
        assert_eq!(source, "srs");
    }

    // --- Simulate three Good ratings at day 0, day 3, day 7. Each `update`
    //     pushes `due` further out (like ts-fsrs would). Stability/difficulty
    //     values are plausible but not canonical — the graduation rule only
    //     cares about reps and lapses. ---
    let schedule = [
        (
            t0,
            SchedulingUpdate {
                state: 0,
                learning_steps: 0,
                stability: 1.0,
                difficulty: 5.0,
                elapsed_days: 0,
                scheduled_days: 3,
                reps: 1,
                lapses: 0,
                last_review: Some(t0),
                due: t0 + 3 * DAY_MS,
                scheduler_version: "test-fsrs".into(),
                params_json: "{}".into(),
                prompt_json: "{}".into(),
            },
        ),
        (
            t0 + 3 * DAY_MS,
            SchedulingUpdate {
                state: 1,
                learning_steps: 0,
                stability: 5.0,
                difficulty: 5.0,
                elapsed_days: 3,
                scheduled_days: 4,
                reps: 2,
                lapses: 0,
                last_review: Some(t0 + 3 * DAY_MS),
                due: t0 + 7 * DAY_MS,
                scheduler_version: "test-fsrs".into(),
                params_json: "{}".into(),
                prompt_json: "{}".into(),
            },
        ),
        (
            t0 + 7 * DAY_MS,
            SchedulingUpdate {
                state: 2,
                learning_steps: 0,
                stability: 15.0,
                difficulty: 5.0,
                elapsed_days: 4,
                scheduled_days: 10,
                reps: 3,
                lapses: 0,
                last_review: Some(t0 + 7 * DAY_MS),
                due: t0 + 17 * DAY_MS,
                scheduler_version: "test-fsrs".into(),
                params_json: "{}".into(),
                prompt_json: "{}".into(),
            },
        ),
    ];

    let mut outcomes = Vec::new();
    for (now, upd) in &schedule {
        let out = apply_rating_on_conn(
            &conn,
            lemma,
            RATING_GOOD,
            upd,
            *now,
            DEFAULT_GRADUATION_REPS,
        )
        .await
        .expect("apply rating");
        outcomes.push(out);
    }

    // First two ratings should not graduate yet.
    assert!(!outcomes[0].graduated_to_known, "rep 1 must not graduate");
    assert_eq!(outcomes[0].reps, 1);
    assert!(!outcomes[1].graduated_to_known, "rep 2 must not graduate");
    assert_eq!(outcomes[1].reps, 2);

    // The old count-based graduation rule must not flip state anymore; manual
    // known labels are preserved separately from memory evidence.
    assert!(
        !outcomes[2].graduated_to_known,
        "SRS reviews must not auto-promote the familiarity label"
    );
    assert_eq!(outcomes[2].reps, 3);
    assert_eq!(outcomes[2].lapses, 0);

    // Verify the actual `words` row remains a learning label.
    {
        let mut rows = conn
            .query(
                "SELECT state, state_source, marked_known_at FROM words WHERE lemma = ?1",
                turso::params![lemma],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().expect("row");
        let state: String = row.get(0).unwrap();
        let source: String = row.get(1).unwrap();
        let marked: Option<i64> = row.get(2).unwrap();
        assert_eq!(state, "learning");
        assert_eq!(source, "srs");
        assert_eq!(marked, None);
    }

    // And the review log should have exactly three entries.
    {
        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM srs_review_log \
                   WHERE word_id = (SELECT id FROM words WHERE lemma = ?1)",
                turso::params![lemma],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().expect("row");
        let n: i64 = row.get(0).unwrap();
        assert_eq!(n, 3, "one log row per rating");
    }

    // After graduation, the card's `due` is whatever ts-fsrs-produced value
    // we wrote — with a 17-day horizon the card should NOT be due at t0+7d.
    let still_due = list_due_on_conn(&conn, t0 + 7 * DAY_MS).await.unwrap();
    assert!(
        still_due.iter().all(|c| c.lemma != lemma),
        "graduated card should not be due anymore at t0+7d"
    );
}

#[tokio::test]
async fn lapse_within_window_blocks_graduation_even_if_reps_reached() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");

    let t0: i64 = 1_700_000_000_000;
    let lemma = "obstinate";
    add_to_srs_on_conn(&conn, lemma, t0).await.unwrap();

    // Rating 1 = Again (lapse). Then 3× Good — reps would reach 4 but the
    // lapse is inside the LAPSE_WINDOW so graduation is blocked.
    let upd = SchedulingUpdate {
        state: 1,
        learning_steps: 0,
        stability: 1.0,
        difficulty: 6.0,
        elapsed_days: 0,
        scheduled_days: 1,
        reps: 1,
        lapses: 1,
        last_review: Some(t0),
        due: t0 + DAY_MS,
        scheduler_version: "test-fsrs".into(),
        params_json: "{}".into(),
        prompt_json: "{}".into(),
    };
    apply_rating_on_conn(
        &conn,
        lemma,
        /*Again*/ 1,
        &upd,
        t0,
        DEFAULT_GRADUATION_REPS,
    )
    .await
    .unwrap();

    // Three successful reps, all inside the 14-day lapse window.
    for step in 1..=3 {
        let now = t0 + step * DAY_MS;
        let upd = SchedulingUpdate {
            state: 2,
            learning_steps: 0,
            stability: step as f64,
            difficulty: 5.5,
            elapsed_days: 1,
            scheduled_days: 2,
            reps: step + 1,
            lapses: 1,
            last_review: Some(now),
            due: now + 2 * DAY_MS,
            scheduler_version: "test-fsrs".into(),
            params_json: "{}".into(),
            prompt_json: "{}".into(),
        };
        let out = apply_rating_on_conn(
            &conn,
            lemma,
            RATING_GOOD,
            &upd,
            now,
            DEFAULT_GRADUATION_REPS,
        )
        .await
        .unwrap();
        assert!(
            !out.graduated_to_known,
            "recent lapse must block graduation (step {step})"
        );
    }

    // Word must still be in 'learning' after the blocked graduation.
    let mut rows = conn
        .query(
            "SELECT state FROM words WHERE lemma = ?1",
            turso::params![lemma],
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().expect("row");
    let state: String = row.get(0).unwrap();
    assert_eq!(
        state, "learning",
        "lapse within window blocks 'known' promotion"
    );
}

fn prompt_edit_input(
    operation_id: &str,
    lemma: &str,
    expected_revision: i64,
    expected_schedule_epoch: i64,
    edit_kind: PromptEditKind,
    prompt: serde_json::Value,
    now_ms: i64,
) -> UpdateLearningCardPromptInput {
    UpdateLearningCardPromptInput {
        operation_id: operation_id.into(),
        input_fingerprint: "caller-fingerprint".into(),
        lemma: lemma.into(),
        card_kind: CardKind::MeaningRecall,
        expected_revision,
        expected_schedule_epoch,
        edit_kind,
        prompt,
        now_ms,
    }
}

#[tokio::test]
async fn update_learning_card_prompt_answer_correction_revisions_prompt_only_and_replays() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain-v2.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");
    let t0 = 1_700_000_000_000;
    add_to_srs_on_conn(&conn, "ephemeral", t0).await.unwrap();

    let input = prompt_edit_input(
        "prompt-op-1",
        "ephemeral",
        0,
        0,
        PromptEditKind::AnswerCorrection,
        serde_json::json!({"gloss":"corrected", "accepted_forms":["ephemeral"]}),
        t0 + 10,
    );
    let out = update_learning_card_prompt_on_conn(&conn, &input)
        .await
        .unwrap();
    assert_eq!(out.revision, 1);
    assert_eq!(out.schedule_epoch, 0);
    assert!(!out.replayed);

    let replay = update_learning_card_prompt_on_conn(&conn, &input)
        .await
        .unwrap();
    assert_eq!(replay.revision, 1);
    assert_eq!(replay.schedule_epoch, 0);
    assert!(replay.replayed);

    let mut rows = conn
        .query(
            "SELECT state, learning_steps, stability, difficulty, due, revision, schedule_epoch, prompt_json, legacy_status \
             FROM srs_schedule WHERE word_id = 1 AND card_kind = 'meaning_recall'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 0);
    assert_eq!(row.get::<i64>(1).unwrap(), 0);
    assert_eq!(row.get::<f64>(2).unwrap(), 0.0);
    assert_eq!(row.get::<f64>(3).unwrap(), 5.0);
    assert_eq!(row.get::<i64>(4).unwrap(), t0);
    assert_eq!(row.get::<i64>(5).unwrap(), 1);
    assert_eq!(row.get::<i64>(6).unwrap(), 0);
    let prompt: serde_json::Value = serde_json::from_str(&row.get::<String>(7).unwrap()).unwrap();
    assert_eq!(prompt["gloss"].as_str(), Some("corrected"));
    assert_eq!(row.get::<Option<String>>(8).unwrap(), None);
}

#[tokio::test]
async fn update_learning_card_prompt_rejects_same_operation_with_changed_actual_payload() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain-v2.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");
    let t0 = 1_700_000_000_000;
    add_to_srs_on_conn(&conn, "ephemeral", t0).await.unwrap();

    let first = prompt_edit_input(
        "prompt-op-2",
        "ephemeral",
        0,
        0,
        PromptEditKind::AnswerCorrection,
        serde_json::json!({"gloss":"one"}),
        t0 + 10,
    );
    update_learning_card_prompt_on_conn(&conn, &first)
        .await
        .unwrap();

    let changed_payload = prompt_edit_input(
        "prompt-op-2",
        "ephemeral",
        0,
        0,
        PromptEditKind::AnswerCorrection,
        serde_json::json!({"gloss":"two"}),
        t0 + 10,
    );
    let err = update_learning_card_prompt_on_conn(&conn, &changed_payload)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("operation_id reused with different input"));

    let mut rows = conn
        .query(
            "SELECT revision, prompt_json FROM srs_schedule WHERE word_id = 1 AND card_kind = 'meaning_recall'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 1);
    let prompt: serde_json::Value = serde_json::from_str(&row.get::<String>(1).unwrap()).unwrap();
    assert_eq!(prompt["gloss"].as_str(), Some("one"));
}

#[tokio::test]
async fn update_learning_card_prompt_focus_sense_starts_new_pending_epoch_without_changing_due() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain-v2.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");
    let t0 = 1_700_000_000_000;
    add_to_srs_on_conn(&conn, "polyseme", t0).await.unwrap();

    let out = update_learning_card_prompt_on_conn(
        &conn,
        &prompt_edit_input(
            "prompt-op-3",
            "polyseme",
            0,
            0,
            PromptEditKind::FocusSenseReplacement,
            serde_json::json!({"gloss":"new sense", "focus_sense":"sense-b"}),
            t0 + 20,
        ),
    )
    .await
    .unwrap();
    assert_eq!(out.revision, 1);
    assert_eq!(out.schedule_epoch, 1);

    let mut rows = conn
        .query(
            "SELECT state, learning_steps, stability, difficulty, reps, lapses, last_review, due, revision, schedule_epoch, legacy_status, prompt_json \
             FROM srs_schedule WHERE word_id = 1 AND card_kind = 'meaning_recall'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 0);
    assert_eq!(row.get::<i64>(1).unwrap(), 0);
    assert_eq!(row.get::<f64>(2).unwrap(), 0.0);
    assert_eq!(row.get::<f64>(3).unwrap(), 5.0);
    assert_eq!(row.get::<i64>(4).unwrap(), 0);
    assert_eq!(row.get::<i64>(5).unwrap(), 0);
    assert_eq!(row.get::<Option<i64>>(6).unwrap(), None);
    assert_eq!(
        row.get::<i64>(7).unwrap(),
        t0,
        "existing due is preserved for B quota selection"
    );
    assert_eq!(row.get::<i64>(8).unwrap(), 1);
    assert_eq!(row.get::<i64>(9).unwrap(), 1);
    assert_eq!(row.get::<String>(10).unwrap(), "pending_new_epoch");
    let prompt: serde_json::Value = serde_json::from_str(&row.get::<String>(11).unwrap()).unwrap();
    assert_eq!(prompt["focus_sense"].as_str(), Some("sense-b"));

    let mut rows = conn
        .query(
            "SELECT response_json FROM learning_operations WHERE operation_id = 'prompt-op-3'",
            (),
        )
        .await
        .unwrap();
    let response: serde_json::Value = serde_json::from_str(
        &rows
            .next()
            .await
            .unwrap()
            .unwrap()
            .get::<String>(0)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(response["before_json"]["revision"].as_i64(), Some(0));
    assert_eq!(response["after_json"]["revision"].as_i64(), Some(1));
}

#[tokio::test]
async fn schema_persists_two_card_kinds_with_full_card_fields_independently() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain-v2.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");

    let t0 = 1_700_000_000_000;
    let meaning = add_to_srs_on_conn(&conn, "ephemeral", t0).await.unwrap();
    let form = wordbrain_lib::db::srs::add_card_to_srs_on_conn(
        &conn,
        "ephemeral",
        CardKind::FormRecall,
        t0 + 1,
    )
    .await
    .unwrap();

    assert_eq!(meaning.word_id, form.word_id);
    assert_ne!(meaning.card_kind, form.card_kind);

    let cards = list_due_on_conn(&conn, t0 + 1).await.unwrap();
    assert_eq!(cards.len(), 2);
    assert!(cards.iter().any(|c| c.card_kind == CardKind::MeaningRecall));
    assert!(cards.iter().any(|c| c.card_kind == CardKind::FormRecall));
    assert!(cards
        .iter()
        .all(|c| c.revision == 0 && c.schedule_epoch == 0 && c.state == 0));
}

#[tokio::test]
async fn apply_rating_with_operation_replays_same_request_and_rejects_stale_revision() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain-v2.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");

    let t0 = 1_700_000_000_000;
    add_to_srs_on_conn(&conn, "ephemeral", t0).await.unwrap();
    let update = SchedulingUpdate {
        state: 1,
        learning_steps: 0,
        stability: 2.5,
        difficulty: 4.75,
        elapsed_days: 0,
        scheduled_days: 1,
        reps: 1,
        lapses: 0,
        last_review: Some(t0),
        due: t0 + DAY_MS,
        scheduler_version: "test-fsrs".into(),
        params_json: "{\"request_retention\":0.9}".into(),
        prompt_json: "{\"gloss\":\"brief\"}".into(),
    };

    let first = apply_rating_with_operation_on_conn(
        &conn,
        "ephemeral",
        CardKind::MeaningRecall,
        3,
        &update,
        t0,
        Some(0),
        "op-1",
        "fingerprint-a",
    )
    .await
    .unwrap();
    assert_eq!(first.revision, 1);

    let replay = apply_rating_with_operation_on_conn(
        &conn,
        "ephemeral",
        CardKind::MeaningRecall,
        3,
        &update,
        t0,
        Some(0),
        "op-1",
        "fingerprint-a",
    )
    .await
    .unwrap();
    assert_eq!(replay.revision, 1);
    assert!(replay.replayed);

    let changed_fingerprint = apply_rating_with_operation_on_conn(
        &conn,
        "ephemeral",
        CardKind::MeaningRecall,
        3,
        &update,
        t0,
        Some(0),
        "op-1",
        "fingerprint-b",
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(changed_fingerprint.contains("operation_id reused"));

    let stale = apply_rating_with_operation_on_conn(
        &conn,
        "ephemeral",
        CardKind::MeaningRecall,
        3,
        &update,
        t0,
        Some(0),
        "op-2",
        "fingerprint-c",
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(stale.contains("stale_revision"));
}

#[tokio::test]
async fn initialises_fresh_versioned_database_without_legacy() {
    let dir = TempDir::new().expect("tempdir");
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);

    let report = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap();
    assert_eq!(report.path, current_path);
    assert!(!report.migrated_from_legacy);
    assert!(current_path.exists());

    let conn = open(&current_path).await;
    let mut rows = conn
        .query(
            "SELECT value FROM settings WHERE key = 'schema_version'",
            (),
        )
        .await
        .unwrap();
    assert_eq!(
        rows.next()
            .await
            .unwrap()
            .unwrap()
            .get::<String>(0)
            .unwrap(),
        "2"
    );
}

#[tokio::test]
async fn migrates_real_old_file_to_versioned_v2_path_with_legacy_audit() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join("wordbrain.db");
    let new_path = dir.path().join("wordbrain-v2.db");

    let old_conn = open(&old_path).await;
    create_legacy_schema(&old_conn).await;
    seed_legacy_memory_fixture(&old_conn).await;
    drop(old_conn);

    let report = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap();
    assert_eq!(report.path, new_path);
    assert!(report.migrated_from_legacy);
    assert!(old_path.exists(), "legacy DB remains in place");

    let migrated = open(&new_path).await;
    let mut rows = migrated
        .query(
            "SELECT word_id, card_kind, reps, legacy_status, due FROM srs_schedule ORDER BY word_id",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>(1).unwrap(), "meaning_recall");
    assert_eq!(row.get::<i64>(2).unwrap(), 0);
    assert_eq!(row.get::<String>(3).unwrap(), "legacy_new");
    assert_eq!(row.get::<i64>(4).unwrap(), 5000);
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(2).unwrap(), 4);
    assert_eq!(row.get::<String>(3).unwrap(), "needs_rebaseline");
    assert_eq!(row.get::<i64>(4).unwrap(), 7000);
    drop(rows);

    let mut rows = migrated
        .query("SELECT state, state_source, marked_known_at, user_note FROM words WHERE lemma = 'alpha'", ())
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>(0).unwrap(), "known");
    assert_eq!(row.get::<String>(1).unwrap(), "manual");
    assert_eq!(row.get::<Option<i64>>(2).unwrap(), Some(2000));
    assert_eq!(row.get::<String>(3).unwrap(), "note");
    drop(rows);

    let mut rows = migrated
        .query(
            "SELECT COUNT(*), SUM(occurrence_count) FROM word_materials",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 2);
    assert_eq!(row.get::<i64>(1).unwrap(), 2);
    drop(rows);

    let mut rows = migrated
        .query(
            "SELECT rating, reviewed_at, prev_stability, new_stability, card_kind, legacy_status \
             FROM srs_review_log ORDER BY id",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 3);
    assert_eq!(row.get::<i64>(1).unwrap(), 6000);
    assert_eq!(row.get::<f64>(2).unwrap(), 1.0);
    assert_eq!(row.get::<f64>(3).unwrap(), 3.0);
    assert_eq!(row.get::<String>(4).unwrap(), "meaning_recall");
    assert_eq!(row.get::<String>(5).unwrap(), "legacy");
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 1);
    assert_eq!(row.get::<i64>(1).unwrap(), 6500);
    assert!(rows.next().await.unwrap().is_none());
    drop(rows);

    let mut rows = migrated
        .query(
            "SELECT value FROM settings WHERE key = 'schema_version'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>(0).unwrap(), "2");
    drop(rows);

    let mut rows = migrated
        .query(
            "SELECT surface, occurred_at FROM word_usage_log WHERE id = 1",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>(0).unwrap(), "story_review");
    assert_eq!(
        row.get::<String>(1).unwrap(),
        "2026-01-01 00:00:00",
        "legacy TEXT timestamps must migrate byte-for-byte"
    );
}

#[tokio::test]
async fn migration_rejects_python_sqlite_rollback_legacy_without_mutating_source() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let new_path = dir.path().join(migrations::CURRENT_DB_FILE);
    create_python_sqlite_legacy_fixture(&old_path);
    let source_hash_before = file_hash(&old_path);
    let source_bytes_before = std::fs::metadata(&old_path).unwrap().len();

    let err = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("rollback-journal SQLite database"),
        "unexpected migration error: {err}"
    );
    assert!(!new_path.exists());
    assert_eq!(
        std::fs::metadata(&old_path).unwrap().len(),
        source_bytes_before
    );
    assert_eq!(
        file_hash(&old_path),
        source_hash_before,
        "rejected rollback-mode legacy DB must remain byte-for-byte unchanged"
    );
}

#[tokio::test]
async fn migration_reads_committed_wal_rows_without_mutating_legacy_main_file() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let new_path = dir.path().join(migrations::CURRENT_DB_FILE);

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    consume_pragma_rows(&old, "PRAGMA journal_mode = WAL").await;
    old.execute(
        "INSERT INTO words (id, lemma, state, created_at, updated_at) \
         VALUES (4, 'wal-only', 'learning', 8, 9)",
        (),
    )
    .await
    .unwrap();
    old.execute(
        "INSERT INTO srs_schedule \
         (word_id, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, last_review, due) \
         VALUES (4, 2.0, 5.0, 1, 2, 1, 0, 8000, 9000)",
        (),
    )
    .await
    .unwrap();
    assert!(
        dir.path().join("wordbrain.db-wal").exists(),
        "fixture must exercise committed WAL data rather than only the main DB file"
    );
    let source_hash_before = file_hash(&old_path);

    let report = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap();
    assert_eq!(report.path, new_path);
    assert_eq!(
        file_hash(&old_path),
        source_hash_before,
        "migration must not rewrite/checkpoint the original legacy main file"
    );

    let migrated = open(&new_path).await;
    let mut rows = migrated
        .query(
            "SELECT s.reps, s.legacy_status FROM srs_schedule s \
             JOIN words w ON w.id = s.word_id WHERE w.lemma = 'wal-only'",
            (),
        )
        .await
        .unwrap();
    let row = rows
        .next()
        .await
        .unwrap()
        .expect("committed WAL row copied into v2");
    assert_eq!(row.get::<i64>(0).unwrap(), 1);
    assert_eq!(row.get::<String>(1).unwrap(), "needs_rebaseline");
    drop(old);
}

#[tokio::test]
async fn migration_checkpoint_failure_leaves_legacy_source_hash_and_counts_unchanged() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);
    let staging_path = dir.path().join("wordbrain-v2.db.staging");

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    drop(old);
    let source_hash_before = file_hash(&old_path);

    let err = migrations::ensure_versioned_database_with_forced_checkpoint_failure(dir.path())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("forced checkpoint failure"),
        "unexpected error: {err}"
    );
    assert!(!current_path.exists());
    assert!(!staging_path.exists());
    assert_eq!(file_hash(&old_path), source_hash_before);

    let old = open(&old_path).await;
    let mut rows = old
        .query(
            "SELECT (SELECT COUNT(*) FROM words), \
                    (SELECT COUNT(*) FROM srs_schedule), \
                    (SELECT COUNT(*) FROM srs_review_log)",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 3);
    assert_eq!(row.get::<i64>(1).unwrap(), 2);
    assert_eq!(row.get::<i64>(2).unwrap(), 2);
}

#[tokio::test]
async fn failed_srs_update_preserves_manual_known_source_and_writes_no_review_log() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain-v2.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.unwrap();
    conn.execute(
        "INSERT INTO words (id, lemma, state, state_source, marked_known_at, created_at, updated_at) \
         VALUES (1, 'manual-known', 'known', 'manual', 100, 1, 1)",
        (),
    )
    .await
    .unwrap();
    wordbrain_lib::db::srs::add_card_to_srs_on_conn(
        &conn,
        "manual-known",
        CardKind::MeaningRecall,
        1_700_000_000_000,
    )
    .await
    .unwrap();
    let bad_update = SchedulingUpdate {
        state: 2,
        learning_steps: 0,
        stability: f64::NAN,
        difficulty: 5.0,
        elapsed_days: 0,
        scheduled_days: 1,
        reps: 1,
        lapses: 0,
        last_review: Some(1_700_000_000_000),
        due: 1_700_000_001_000,
        scheduler_version: "test-fsrs".into(),
        params_json: "{}".into(),
        prompt_json: "{}".into(),
    };
    let err = apply_rating_with_operation_on_conn(
        &conn,
        "manual-known",
        CardKind::MeaningRecall,
        3,
        &bad_update,
        1_700_000_000_000,
        Some(0),
        "bad-op",
        "bad-fingerprint",
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("stability/difficulty must be finite"),
        "unexpected error: {err}"
    );

    let mut rows = conn
        .query(
            "SELECT state, state_source, marked_known_at FROM words WHERE id = 1",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>(0).unwrap(), "known");
    assert_eq!(row.get::<String>(1).unwrap(), "manual");
    assert_eq!(row.get::<i64>(2).unwrap(), 100);
    drop(rows);

    let mut rows = conn
        .query("SELECT COUNT(*) FROM srs_review_log", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        0
    );
}

#[tokio::test]
async fn deleting_material_retains_attempt_and_review_audit_without_dangling_foreign_keys() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain-v2.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.unwrap();
    conn.execute(
        "INSERT INTO words (id, lemma, state, created_at, updated_at) \
         VALUES (1, 'audited', 'learning', 1, 1)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO materials \
         (id, title, source_kind, tiptap_json, raw_text, total_tokens, unique_tokens, unknown_count_at_import, created_at) \
         VALUES (1, 'Deleted Source', 'paste', '{}', 'audited context', 2, 1, 1, 1)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO word_materials (word_id, material_id, occurrence_count, first_position, sentence_preview) \
         VALUES (1, 1, 1, 0, 'audited context')",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO learning_operations (operation_id, kind, input_fingerprint, status, response_json, created_at, updated_at) \
         VALUES ('delete-audit-op', 'record_attempt', 'same', 'completed', '{}', 1, 1)",
        (),
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO practice_attempts \
         (attempt_id, operation_id, word_id, card_kind, activity, outcome, assisted, revealed_before_answer, answer_json, feedback_json, occurred_at, material_id) \
         VALUES ('attempt-1', 'delete-audit-op', 1, 'meaning_recall', 'meaning_recall', 'good', 0, 0, ?1, ?2, 2, 1)",
        turso::params![r#"{"answer":"audited"}"#, r#"{"prompt":"audited context"}"#],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO srs_review_log \
         (word_id, card_kind, schedule_epoch, operation_id, rating, reviewed_at, before_json, after_json, params_json, scheduler_version) \
         VALUES (1, 'meaning_recall', 0, 'delete-audit-op', 3, 2, ?1, ?2, '{}', 'test')",
        turso::params![r#"{"before":true}"#, r#"{"after":true}"#],
    )
    .await
    .unwrap();

    conn.execute("DELETE FROM materials WHERE id = 1", ())
        .await
        .unwrap();

    let mut rows = conn
        .query(
            "SELECT material_id, answer_json, feedback_json FROM practice_attempts WHERE attempt_id = 'attempt-1'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().expect("attempt retained");
    assert_eq!(row.get::<Option<i64>>(0).unwrap(), None);
    assert_eq!(row.get::<String>(1).unwrap(), r#"{"answer":"audited"}"#);
    assert_eq!(
        row.get::<String>(2).unwrap(),
        r#"{"prompt":"audited context"}"#
    );
    drop(rows);

    let mut rows = conn
        .query(
            "SELECT before_json, after_json FROM srs_review_log WHERE operation_id = 'delete-audit-op'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().expect("review audit retained");
    assert_eq!(row.get::<String>(0).unwrap(), r#"{"before":true}"#);
    assert_eq!(row.get::<String>(1).unwrap(), r#"{"after":true}"#);
    drop(rows);

    let mut rows = conn
        .query(
            "SELECT COUNT(*) FROM word_materials WHERE material_id = 1",
            (),
        )
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        0
    );
}

#[tokio::test]
async fn migration_ignores_legacy_and_stale_staging_when_current_exists() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);
    let staging_path = dir.path().join("wordbrain-v2.db.staging");

    let current = open(&current_path).await;
    schema::apply(&current).await.unwrap();
    current
        .execute(
            "INSERT INTO words (lemma, state, created_at, updated_at) VALUES ('current-only', 'known', 1, 1)",
            (),
        )
        .await
        .unwrap();
    drop(current);

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    drop(old);
    std::fs::write(&staging_path, b"stale staging must not be promoted").unwrap();

    let report = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap();
    assert_eq!(report.path, current_path);
    assert!(!report.migrated_from_legacy);

    let current = open(&current_path).await;
    let mut rows = current
        .query("SELECT lemma FROM words ORDER BY lemma", ())
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>(0).unwrap(), "current-only");
    assert!(rows.next().await.unwrap().is_none());
    assert!(
        staging_path.exists(),
        "existing current DB is authoritative; stale staging is not touched"
    );
}

#[tokio::test]
async fn migration_discards_preexisting_staging_before_legacy_promotion() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);
    let staging_path = dir.path().join("wordbrain-v2.db.staging");
    std::fs::write(&staging_path, b"junk").unwrap();
    std::fs::write(dir.path().join("wordbrain-v2.db.staging-wal"), b"junk-wal").unwrap();
    std::fs::write(dir.path().join("wordbrain-v2.db.staging-shm"), b"junk-shm").unwrap();

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    drop(old);

    let report = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap();
    assert_eq!(report.path, current_path);
    assert!(report.migrated_from_legacy);
    assert!(!staging_path.exists());
    assert!(!dir.path().join("wordbrain-v2.db.staging-wal").exists());
    assert!(!dir.path().join("wordbrain-v2.db.staging-shm").exists());
}

#[tokio::test]
async fn failed_legacy_migration_does_not_promote_or_leave_staging() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);
    let staging_path = dir.path().join("wordbrain-v2.db.staging");

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    old.execute(
        "INSERT INTO srs_schedule \
         (word_id, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, last_review, due) \
         VALUES (999, 1.0, 2.0, 0, 1, 1, 0, 1000, 2000)",
        (),
    )
    .await
    .unwrap();
    drop(old);

    let err = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("FOREIGN KEY") || err.contains("foreign key"),
        "unexpected migration error: {err}"
    );
    assert!(!current_path.exists());
    assert!(!staging_path.exists());
    assert!(old_path.exists());
}

#[tokio::test]
async fn preexisting_current_without_v2_schema_is_rejected_before_legacy_migration() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);

    let current = open(&current_path).await;
    create_legacy_schema(&current).await;
    seed_legacy_memory_fixture(&current).await;
    drop(current);

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    drop(old);

    let err = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("not a supported v2 WordBrain database"),
        "unexpected current-db validation error: {err}"
    );
    assert!(current_path.exists());
    assert!(old_path.exists());

    let current = open(&current_path).await;
    let mut rows = current
        .query("PRAGMA table_info(srs_schedule)", ())
        .await
        .unwrap();
    let mut saw_card_kind = false;
    while let Some(row) = rows.next().await.unwrap() {
        let column: String = row.get(1).unwrap();
        saw_card_kind |= column == "card_kind";
    }
    assert!(
        !saw_card_kind,
        "malformed current DB must not be rewritten in place"
    );
}

#[tokio::test]
async fn checkpoint_failure_aborts_legacy_migration_without_promotion() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);
    let staging_path = dir.path().join("wordbrain-v2.db.staging");

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    drop(old);

    let err = migrations::ensure_versioned_database_with_forced_checkpoint_failure(dir.path())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("forced checkpoint failure"),
        "unexpected error: {err}"
    );
    assert!(
        !current_path.exists(),
        "checkpoint failure must not promote staging"
    );
    assert!(!staging_path.exists(), "failed staging DB must be removed");
    assert!(
        old_path.exists(),
        "legacy source remains available for retry"
    );

    let old = open(&old_path).await;
    let mut rows = old
        .query("SELECT COUNT(*) FROM srs_schedule", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        2
    );
}

#[tokio::test]
async fn legacy_lock_is_held_until_current_path_is_promoted() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);
    let staging_path = dir.path().join("wordbrain-v2.db.staging");

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    seed_many_legacy_srs_rows(&old, 500).await;
    drop(old);

    let writer = open(&old_path).await;
    let migrate_dir = dir.path().to_path_buf();
    let migration =
        tokio::spawn(async move { migrations::ensure_versioned_database(&migrate_dir).await });

    for _ in 0..2_000 {
        if staging_path.exists() || current_path.exists() {
            break;
        }
        tokio::task::yield_now().await;
    }

    let mut write_succeeded = false;
    let mut wrote_before_current = false;
    for attempt in 0..5_000_i64 {
        let result = writer
            .execute(
                "INSERT OR REPLACE INTO settings (key, value, updated_at) \
                 VALUES ('migration-lock-probe', '\"ok\"', ?1)",
                turso::params![attempt],
            )
            .await;
        if result.is_ok() {
            write_succeeded = true;
            wrote_before_current = !current_path.exists();
            break;
        }
        tokio::task::yield_now().await;
    }

    let report = migration.await.expect("migration task panicked").unwrap();
    assert!(report.migrated_from_legacy);
    assert!(current_path.exists());
    assert!(
        write_succeeded,
        "probe write should succeed after the lock is released"
    );
    assert!(
        !wrote_before_current,
        "legacy writes must stay blocked until the v2 target has been promoted"
    );
}

#[tokio::test]
async fn legacy_write_lock_blocks_migration_without_new_target() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);
    let current_path = dir.path().join(migrations::CURRENT_DB_FILE);

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    old.execute("BEGIN IMMEDIATE;", ()).await.unwrap();

    let err = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("locked") || err.contains("busy") || err.contains("Busy"),
        "unexpected lock error: {err}"
    );
    assert!(!current_path.exists());
    old.execute("ROLLBACK;", ()).await.unwrap();
}

#[tokio::test]
async fn first_review_of_migrated_rebaseline_card_advances_epoch_and_preserves_history() {
    let dir = TempDir::new().expect("tempdir");
    let old_path = dir.path().join(migrations::LEGACY_DB_FILE);

    let old = open(&old_path).await;
    create_legacy_schema(&old).await;
    seed_legacy_memory_fixture(&old).await;
    drop(old);

    let report = migrations::ensure_versioned_database(dir.path())
        .await
        .unwrap();
    let conn = open(&report.path).await;
    let update = SchedulingUpdate {
        state: 1,
        learning_steps: 0,
        stability: 1.5,
        difficulty: 5.25,
        elapsed_days: 0,
        scheduled_days: 1,
        reps: 1,
        lapses: 0,
        last_review: Some(8000),
        due: 9000,
        scheduler_version: "test-fsrs".into(),
        params_json: "{\"request_retention\":0.9}".into(),
        prompt_json: "{\"gloss\":\"legacy rebaseline\"}".into(),
    };

    let out = apply_rating_with_operation_on_conn(
        &conn,
        "beta",
        CardKind::MeaningRecall,
        3,
        &update,
        8000,
        Some(0),
        "legacy-rebaseline-1",
        "beta-meaning-good",
    )
    .await
    .unwrap();
    assert_eq!(out.schedule_epoch, 1);
    assert_eq!(out.revision, 1);
    assert_eq!(out.reps, 1);

    let mut rows = conn
        .query(
            "SELECT schedule_epoch, legacy_status, reps, lapses, due, legacy_snapshot_json FROM srs_schedule \
             WHERE word_id = 2 AND card_kind = 'meaning_recall'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 1);
    assert_eq!(row.get::<Option<String>>(1).unwrap(), None);
    assert_eq!(row.get::<i64>(2).unwrap(), 1);
    assert_eq!(row.get::<i64>(3).unwrap(), 0);
    assert_eq!(row.get::<i64>(4).unwrap(), 9000);
    let legacy_snapshot: serde_json::Value =
        serde_json::from_str(&row.get::<String>(5).unwrap()).unwrap();
    assert_eq!(legacy_snapshot["reps"].as_i64(), Some(4));
    assert_eq!(legacy_snapshot["lapses"].as_i64(), Some(1));
    drop(rows);

    let mut rows = conn
        .query(
            "SELECT COUNT(*) FROM srs_review_log \
             WHERE word_id = 2 AND legacy_status = 'legacy'",
            (),
        )
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        2
    );
    drop(rows);

    let mut rows = conn
        .query(
            "SELECT schedule_epoch, operation_id, rating, legacy_status, before_json, after_json FROM srs_review_log \
             WHERE word_id = 2 ORDER BY id DESC LIMIT 1",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 1);
    assert_eq!(row.get::<String>(1).unwrap(), "legacy-rebaseline-1");
    assert_eq!(row.get::<i64>(2).unwrap(), 3);
    assert_eq!(row.get::<Option<String>>(3).unwrap(), None);
    let before: serde_json::Value = serde_json::from_str(&row.get::<String>(4).unwrap()).unwrap();
    let after: serde_json::Value = serde_json::from_str(&row.get::<String>(5).unwrap()).unwrap();
    assert_eq!(before["reps"].as_i64(), Some(4));
    assert_eq!(before["legacy_status"].as_str(), Some("needs_rebaseline"));
    assert_eq!(after["reps"].as_i64(), Some(1));
    assert_eq!(after["lapses"].as_i64(), Some(0));
}

#[tokio::test]
async fn add_to_srs_is_idempotent() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");

    let t0: i64 = 1_700_000_000_000;
    let first = add_to_srs_on_conn(&conn, "ephemeral", t0).await.unwrap();
    assert!(!first.already_scheduled);

    // Re-adding later should not overwrite the original schedule row.
    let second = add_to_srs_on_conn(&conn, "ephemeral", t0 + 5 * DAY_MS)
        .await
        .unwrap();
    assert!(second.already_scheduled, "second add must short-circuit");
    assert_eq!(second.due, t0, "existing due must not be reset");
}

#[tokio::test]
async fn is_in_srs_reports_existing_schedule() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("wordbrain.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");

    assert!(!is_in_srs_on_conn(&conn, "ephemeral").await.unwrap());

    let t0: i64 = 1_700_000_000_000;
    add_to_srs_on_conn(&conn, "ephemeral", t0).await.unwrap();

    assert!(is_in_srs_on_conn(&conn, "ephemeral").await.unwrap());
    assert!(is_in_srs_on_conn(&conn, " Ephemeral ").await.unwrap());
}
