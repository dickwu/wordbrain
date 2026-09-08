//! Versioned database path preparation and legacy SRS migration.
//!
//! New binaries open `wordbrain-v2.db`. When only the legacy `wordbrain.db`
//! exists, migration reads it under an exclusive lock, builds a staging
//! v2 file, validates key row counts, then atomically promotes the staging DB
//! before releasing the legacy lock.

use std::path::{Path, PathBuf};

use serde_json::json;
use tokio::io::AsyncReadExt;
use turso::{Builder, Connection};

use super::{schema, DbResult};

pub const LEGACY_DB_FILE: &str = "wordbrain.db";
pub const CURRENT_DB_FILE: &str = "wordbrain-v2.db";
const STAGING_DB_FILE: &str = "wordbrain-v2.db.staging";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabasePrepareReport {
    pub path: PathBuf,
    pub migrated_from_legacy: bool,
}

pub async fn ensure_versioned_database(app_dir: &Path) -> DbResult<DatabasePrepareReport> {
    ensure_versioned_database_inner(app_dir, MigrationFaults::default()).await
}

#[doc(hidden)]
pub async fn ensure_versioned_database_with_forced_checkpoint_failure(
    app_dir: &Path,
) -> DbResult<DatabasePrepareReport> {
    ensure_versioned_database_inner(
        app_dir,
        MigrationFaults {
            fail_next_checkpoint: true,
        },
    )
    .await
}

#[derive(Debug, Clone, Copy, Default)]
struct MigrationFaults {
    fail_next_checkpoint: bool,
}

async fn ensure_versioned_database_inner(
    app_dir: &Path,
    faults: MigrationFaults,
) -> DbResult<DatabasePrepareReport> {
    tokio::fs::create_dir_all(app_dir).await?;
    let current_path = app_dir.join(CURRENT_DB_FILE);
    if current_path.exists() {
        validate_current_database(&current_path).await?;
        return Ok(DatabasePrepareReport {
            path: current_path,
            migrated_from_legacy: false,
        });
    }

    let legacy_path = app_dir.join(LEGACY_DB_FILE);
    if !legacy_path.exists() {
        initialise_empty_current(&current_path, faults).await?;
        return Ok(DatabasePrepareReport {
            path: current_path,
            migrated_from_legacy: false,
        });
    }

    migrate_legacy_to_current(&legacy_path, &current_path, faults).await?;
    Ok(DatabasePrepareReport {
        path: current_path,
        migrated_from_legacy: true,
    })
}

async fn initialise_empty_current(path: &Path, mut faults: MigrationFaults) -> DbResult<()> {
    let conn = open(path).await?;
    apply_pragmas(&conn).await;
    schema::apply(&conn).await?;
    checkpoint(&conn, &mut faults).await?;
    Ok(())
}

async fn migrate_legacy_to_current(
    legacy_path: &Path,
    current_path: &Path,
    mut faults: MigrationFaults,
) -> DbResult<()> {
    validate_legacy_wal_mode_header(legacy_path).await?;

    let staging_path = current_path.with_file_name(STAGING_DB_FILE);
    remove_if_exists(&staging_path).await?;

    let legacy = open(legacy_path).await?;
    legacy.execute("BEGIN EXCLUSIVE;", ()).await?;

    let result: DbResult<()> = async {
        let current = open(&staging_path).await?;
        apply_pragmas(&current).await;
        schema::apply(&current).await?;

        copy_words(&legacy, &current).await?;
        copy_known_names_if_present(&legacy, &current).await?;
        copy_materials(&legacy, &current).await?;
        copy_word_surfaces_if_present(&legacy, &current).await?;
        copy_word_materials(&legacy, &current).await?;
        copy_settings(&legacy, &current).await?;
        copy_lookup_history(&legacy, &current).await?;
        copy_word_usage_log(&legacy, &current).await?;
        copy_srs_schedule(&legacy, &current).await?;
        copy_srs_review_log(&legacy, &current).await?;

        validate_count(&legacy, &current, "words").await?;
        validate_count(&legacy, &current, "materials").await?;
        validate_count(&legacy, &current, "word_materials").await?;
        validate_count(&legacy, &current, "srs_schedule").await?;
        validate_count(&legacy, &current, "srs_review_log").await?;

        checkpoint(&current, &mut faults).await?;
        drop(current);
        Ok(())
    }
    .await;

    match result {
        Ok(()) => {
            let promote_result: DbResult<()> = async {
                tokio::fs::rename(&staging_path, current_path).await?;
                remove_sidecars_if_exists(&staging_path).await?;
                Ok(())
            }
            .await;
            let rollback_result = legacy.execute("ROLLBACK;", ()).await;
            drop(legacy);

            promote_result?;
            rollback_result?;
            Ok(())
        }
        Err(e) => {
            let _ = legacy.execute("ROLLBACK;", ()).await;
            let _ = remove_if_exists(&staging_path).await;
            Err(e)
        }
    }
}

