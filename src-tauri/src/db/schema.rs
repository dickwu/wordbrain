//! Canonical DDL for the WordBrain SQLite schema.
//!
//! Mirrors §4 of `.omc/plans/wordbrain-v1.md`. Run once per connection via
//! `apply(&conn)` — every statement is idempotent (`IF NOT EXISTS`).

use turso::Connection;

use super::{names, DbResult};

/// Creates every table + index listed in §4 of the plan. Idempotent.
pub async fn apply(conn: &Connection) -> DbResult<()> {
    // 4.1 Canonical lemma table
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS words (
          id               INTEGER PRIMARY KEY AUTOINCREMENT,
          lemma            TEXT    NOT NULL UNIQUE,
          pos              TEXT,
          state            TEXT    NOT NULL DEFAULT 'unknown',
          state_source     TEXT,
          freq_rank        INTEGER,
          exposure_count   INTEGER NOT NULL DEFAULT 0,
          usage_count      INTEGER NOT NULL DEFAULT 0,
          first_seen_at    INTEGER,
          marked_known_at  INTEGER,
          user_note        TEXT,
          created_at       INTEGER NOT NULL,
          updated_at       INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_words_state      ON words(state);
        CREATE INDEX IF NOT EXISTS idx_words_freq_rank  ON words(freq_rank);
        ",
    )
    .await?;

    // 4.1c Proper-name allowlist. These rows are intentionally separate from
    // `words`: names should be ignored by reader highlighting without becoming
    // vocabulary, graph nodes, or SRS candidates.
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS known_names (
          name       TEXT PRIMARY KEY,
          source     TEXT    NOT NULL DEFAULT 'builtin',
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_known_names_source ON known_names(source);
        ",
    )
    .await?;
    names::seed_builtin_names_on_conn(conn).await?;

    // 4.1b Learning-loop telemetry. Older DBs predate `usage_count`, so we
    // ALTER it in when missing. The composite index powers the recent-words
    // selection on the Story / Writing surfaces (ORDER BY usage_count ASC,
    // first_seen_at DESC).
    if !column_exists(conn, "words", "usage_count").await? {
        conn.execute(
            "ALTER TABLE words ADD COLUMN usage_count INTEGER NOT NULL DEFAULT 0",
            (),
        )
        .await?;
    }
    conn.execute_batch(
        "
        CREATE INDEX IF NOT EXISTS idx_words_usage_count_first_seen
            ON words(usage_count, first_seen_at);
        ",
    )
    .await?;

    // 4.2 Surface-form → lemma map
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS word_surfaces (
          surface   TEXT PRIMARY KEY,
          lemma_id  INTEGER NOT NULL REFERENCES words(id) ON DELETE CASCADE
        );
        ",
    )
    .await?;

    // 4.3 Materials
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS materials (
          id                       INTEGER PRIMARY KEY AUTOINCREMENT,
          title                    TEXT    NOT NULL,
          source_kind              TEXT    NOT NULL,
          origin_path              TEXT,
          tiptap_json              TEXT    NOT NULL,
          raw_text                 TEXT    NOT NULL,
          total_tokens             INTEGER NOT NULL,
          unique_tokens            INTEGER NOT NULL,
          unknown_count_at_import  INTEGER NOT NULL,
          parent_material_id       INTEGER REFERENCES materials(id),
          chapter_index            INTEGER,
          mcq_payload              TEXT,
          created_at               INTEGER NOT NULL,
          read_at                  INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_materials_created ON materials(created_at);
        CREATE INDEX IF NOT EXISTS idx_materials_parent  ON materials(parent_material_id);
        ",
    )
    .await?;

    // 4.3b Backfill `mcq_payload` for DBs created before the learning-loop
    // migration. Stories (`source_kind = 'ai_story'`) stash the cloze blanks +
    // MCQ options here; writing submissions leave it NULL. Validation of the
    // expanded `source_kind` enum ('paste' | 'file' | 'url' | 'epub' |
    // 'epub_chapter' | 'ai_story' | 'writing_submission') happens at the IPC
    // boundary because SQLite cannot add a CHECK to an existing column without
    // a full table rebuild.
    if !column_exists(conn, "materials", "mcq_payload").await? {
        conn.execute("ALTER TABLE materials ADD COLUMN mcq_payload TEXT", ())
            .await?;
    }

    // 4.4 Bipartite word ↔ material edge
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS word_materials (
          word_id          INTEGER NOT NULL REFERENCES words(id) ON DELETE CASCADE,
          material_id      INTEGER NOT NULL REFERENCES materials(id) ON DELETE CASCADE,
          occurrence_count INTEGER NOT NULL,
          first_position   INTEGER NOT NULL,
          sentence_preview TEXT,
          PRIMARY KEY (word_id, material_id)
        );
        CREATE INDEX IF NOT EXISTS idx_wm_material ON word_materials(material_id);
        CREATE INDEX IF NOT EXISTS idx_wm_word     ON word_materials(word_id);
        ",
    )
    .await?;

    // 4.5 FSRS schedule + review log
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS srs_schedule (
          word_id           INTEGER NOT NULL REFERENCES words(id) ON DELETE CASCADE,
          card_kind         TEXT    NOT NULL DEFAULT 'meaning_recall'
                            CHECK(card_kind IN ('meaning_recall','form_recall')),
          state             INTEGER NOT NULL DEFAULT 0,
          learning_steps    INTEGER NOT NULL DEFAULT 0,
          stability         REAL    NOT NULL,
          difficulty        REAL    NOT NULL,
          elapsed_days      INTEGER NOT NULL,
          scheduled_days    INTEGER NOT NULL,
          reps              INTEGER NOT NULL DEFAULT 0,
          lapses            INTEGER NOT NULL DEFAULT 0,
          last_review       INTEGER,
          due               INTEGER NOT NULL,
          revision          INTEGER NOT NULL DEFAULT 0,
          schedule_epoch    INTEGER NOT NULL DEFAULT 0,
          scheduler_version TEXT    NOT NULL DEFAULT 'ts-fsrs',
          params_json       TEXT    NOT NULL DEFAULT '{}',
          prompt_json       TEXT    NOT NULL DEFAULT '{}',
          enabled           INTEGER NOT NULL DEFAULT 1,
          legacy_status     TEXT,
          legacy_snapshot_json TEXT,
          created_at        INTEGER NOT NULL DEFAULT 0,
          updated_at        INTEGER NOT NULL DEFAULT 0,
          PRIMARY KEY (word_id, card_kind)
        );
        CREATE INDEX IF NOT EXISTS idx_srs_due ON srs_schedule(enabled, due);

        CREATE TABLE IF NOT EXISTS srs_review_log (
          id                INTEGER PRIMARY KEY AUTOINCREMENT,
          word_id           INTEGER NOT NULL REFERENCES words(id),
          card_kind         TEXT    NOT NULL DEFAULT 'meaning_recall'
                            CHECK(card_kind IN ('meaning_recall','form_recall')),
          schedule_epoch    INTEGER NOT NULL DEFAULT 0,
          operation_id      TEXT,
          rating            INTEGER NOT NULL,
          reviewed_at       INTEGER NOT NULL,
          prev_stability    REAL,
          new_stability     REAL,
          before_json       TEXT,
          after_json        TEXT,
          params_json       TEXT,
          scheduler_version TEXT,
          legacy_status     TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_srs_review_word_kind_time
            ON srs_review_log(word_id, card_kind, reviewed_at DESC);
        ",
    )
    .await?;

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS learning_sessions (
          session_id     TEXT PRIMARY KEY,
          policy_version TEXT NOT NULL,
          timezone       TEXT NOT NULL,
          learning_day   TEXT NOT NULL,
          plan_json      TEXT NOT NULL,
          status         TEXT NOT NULL DEFAULT 'active'
                         CHECK(status IN ('active','paused','completed','failed')),
          created_at     INTEGER NOT NULL,
          updated_at     INTEGER NOT NULL,
          due_total      INTEGER NOT NULL DEFAULT 0,
          due_remaining  INTEGER NOT NULL DEFAULT 0,
          budget_task_count INTEGER NOT NULL DEFAULT 0,
          completed_budget_count INTEGER NOT NULL DEFAULT 0,
          session_minutes INTEGER NOT NULL DEFAULT 10,
          daily_new_limit INTEGER NOT NULL DEFAULT 5
        );

        CREATE TABLE IF NOT EXISTS learning_operations (
          operation_id      TEXT PRIMARY KEY,
          kind              TEXT NOT NULL,
          input_fingerprint TEXT NOT NULL,
          status            TEXT NOT NULL CHECK(status IN ('pending','completed','failed')),
          response_json     TEXT,
          error             TEXT,
          created_at        INTEGER NOT NULL,
          updated_at        INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS practice_attempts (
          attempt_id              TEXT PRIMARY KEY,
          operation_id            TEXT NOT NULL REFERENCES learning_operations(operation_id),
          session_id              TEXT REFERENCES learning_sessions(session_id),
          item_id                 TEXT,
          word_id                 INTEGER NOT NULL REFERENCES words(id),
          card_kind               TEXT CHECK(card_kind IN ('meaning_recall','form_recall')),
          activity                TEXT NOT NULL,
          outcome                 TEXT NOT NULL,
          rating                  INTEGER,
          assisted                INTEGER NOT NULL DEFAULT 0,
          revealed_before_answer  INTEGER NOT NULL DEFAULT 0,
          answer_json             TEXT,
          feedback_json           TEXT,
          occurred_at             INTEGER NOT NULL,
          duration_ms             INTEGER,
          material_id             INTEGER REFERENCES materials(id) ON DELETE SET NULL,
          prompt_version          TEXT,
          card_revision           INTEGER,
          UNIQUE(operation_id, word_id, activity)
        );
        CREATE INDEX IF NOT EXISTS idx_practice_attempts_word_time
            ON practice_attempts(word_id, occurred_at DESC);
        CREATE INDEX IF NOT EXISTS idx_learning_sessions_status_day
            ON learning_sessions(status, learning_day, updated_at);
        ",
    )
    .await?;

    // Internal v2 development builds briefly created `learning_sessions`
    // without these aggregate fields. Add them here as canonical startup
    // migrations so resume/hydration queries work immediately after
    // `schema::apply`.
    for (column, definition) in [
        ("due_total", "INTEGER NOT NULL DEFAULT 0"),
        ("due_remaining", "INTEGER NOT NULL DEFAULT 0"),
        ("budget_task_count", "INTEGER NOT NULL DEFAULT 0"),
        ("completed_budget_count", "INTEGER NOT NULL DEFAULT 0"),
        ("session_minutes", "INTEGER NOT NULL DEFAULT 10"),
        ("daily_new_limit", "INTEGER NOT NULL DEFAULT 5"),
    ] {
        if !column_exists(conn, "learning_sessions", column).await? {
            conn.execute(
                &format!("ALTER TABLE learning_sessions ADD COLUMN {column} {definition}"),
                (),
            )
            .await?;
        }
    }

    // 4.6 Key-value settings
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS settings (
          key        TEXT PRIMARY KEY,
          value      TEXT NOT NULL,
          updated_at INTEGER NOT NULL
        );
        ",
    )
    .await?;

    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES ('schema_version', '2', 0) \
         ON CONFLICT(key) DO UPDATE SET value = '2'",
        (),
    )
    .await?;

    // 4.6b Dictionary lookup history. The renderer keeps a localStorage
    // fallback for browser preview; Tauri stores the canonical local-first log
    // here so searches survive webview resets and app restarts.
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS lookup_history (
          lemma              TEXT PRIMARY KEY,
          lookup_count       INTEGER NOT NULL DEFAULT 1,
          first_looked_up_at INTEGER NOT NULL,
          last_looked_up_at  INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_lookup_history_last_seen
            ON lookup_history(last_looked_up_at DESC);
        ",
    )
    .await?;

    // 4.7 Per-event log for the learning-loop usage counter. Every
    // `register_word_use` IPC call inserts one row here so the +1 stream
    // is auditable / replayable independent of the cumulative counter on
    // the words row. Surface enum is enforced via CHECK because this table
    // is created fresh, never altered.
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS word_usage_log (
          id          INTEGER PRIMARY KEY AUTOINCREMENT,
          word_id     INTEGER NOT NULL REFERENCES words(id) ON DELETE CASCADE,
          surface     TEXT    NOT NULL CHECK(surface IN ('story_review','writing_train')),
          occurred_at TEXT    NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_word_usage_log_word_time
            ON word_usage_log(word_id, occurred_at DESC);
        ",
    )
    .await?;

    Ok(())
}

/// `true` when `table.column` already exists. Used by ALTER-style migrations
/// so re-launching against an upgraded DB is a clean no-op.
async fn column_exists(conn: &Connection, table: &str, column: &str) -> DbResult<bool> {
    // pragma_table_info is parametric in Turso; it returns one row per column
    // with `name` in slot 1.
    let sql = format!("PRAGMA table_info({table})");
    let mut rows = conn.query(&sql, ()).await?;
    while let Some(row) = rows.next().await? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}