async fn validate_legacy_wal_mode_header(legacy_path: &Path) -> DbResult<()> {
    let mut file = tokio::fs::File::open(legacy_path).await?;
    let mut header = [0_u8; 100];
    match file.read_exact(&mut header).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(format!("{} has a truncated SQLite header", legacy_path.display()).into());
        }
        Err(e) => return Err(e.into()),
    }
    if &header[..16] != b"SQLite format 3\0" {
        return Err(format!("{} is not a SQLite database", legacy_path.display()).into());
    }
    if header[18] != 2 || header[19] != 2 {
        return Err(format!(
            "{} is a rollback-journal SQLite database; open and close it with the previous WordBrain release before upgrading so it can be converted safely",
            legacy_path.display()
        )
        .into());
    }
    Ok(())
}

async fn open(path: &Path) -> DbResult<Connection> {
    let db = Builder::new_local(path.to_str().ok_or("non-utf8 db path")?)
        .build()
        .await?;
    Ok(db.connect()?)
}

async fn apply_pragmas(conn: &Connection) {
    let _ = conn.execute("PRAGMA foreign_keys = ON;", ()).await;
    let _ = conn.execute("PRAGMA journal_mode = WAL;", ()).await;
    let _ = conn.execute("PRAGMA synchronous = NORMAL;", ()).await;
}

async fn checkpoint(conn: &Connection, faults: &mut MigrationFaults) -> DbResult<()> {
    if faults.fail_next_checkpoint {
        faults.fail_next_checkpoint = false;
        return Err("forced checkpoint failure".into());
    }
    let mut rows = conn.query("PRAGMA wal_checkpoint(TRUNCATE);", ()).await?;
    while rows.next().await?.is_some() {}
    Ok(())
}

async fn validate_current_database(path: &Path) -> DbResult<()> {
    let conn = open(path).await?;
    apply_pragmas(&conn).await;
    let version = setting_value(&conn, "schema_version").await?;
    if version.as_deref() != Some("2") {
        return Err(format!(
            "{} exists but is not a supported v2 WordBrain database",
            path.display()
        )
        .into());
    }
    let mut rows = conn.query("PRAGMA table_info(srs_schedule)", ()).await?;
    let mut has_card_kind = false;
    let mut has_revision = false;
    while let Some(row) = rows.next().await? {
        let column: String = row.get(1)?;
        has_card_kind |= column == "card_kind";
        has_revision |= column == "revision";
    }
    if !has_card_kind || !has_revision {
        return Err(format!(
            "{} exists but does not have the v2 SRS schedule shape",
            path.display()
        )
        .into());
    }
    Ok(())
}

async fn setting_value(conn: &Connection, key: &str) -> DbResult<Option<String>> {
    if !table_exists(conn, "settings").await? {
        return Ok(None);
    }
    let mut rows = conn
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            turso::params![key],
        )
        .await?;
    Ok(rows
        .next()
        .await?
        .map(|row| row.get::<String>(0))
        .transpose()?)
}

async fn remove_if_exists(path: &Path) -> DbResult<()> {
    remove_sidecars_if_exists(path).await?;
    remove_file_if_exists(path).await
}

async fn remove_sidecars_if_exists(path: &Path) -> DbResult<()> {
    for candidate in [sidecar_path(path, "wal"), sidecar_path(path, "shm")] {
        remove_file_if_exists(&candidate).await?;
    }
    Ok(())
}

async fn remove_file_if_exists(path: &Path) -> DbResult<()> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    path.with_extension(format!(
        "{}-{suffix}",
        path.extension().and_then(|ext| ext.to_str()).unwrap_or("")
    ))
}

async fn table_exists(conn: &Connection, table: &str) -> DbResult<bool> {
    let mut rows = conn
        .query(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            turso::params![table],
        )
        .await?;
    Ok(rows.next().await?.is_some())
}

async fn copy_words(old: &Connection, new: &Connection) -> DbResult<()> {
    let mut rows = old
        .query(
            "SELECT id, lemma, pos, state, state_source, freq_rank, exposure_count, usage_count, \
                    first_seen_at, marked_known_at, user_note, created_at, updated_at FROM words",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        new.execute(
            "INSERT INTO words \
             (id, lemma, pos, state, state_source, freq_rank, exposure_count, usage_count, \
              first_seen_at, marked_known_at, user_note, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            turso::params![
                row.get::<i64>(0)?,
                row.get::<String>(1)?,
                row.get::<Option<String>>(2)?,
                row.get::<String>(3)?,
                row.get::<Option<String>>(4)?,
                row.get::<Option<i64>>(5)?,
                row.get::<i64>(6)?,
                row.get::<i64>(7)?,
                row.get::<Option<i64>>(8)?,
                row.get::<Option<i64>>(9)?,
                row.get::<Option<String>>(10)?,
                row.get::<i64>(11)?,
                row.get::<i64>(12)?,
            ],
        )
        .await?;
    }
    Ok(())
}

async fn copy_known_names_if_present(old: &Connection, new: &Connection) -> DbResult<()> {
    if !table_exists(old, "known_names").await? {
        return Ok(());
    }
    let mut rows = old
        .query(
            "SELECT name, source, created_at, updated_at FROM known_names",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        new.execute(
            "INSERT OR REPLACE INTO known_names (name, source, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4)",
            turso::params![
                row.get::<String>(0)?,
                row.get::<String>(1)?,
                row.get::<i64>(2)?,
                row.get::<i64>(3)?,
            ],
        )
        .await?;
    }
    Ok(())
}

async fn copy_materials(old: &Connection, new: &Connection) -> DbResult<()> {
    let mut rows = old
        .query(
            "SELECT id, title, source_kind, origin_path, tiptap_json, raw_text, total_tokens, \
                    unique_tokens, unknown_count_at_import, parent_material_id, chapter_index, \
                    mcq_payload, created_at, read_at FROM materials",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        new.execute(
            "INSERT INTO materials \
             (id, title, source_kind, origin_path, tiptap_json, raw_text, total_tokens, \
              unique_tokens, unknown_count_at_import, parent_material_id, chapter_index, \
              mcq_payload, created_at, read_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            turso::params![
                row.get::<i64>(0)?,
                row.get::<String>(1)?,
                row.get::<String>(2)?,
                row.get::<Option<String>>(3)?,
                row.get::<String>(4)?,
                row.get::<String>(5)?,
                row.get::<i64>(6)?,
                row.get::<i64>(7)?,
                row.get::<i64>(8)?,
                row.get::<Option<i64>>(9)?,
                row.get::<Option<i64>>(10)?,
                row.get::<Option<String>>(11)?,
                row.get::<i64>(12)?,
                row.get::<Option<i64>>(13)?,
            ],
        )
        .await?;
    }
    Ok(())
}

async fn copy_word_surfaces_if_present(old: &Connection, new: &Connection) -> DbResult<()> {
    if !table_exists(old, "word_surfaces").await? {
        return Ok(());
    }
    let mut rows = old
        .query("SELECT surface, lemma_id FROM word_surfaces", ())
        .await?;
    while let Some(row) = rows.next().await? {
        new.execute(
            "INSERT OR REPLACE INTO word_surfaces (surface, lemma_id) VALUES (?1, ?2)",
            turso::params![row.get::<String>(0)?, row.get::<i64>(1)?],
        )
        .await?;
    }
    Ok(())
}

async fn copy_word_materials(old: &Connection, new: &Connection) -> DbResult<()> {
    let mut rows = old
        .query(
            "SELECT word_id, material_id, occurrence_count, first_position, sentence_preview \
             FROM word_materials",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        new.execute(
            "INSERT INTO word_materials \
             (word_id, material_id, occurrence_count, first_position, sentence_preview) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            turso::params![
                row.get::<i64>(0)?,
                row.get::<i64>(1)?,
                row.get::<i64>(2)?,
                row.get::<i64>(3)?,
                row.get::<Option<String>>(4)?,
            ],
        )
        .await?;
    }
    Ok(())
}

async fn copy_settings(old: &Connection, new: &Connection) -> DbResult<()> {
    if !table_exists(old, "settings").await? {
        return Ok(());
    }
    let mut rows = old
        .query("SELECT key, value, updated_at FROM settings", ())
        .await?;
    while let Some(row) = rows.next().await? {
        let key: String = row.get(0)?;
        if key == "schema_version" {
            continue;
        }
        new.execute(
            "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
            turso::params![key, row.get::<String>(1)?, row.get::<i64>(2)?],
        )
        .await?;
    }
    Ok(())
}

async fn copy_lookup_history(old: &Connection, new: &Connection) -> DbResult<()> {
    if !table_exists(old, "lookup_history").await? {
        return Ok(());
    }
    let mut rows = old
        .query(
            "SELECT lemma, lookup_count, first_looked_up_at, last_looked_up_at FROM lookup_history",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        new.execute(
            "INSERT OR REPLACE INTO lookup_history \
             (lemma, lookup_count, first_looked_up_at, last_looked_up_at) VALUES (?1, ?2, ?3, ?4)",
            turso::params![
                row.get::<String>(0)?,
                row.get::<i64>(1)?,
                row.get::<i64>(2)?,
                row.get::<i64>(3)?,
            ],
        )
        .await?;
    }
    Ok(())
}

async fn copy_word_usage_log(old: &Connection, new: &Connection) -> DbResult<()> {
    if !table_exists(old, "word_usage_log").await? {
        return Ok(());
    }
    let mut rows = old
        .query(
            "SELECT id, word_id, surface, occurred_at FROM word_usage_log",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        new.execute(
            "INSERT INTO word_usage_log (id, word_id, surface, occurred_at) VALUES (?1, ?2, ?3, ?4)",
            turso::params![
                row.get::<i64>(0)?,
                row.get::<i64>(1)?,
                row.get::<String>(2)?,
                row.get::<String>(3)?,
            ],
        )
        .await?;
    }
    Ok(())
}

async fn copy_srs_schedule(old: &Connection, new: &Connection) -> DbResult<()> {
    let mut rows = old
        .query(
            "SELECT word_id, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, \
                    last_review, due FROM srs_schedule ORDER BY word_id",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        let word_id: i64 = row.get(0)?;
        let reps: i64 = row.get(5)?;
        let legacy_status = if reps == 0 {
            "legacy_new"
        } else {
            "needs_rebaseline"
        };
        let legacy_snapshot = json!({
            "word_id": word_id,
            "stability": row.get::<f64>(1)?,
            "difficulty": row.get::<f64>(2)?,
            "elapsed_days": row.get::<i64>(3)?,
            "scheduled_days": row.get::<i64>(4)?,
            "reps": reps,
            "lapses": row.get::<i64>(6)?,
            "last_review": row.get::<Option<i64>>(7)?,
            "due": row.get::<i64>(8)?,
        });
        let now = row.get::<i64>(8)?;
        new.execute(
            "INSERT INTO srs_schedule \
             (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, \
              scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, \
              scheduler_version, params_json, prompt_json, enabled, legacy_status, \
              legacy_snapshot_json, created_at, updated_at) \
             VALUES (?1, 'meaning_recall', 0, 0, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, \
                     0, 0, 'legacy-unknown', '{}', '{}', 1, ?10, ?11, ?12, ?12)",
            turso::params![
                word_id,
                row.get::<f64>(1)?,
                row.get::<f64>(2)?,
                row.get::<i64>(3)?,
                row.get::<i64>(4)?,
                reps,
                row.get::<i64>(6)?,
                row.get::<Option<i64>>(7)?,
                row.get::<i64>(8)?,
                legacy_status,
                legacy_snapshot.to_string(),
                now,
            ],
        )
        .await?;
    }
    Ok(())
}

async fn copy_srs_review_log(old: &Connection, new: &Connection) -> DbResult<()> {
    let mut rows = old
        .query(
            "SELECT id, word_id, rating, reviewed_at, prev_stability, new_stability \
             FROM srs_review_log ORDER BY id",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        new.execute(
            "INSERT INTO srs_review_log \
             (id, word_id, card_kind, schedule_epoch, rating, reviewed_at, prev_stability, \
              new_stability, legacy_status) \
             VALUES (?1, ?2, 'meaning_recall', 0, ?3, ?4, ?5, ?6, 'legacy')",
            turso::params![
                row.get::<i64>(0)?,
                row.get::<i64>(1)?,
                row.get::<i64>(2)?,
                row.get::<i64>(3)?,
                row.get::<Option<f64>>(4)?,
                row.get::<Option<f64>>(5)?,
            ],
        )
        .await?;
    }
    Ok(())
}

async fn validate_count(old: &Connection, new: &Connection, table: &str) -> DbResult<()> {
    if !table_exists(old, table).await? {
        return Ok(());
    }
    let old_count = count_rows(old, table).await?;
    let new_count = count_rows(new, table).await?;
    if old_count != new_count {
        return Err(format!(
            "migration count mismatch for {table}: old={old_count} new={new_count}"
        )
        .into());
    }
    Ok(())
}

async fn count_rows(conn: &Connection, table: &str) -> DbResult<i64> {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    let mut rows = conn.query(&sql, ()).await?;
    Ok(rows
        .next()
        .await?
        .map(|row| row.get::<i64>(0))
        .transpose()?
        .unwrap_or(0))
}
