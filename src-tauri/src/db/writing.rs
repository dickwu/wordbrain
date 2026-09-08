//! Writing Train persistence.
//!
//! Submissions are saved as `materials` rows with `source_kind = 'writing_submission'`
//! so they re-appear in the Library and contribute to the bipartite
//! `word_materials` graph just like any other reading material. The full
//! `WritingFeedback` payload (corrected text, diff spans, verdict, explanation,
//! synonym spans) lives alongside in `materials.mcq_payload` as a JSON blob —
//! we reuse the `mcq_payload` slot worker-schema added rather than introducing a
//! third TEXT column.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use turso::Connection;

use super::{get_connection, now_ms, DbResult};
use crate::db::usage::SURFACE_WRITING_TRAIN;

/// `source_kind` value the IPC handler must validate before INSERTing — SQLite
/// can't gain a CHECK constraint via ALTER, so the enum lives at the IPC edge.
pub const SOURCE_KIND_WRITING_SUBMISSION: &str = "writing_submission";

/// Diff span returned by the AI grader. Mirrors the JSON the prompt schema
/// declares (see `ai::prompts::writing_grade::schema`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffSpan {
    pub from: i64,
    pub to: i64,
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SynonymSpan {
    pub from: i64,
    pub to: i64,
    pub synonyms: Vec<String>,
}

/// Full feedback object returned to the renderer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WritingFeedback {
    pub material_id: i64,
    pub corrected_text: String,
    pub diff_spans: Vec<DiffSpan>,
    pub usage_verdict: String,
    pub usage_explanation: String,
    pub synonym_spans: Vec<SynonymSpan>,
    /// Post-increment usage counter for the target word (after the +1 from
    /// `register_word_use`).
    pub new_usage_count: i64,
    pub operation_id: String,
    pub attempt_id: String,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct WritingInsertInput<'a> {
    pub title: &'a str,
    pub raw_text: &'a str,
    pub corrected_text: &'a str,
    pub tiptap_json: &'a str,
    pub feedback_payload: &'a Value,
    pub word_ids: &'a [i64],
    pub total_tokens: i64,
    pub unique_tokens: i64,
}

#[derive(Debug, Clone)]
pub struct WritingSubmissionStartInput<'a> {
    pub operation_id: &'a str,
    pub attempt_id: &'a str,
    pub input_fingerprint: &'a str,
    pub title: &'a str,
    pub raw_text: &'a str,
    pub tiptap_json: &'a str,
    pub target_word_id: i64,
    pub word_ids: &'a [i64],
    pub usage_word_ids: &'a [i64],
    pub total_tokens: i64,
    pub unique_tokens: i64,
}

#[derive(Debug, Clone)]
pub struct WritingSubmissionStart {
    pub operation_id: String,
    pub attempt_id: String,
    pub material_id: i64,
    pub new_usage_count: i64,
    pub completed_feedback: Option<WritingFeedback>,
}

/// Persist one writing submission. Returns the new `materials.id`.
pub async fn insert_writing_on_conn(
    conn: &Connection,
    input: &WritingInsertInput<'_>,
) -> DbResult<i64> {
    let now = now_ms();

    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx: DbResult<i64> = async {
        conn.execute(
            "INSERT INTO materials \
               (title, source_kind, origin_path, tiptap_json, raw_text, \
                total_tokens, unique_tokens, unknown_count_at_import, \
                parent_material_id, chapter_index, mcq_payload, created_at) \
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, 0, NULL, NULL, ?7, ?8)",
            turso::params![
                input.title,
                SOURCE_KIND_WRITING_SUBMISSION,
                input.tiptap_json,
                input.raw_text,
                input.total_tokens,
                input.unique_tokens,
                input.feedback_payload.to_string(),
                now,
            ],
        )
        .await?;

        let material_id = last_insert_rowid(conn).await?;

        for (i, word_id) in input.word_ids.iter().enumerate() {
            conn.execute(
                "INSERT INTO word_materials \
                   (word_id, material_id, occurrence_count, first_position, sentence_preview) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(word_id, material_id) DO UPDATE SET \
                   occurrence_count = excluded.occurrence_count, \
                   first_position   = excluded.first_position, \
                   sentence_preview = excluded.sentence_preview",
                turso::params![
                    *word_id,
                    material_id,
                    1_i64,
                    i as i64,
                    Some(input.corrected_text),
                ],
            )
            .await?;
        }

        let mut rows = conn
            .query(
                "SELECT COUNT(DISTINCT wm.word_id) FROM word_materials wm \
                   JOIN words w ON w.id = wm.word_id \
                  WHERE wm.material_id = ?1 AND w.state <> 'known'",
                turso::params![material_id],
            )
            .await?;
        let unknown_count: i64 = if let Some(row) = rows.next().await? {
            row.get::<i64>(0)?
        } else {
            0
        };
        drop(rows);
        conn.execute(
            "UPDATE materials SET unknown_count_at_import = ?1 WHERE id = ?2",
            turso::params![unknown_count, material_id],
        )
        .await?;

        Ok(material_id)
    }
    .await;

    match tx {
        Ok(id) => {
            conn.execute("COMMIT;", ()).await?;
            Ok(id)
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK;", ()).await;
            Err(e)
        }
    }
}

pub async fn insert_writing(input: &WritingInsertInput<'_>) -> DbResult<i64> {
    let conn = get_connection()?.lock().await;
    insert_writing_on_conn(&conn, input).await
}

pub async fn start_writing_submission_on_conn(
    conn: &Connection,
    input: &WritingSubmissionStartInput<'_>,
) -> DbResult<WritingSubmissionStart> {
    ensure_activity_tables_on_conn(conn).await?;
    let now = now_ms();

    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx: DbResult<WritingSubmissionStart> = async {
        if let Some(existing) =
            existing_writing_operation(conn, input.operation_id, input.input_fingerprint).await?
        {
            return Ok(existing);
        }

        conn.execute(
            "INSERT INTO learning_operations \
               (operation_id, kind, input_fingerprint, status, response_json, error, created_at, updated_at) \
             VALUES (?1, 'writing_feedback', ?2, 'pending', NULL, NULL, ?3, ?3)",
            turso::params![input.operation_id, input.input_fingerprint, now],
        )
        .await?;

        let pending_payload = serde_json::json!({
            "status": "pending_feedback",
            "original_text": input.raw_text,
            "prompt_version": null,
        });
        conn.execute(
            "INSERT INTO materials \
               (title, source_kind, origin_path, tiptap_json, raw_text, \
                total_tokens, unique_tokens, unknown_count_at_import, \
                parent_material_id, chapter_index, mcq_payload, created_at) \
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, 0, NULL, NULL, ?7, ?8)",
            turso::params![
                input.title,
                SOURCE_KIND_WRITING_SUBMISSION,
                input.tiptap_json,
                input.raw_text,
                input.total_tokens,
                input.unique_tokens,
                pending_payload.to_string(),
                now,
            ],
        )
        .await?;

        let material_id = last_insert_rowid(conn).await?;
        for (i, word_id) in input.word_ids.iter().enumerate() {
            conn.execute(
                "INSERT INTO word_materials \
                   (word_id, material_id, occurrence_count, first_position, sentence_preview) \
                 VALUES (?1, ?2, 1, ?3, ?4) \
                 ON CONFLICT(word_id, material_id) DO UPDATE SET \
                   occurrence_count = excluded.occurrence_count, \
                   first_position   = excluded.first_position, \
                   sentence_preview = excluded.sentence_preview",
                turso::params![*word_id, material_id, i as i64, Some(input.raw_text)],
            )
            .await?;
        }
        refresh_unknown_count(conn, material_id).await?;

        let mut rows = conn
            .query(
                "SELECT usage_count FROM words WHERE id = ?1",
                turso::params![input.target_word_id],
            )
            .await?;
        let mut new_usage_count = match rows.next().await? {
            Some(row) => row.get(0)?,
            None => return Err(format!("word_id {} not found", input.target_word_id).into()),
        };
        drop(rows);
        for word_id in input.usage_word_ids {
            conn.execute(
                "UPDATE words SET usage_count = usage_count + 1, updated_at = ?1 WHERE id = ?2",
                turso::params![now, *word_id],
            )
            .await?;
            if *word_id == input.target_word_id {
                let mut rows = conn
                    .query(
                        "SELECT usage_count FROM words WHERE id = ?1",
                        turso::params![input.target_word_id],
                    )
                    .await?;
                new_usage_count = match rows.next().await? {
                    Some(row) => row.get(0)?,
                    None => return Err(format!("word_id {} not found", input.target_word_id).into()),
                };
            }
            conn.execute(
                "INSERT INTO word_usage_log (word_id, surface) VALUES (?1, ?2)",
                turso::params![*word_id, SURFACE_WRITING_TRAIN],
            )
            .await?;
        }

        let attempt_payload = serde_json::json!({
            "original_text": input.raw_text,
            "status": "unassessed",
        });
        conn.execute(
            "INSERT INTO practice_attempts \
               (attempt_id, operation_id, material_id, word_id, activity, outcome, assisted, \
                revealed_before_answer, answer_json, feedback_json, occurred_at, duration_ms) \
             VALUES (?1, ?2, ?3, ?4, 'writing_train', 'unassessed', 0, 0, ?5, NULL, ?6, NULL)",
            turso::params![
                input.attempt_id,
                input.operation_id,
                material_id,
                input.target_word_id,
                attempt_payload.to_string(),
                now,
            ],
        )
        .await?;

        Ok(WritingSubmissionStart {
            operation_id: input.operation_id.to_string(),
            attempt_id: input.attempt_id.to_string(),
            material_id,
            new_usage_count,
            completed_feedback: None,
        })
    }
    .await;

    match tx {
        Ok(out) => {
            conn.execute("COMMIT;", ()).await?;
            Ok(out)
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK;", ()).await;
            Err(e)
        }
    }
}

pub async fn start_writing_submission(
    input: &WritingSubmissionStartInput<'_>,
) -> DbResult<WritingSubmissionStart> {
    let conn = get_connection()?.lock().await;
    start_writing_submission_on_conn(&conn, input).await
}

pub async fn complete_writing_feedback_on_conn(
    conn: &Connection,
    operation_id: &str,
    input_fingerprint: &str,
    material_id: i64,
    attempt_id: &str,
    feedback: &WritingFeedback,
    feedback_payload: &Value,
) -> DbResult<WritingFeedback> {
    ensure_activity_tables_on_conn(conn).await?;
    let now = now_ms();

    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx: DbResult<WritingFeedback> = async {
        let mut rows = conn
            .query(
                "SELECT status, input_fingerprint, response_json \
                   FROM learning_operations WHERE operation_id = ?1",
                turso::params![operation_id],
            )
            .await?;
        let Some(row) = rows.next().await? else {
            return Err(format!("operation_id {operation_id} not found").into());
        };
        let status: String = row.get(0)?;
        let stored_fingerprint: String = row.get(1)?;
        if stored_fingerprint != input_fingerprint {
            return Err(format!("operation_id {operation_id} reused with different input").into());
        }
        if status == "completed" {
            let response: String = row
                .get::<String>(2)
                .map_err(|e| format!("completed operation missing response_json: {e}"))?;
            return serde_json::from_str(&response)
                .map_err(|e| format!("writing feedback replay parse: {e}").into());
        }
        drop(rows);

        let (stored_attempt_id, stored_material_id, target_word_id) =
            writing_attempt_identity(conn, operation_id).await?;
        if stored_attempt_id != attempt_id || stored_material_id != material_id {
            return Err(format!(
                "operation_id {operation_id} does not match original writing attempt"
            )
            .into());
        }

        let mut durable_feedback = feedback.clone();
        durable_feedback.new_usage_count = read_word_usage_count(conn, target_word_id).await?;
        let response_json = serde_json::to_string(&durable_feedback)?;
        conn.execute(
            "UPDATE materials SET mcq_payload = ?1 WHERE id = ?2 AND source_kind = ?3",
            turso::params![
                feedback_payload.to_string(),
                material_id,
                SOURCE_KIND_WRITING_SUBMISSION
            ],
        )
        .await?;
        conn.execute(
            "UPDATE practice_attempts \
                SET outcome = ?1, feedback_json = ?2 \
              WHERE attempt_id = ?3 AND operation_id = ?4",
            turso::params![
                durable_feedback.usage_verdict.as_str(),
                feedback_payload.to_string(),
                attempt_id,
                operation_id,
            ],
        )
        .await?;
        conn.execute(
            "UPDATE learning_operations \
                SET status = 'completed', response_json = ?1, error = NULL, updated_at = ?2 \
              WHERE operation_id = ?3",
            turso::params![response_json, now, operation_id],
        )
        .await?;
        Ok(durable_feedback)
    }
    .await;

    match tx {
        Ok(out) => {
            conn.execute("COMMIT;", ()).await?;
            Ok(out)
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK;", ()).await;
            Err(e)
        }
    }
}

pub async fn complete_writing_feedback(
    operation_id: &str,
    input_fingerprint: &str,
    material_id: i64,
    attempt_id: &str,
    feedback: &WritingFeedback,
    feedback_payload: &Value,
) -> DbResult<WritingFeedback> {
    let conn = get_connection()?.lock().await;
    complete_writing_feedback_on_conn(
        &conn,
        operation_id,
        input_fingerprint,
        material_id,
        attempt_id,
        feedback,
        feedback_payload,
    )
    .await
}

/// Resolve every lemma in `lemmas` to its `(id, lemma)` pair. Lemmas absent
/// from the `words` table are silently dropped — only matching rows come back.
pub async fn resolve_lemmas_on_conn(
    conn: &Connection,
    lemmas: &[String],
) -> DbResult<Vec<(i64, String)>> {
    let mut out = Vec::with_capacity(lemmas.len());
    for lemma in lemmas {
        let key = lemma.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        let mut rows = conn
            .query(
                "SELECT id, lemma FROM words WHERE lemma = ?1",
                turso::params![key],
            )
            .await?;
        if let Some(row) = rows.next().await? {
            out.push((row.get::<i64>(0)?, row.get::<String>(1)?));
        }
    }
    Ok(out)
}

pub async fn resolve_lemmas(lemmas: &[String]) -> DbResult<Vec<(i64, String)>> {
    let conn = get_connection()?.lock().await;
    resolve_lemmas_on_conn(&conn, lemmas).await
}

/// Pull the top `limit` lemmas where `state='known'`, ordered by the smallest
/// (most common) `freq_rank`. Used to bound the prompt's known-words list so
/// the writing-grade explanation only uses words the learner already knows.
pub async fn top_known_by_freq_on_conn(conn: &Connection, limit: u32) -> DbResult<Vec<String>> {
    let mut rows = conn
        .query(
            "SELECT lemma FROM words \
              WHERE state = 'known' AND freq_rank IS NOT NULL \
              ORDER BY freq_rank ASC \
              LIMIT ?1",
            turso::params![limit as i64],
        )
        .await?;
    let mut out = Vec::with_capacity(limit as usize);
    while let Some(row) = rows.next().await? {
        out.push(row.get::<String>(0)?);
    }
    Ok(out)
}

pub async fn top_known_by_freq(limit: u32) -> DbResult<Vec<String>> {
    let conn = get_connection()?.lock().await;
    top_known_by_freq_on_conn(&conn, limit).await
}

async fn last_insert_rowid(conn: &Connection) -> DbResult<i64> {
    let mut rows = conn.query("SELECT last_insert_rowid()", ()).await?;
    if let Some(row) = rows.next().await? {
        Ok(row.get::<i64>(0)?)
    } else {
        Err("last_insert_rowid returned no rows".into())
    }
}

async fn ensure_activity_tables_on_conn(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        "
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
          material_id             INTEGER REFERENCES materials(id) ON DELETE SET NULL,
          word_id                 INTEGER REFERENCES words(id) ON DELETE SET NULL,
          activity                TEXT NOT NULL,
          outcome                 TEXT NOT NULL,
          assisted                INTEGER NOT NULL DEFAULT 0,
          revealed_before_answer  INTEGER NOT NULL DEFAULT 0,
          answer_json             TEXT NOT NULL,
          feedback_json           TEXT,
          occurred_at             INTEGER NOT NULL,
          duration_ms             INTEGER
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_practice_attempts_operation_activity_word
          ON practice_attempts(operation_id, activity, word_id);
        ",
    )
    .await?;
    Ok(())
}

async fn existing_writing_operation(
    conn: &Connection,
    operation_id: &str,
    input_fingerprint: &str,
) -> DbResult<Option<WritingSubmissionStart>> {
    let mut rows = conn
        .query(
            "SELECT status, input_fingerprint, response_json \
               FROM learning_operations WHERE operation_id = ?1",
            turso::params![operation_id],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Ok(None);
    };
    let status: String = row.get(0)?;
    let stored_fingerprint: String = row.get(1)?;
    if stored_fingerprint != input_fingerprint {
        return Err(format!("operation_id {operation_id} reused with different input").into());
    }
    let response_json = nullable_string(&row, 2)?;
    drop(rows);

    let (attempt_id, material_id, target_word_id) =
        writing_attempt_identity(conn, operation_id).await?;
    let new_usage_count = read_word_usage_count(conn, target_word_id).await?;

    let completed_feedback = if status == "completed" {
        Some(
            serde_json::from_str(
                response_json
                    .as_deref()
                    .ok_or("completed writing operation missing response_json")?,
            )
            .map_err(|e| format!("writing feedback replay parse: {e}"))?,
        )
    } else {
        None
    };

    Ok(Some(WritingSubmissionStart {
        operation_id: operation_id.to_string(),
        attempt_id,
        material_id,
        new_usage_count,
        completed_feedback,
    }))
}

async fn writing_attempt_identity(
    conn: &Connection,
    operation_id: &str,
) -> DbResult<(String, i64, i64)> {
    let mut rows = conn
        .query(
            "SELECT attempt_id, material_id, word_id FROM practice_attempts WHERE operation_id = ?1 LIMIT 1",
            turso::params![operation_id],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Err(format!("operation_id {operation_id} has no writing attempt").into());
    };
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}

async fn read_word_usage_count(conn: &Connection, word_id: i64) -> DbResult<i64> {
    let mut rows = conn
        .query(
            "SELECT usage_count FROM words WHERE id = ?1",
            turso::params![word_id],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(row.get(0)?),
        None => Err(format!("word_id {word_id} not found").into()),
    }
}

async fn refresh_unknown_count(conn: &Connection, material_id: i64) -> DbResult<()> {
    let mut rows = conn
        .query(
            "SELECT COUNT(DISTINCT wm.word_id) FROM word_materials wm \
               JOIN words w ON w.id = wm.word_id \
              WHERE wm.material_id = ?1 AND w.state <> 'known'",
            turso::params![material_id],
        )
        .await?;
    let unknown_count: i64 = if let Some(row) = rows.next().await? {
        row.get::<i64>(0)?
    } else {
        0
    };
    drop(rows);
    conn.execute(
        "UPDATE materials SET unknown_count_at_import = ?1 WHERE id = ?2",
        turso::params![unknown_count, material_id],
    )
    .await?;
    Ok(())
}

fn nullable_string(row: &turso::Row, col: usize) -> DbResult<Option<String>> {
    match row.get_value(col)? {
        turso::Value::Null => Ok(None),
        turso::Value::Text(s) => Ok(Some(s)),
        _ => Err("expected nullable text column".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turso::Builder;

    async fn setup_db() -> Connection {
        let db = Builder::new_local(":memory:")
            .build()
            .await
            .expect("build in-memory turso");
        let conn = db.connect().expect("connect in-memory turso");
        crate::db::schema::apply(&conn).await.expect("apply schema");
        conn
    }

    async fn seed_word(conn: &Connection, lemma: &str, state: &str, freq_rank: Option<i64>) -> i64 {
        let now = now_ms();
        conn.execute(
            "INSERT INTO words \
               (lemma, state, state_source, freq_rank, first_seen_at, created_at, updated_at) \
             VALUES (?1, ?2, 'test', ?3, ?4, ?4, ?4)",
            turso::params![lemma, state, freq_rank, now],
        )
        .await
        .unwrap();
        let mut rows = conn
            .query(
                "SELECT id FROM words WHERE lemma = ?1",
                turso::params![lemma],
            )
            .await
            .unwrap();
        rows.next().await.unwrap().unwrap().get(0).unwrap()
    }

    #[tokio::test]
    async fn insert_writing_persists_material_and_edges() {
        let conn = setup_db().await;
        let alpha = seed_word(&conn, "alpha", "learning", Some(100)).await;

        let payload = serde_json::json!({
            "corrected_text": "alpha is brilliant.",
            "usage_verdict": "correct",
        });
        let input = WritingInsertInput {
            title: "alpha · writing",
            raw_text: "alpha: i think alpha is brilliant.",
            corrected_text: "alpha is brilliant.",
            tiptap_json: "{\"type\":\"doc\",\"content\":[]}",
            feedback_payload: &payload,
            word_ids: &[alpha],
            total_tokens: 5,
            unique_tokens: 4,
        };
        let id = insert_writing_on_conn(&conn, &input).await.unwrap();
        assert!(id > 0);

        // The materials row exists with the right source_kind + payload.
        let mut rows = conn
            .query(
                "SELECT source_kind, mcq_payload FROM materials WHERE id = ?1",
                turso::params![id],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        let kind: String = row.get(0).unwrap();
        let payload_str: String = row.get(1).unwrap();
        assert_eq!(kind, SOURCE_KIND_WRITING_SUBMISSION);
        assert!(payload_str.contains("brilliant"));

        // Edge exists for the target word.
        let mut rows = conn
            .query(
                "SELECT word_id FROM word_materials WHERE material_id = ?1",
                turso::params![id],
            )
            .await
            .unwrap();
        let mut ids = Vec::new();
        while let Some(r) = rows.next().await.unwrap() {
            ids.push(r.get::<i64>(0).unwrap());
        }
        assert_eq!(ids, vec![alpha]);
    }

    #[tokio::test]
    async fn resolve_lemmas_skips_missing_and_lowercases() {
        let conn = setup_db().await;
        seed_word(&conn, "alpha", "learning", None).await;
        seed_word(&conn, "bravo", "learning", None).await;

        let resolved = resolve_lemmas_on_conn(
            &conn,
            &[
                "Alpha".to_string(),
                "  bravo  ".to_string(),
                "missing".to_string(),
                "".to_string(),
            ],
        )
        .await
        .unwrap();
        let lemmas: Vec<&str> = resolved.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(lemmas, vec!["alpha", "bravo"]);
    }

    #[tokio::test]
    async fn top_known_by_freq_orders_by_rank_ascending() {
        let conn = setup_db().await;
        seed_word(&conn, "the", "known", Some(1)).await;
        seed_word(&conn, "a", "known", Some(5)).await;
        seed_word(&conn, "alpha", "known", Some(10)).await;
        // Excluded — not known.
        seed_word(&conn, "bravo", "learning", Some(2)).await;
        // Excluded — no freq_rank.
        seed_word(&conn, "charlie", "known", None).await;

        let out = top_known_by_freq_on_conn(&conn, 10).await.unwrap();
        assert_eq!(out, vec!["the", "a", "alpha"]);
    }

    #[tokio::test]
    async fn start_writing_submission_persists_unassessed_attempt_and_usage_once() {
        let conn = setup_db().await;
        let alpha = seed_word(&conn, "alpha", "learning", Some(100)).await;
        let input = WritingSubmissionStartInput {
            operation_id: "writing-op-1",
            attempt_id: "writing-attempt-1",
            input_fingerprint: "same-input",
            title: "Writing alpha",
            raw_text: "alpha made the sentence clear.",
            tiptap_json: "{\"type\":\"doc\",\"content\":[]}",
            target_word_id: alpha,
            word_ids: &[alpha],
            usage_word_ids: &[alpha],
            total_tokens: 5,
            unique_tokens: 5,
        };

        let first = start_writing_submission_on_conn(&conn, &input)
            .await
            .unwrap();
        let replay = start_writing_submission_on_conn(&conn, &input)
            .await
            .unwrap();

        assert_eq!(first.material_id, replay.material_id);
        assert_eq!(first.attempt_id, replay.attempt_id);
        assert_eq!(first.new_usage_count, 1);
        assert_eq!(replay.new_usage_count, 1);
        assert!(replay.completed_feedback.is_none());

        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM practice_attempts WHERE operation_id = ?1 AND outcome = 'unassessed'",
                turso::params!["writing-op-1"],
            )
            .await
            .unwrap();
        let attempts: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(attempts, 1);

        let mut rows = conn
            .query(
                "SELECT usage_count FROM words WHERE id = ?1",
                turso::params![alpha],
            )
            .await
            .unwrap();
        let usage_count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(usage_count, 1);

        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM word_usage_log WHERE word_id = ?1",
                turso::params![alpha],
            )
            .await
            .unwrap();
        let usage_rows: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(usage_rows, 1);
    }

    #[tokio::test]
    async fn start_writing_submission_can_associate_target_without_counting_usage() {
        let conn = setup_db().await;
        let alpha = seed_word(&conn, "alpha", "learning", Some(100)).await;
        let input = WritingSubmissionStartInput {
            operation_id: "writing-op-no-use",
            attempt_id: "writing-attempt-no-use",
            input_fingerprint: "same-input",
            title: "Writing alpha",
            raw_text: "alpha: the sentence avoids the prompt word.",
            tiptap_json: "{\"type\":\"doc\",\"content\":[]}",
            target_word_id: alpha,
            word_ids: &[alpha],
            usage_word_ids: &[],
            total_tokens: 7,
            unique_tokens: 7,
        };

        let started = start_writing_submission_on_conn(&conn, &input)
            .await
            .unwrap();

        assert_eq!(started.new_usage_count, 0);
        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM word_materials WHERE material_id = ?1 AND word_id = ?2",
                turso::params![started.material_id, alpha],
            )
            .await
            .unwrap();
        let edges: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(edges, 1, "target remains associated with the prompt");

        let mut rows = conn
            .query(
                "SELECT usage_count FROM words WHERE id = ?1",
                turso::params![alpha],
            )
            .await
            .unwrap();
        let usage_count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(usage_count, 0);
    }

    #[tokio::test]
    async fn complete_writing_feedback_replays_without_duplicate_material_or_usage() {
        let conn = setup_db().await;
        let alpha = seed_word(&conn, "alpha", "learning", Some(100)).await;
        let start_input = WritingSubmissionStartInput {
            operation_id: "writing-op-2",
            attempt_id: "writing-attempt-2",
            input_fingerprint: "same-input",
            title: "Writing alpha",
            raw_text: "alpha made the sentence clear.",
            tiptap_json: "{\"type\":\"doc\",\"content\":[]}",
            target_word_id: alpha,
            word_ids: &[alpha],
            usage_word_ids: &[alpha],
            total_tokens: 5,
            unique_tokens: 5,
        };
        let started = start_writing_submission_on_conn(&conn, &start_input)
            .await
            .unwrap();
        let payload = serde_json::json!({
            "status": "assessed",
            "original_text": "alpha made the sentence clear.",
            "corrected_text": "Alpha made the sentence clear.",
            "usage_verdict": "correct",
        });
        let feedback = WritingFeedback {
            material_id: started.material_id,
            corrected_text: "Alpha made the sentence clear.".to_string(),
            diff_spans: Vec::new(),
            usage_verdict: "correct".to_string(),
            usage_explanation: "The usage is clear.".to_string(),
            synonym_spans: Vec::new(),
            new_usage_count: started.new_usage_count,
            operation_id: started.operation_id.clone(),
            attempt_id: started.attempt_id.clone(),
            status: "completed".to_string(),
        };

        let completed = complete_writing_feedback_on_conn(
            &conn,
            &started.operation_id,
            "same-input",
            started.material_id,
            &started.attempt_id,
            &feedback,
            &payload,
        )
        .await
        .unwrap();
        let replay = start_writing_submission_on_conn(&conn, &start_input)
            .await
            .unwrap()
            .completed_feedback
            .expect("completed operation should replay feedback");

        assert_eq!(completed.material_id, replay.material_id);
        assert_eq!(completed.attempt_id, replay.attempt_id);
        assert_eq!(completed.new_usage_count, 1);
        assert_eq!(replay.new_usage_count, 1);
        assert_eq!(replay.usage_verdict, "correct");

        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM materials WHERE source_kind = ?1",
                turso::params![SOURCE_KIND_WRITING_SUBMISSION],
            )
            .await
            .unwrap();
        let materials: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(materials, 1);

        let mut rows = conn
            .query(
                "SELECT usage_count FROM words WHERE id = ?1",
                turso::params![alpha],
            )
            .await
            .unwrap();
        let usage_count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(usage_count, 1);
    }

    #[tokio::test]
    async fn complete_writing_feedback_uses_durable_usage_count_and_rejects_wrong_identity() {
        let conn = setup_db().await;
        let alpha = seed_word(&conn, "alpha", "learning", Some(100)).await;
        let start_input = WritingSubmissionStartInput {
            operation_id: "writing-op-durable-count",
            attempt_id: "writing-attempt-durable-count",
            input_fingerprint: "same-input",
            title: "Writing alpha",
            raw_text: "alpha made the sentence clear.",
            tiptap_json: "{\"type\":\"doc\",\"content\":[]}",
            target_word_id: alpha,
            word_ids: &[alpha],
            usage_word_ids: &[alpha],
            total_tokens: 5,
            unique_tokens: 5,
        };
        let started = start_writing_submission_on_conn(&conn, &start_input)
            .await
            .unwrap();
        let payload = serde_json::json!({
            "status": "assessed",
            "original_text": "alpha made the sentence clear.",
            "corrected_text": "Alpha made the sentence clear.",
            "usage_verdict": "correct",
        });
        let feedback_with_stale_count = WritingFeedback {
            material_id: started.material_id,
            corrected_text: "Alpha made the sentence clear.".to_string(),
            diff_spans: Vec::new(),
            usage_verdict: "correct".to_string(),
            usage_explanation: "The usage is clear.".to_string(),
            synonym_spans: Vec::new(),
            new_usage_count: 0,
            operation_id: started.operation_id.clone(),
            attempt_id: started.attempt_id.clone(),
            status: "completed".to_string(),
        };

        let wrong_identity = complete_writing_feedback_on_conn(
            &conn,
            &started.operation_id,
            "same-input",
            started.material_id + 999,
            &started.attempt_id,
            &feedback_with_stale_count,
            &payload,
        )
        .await
        .expect_err("wrong original material should be rejected");
        assert!(wrong_identity
            .to_string()
            .contains("original writing attempt"));

        let completed = complete_writing_feedback_on_conn(
            &conn,
            &started.operation_id,
            "same-input",
            started.material_id,
            &started.attempt_id,
            &feedback_with_stale_count,
            &payload,
        )
        .await
        .unwrap();
        assert_eq!(completed.new_usage_count, 1);

        let replay = start_writing_submission_on_conn(&conn, &start_input)
            .await
            .unwrap()
            .completed_feedback
            .expect("completed operation should replay feedback");
        assert_eq!(replay.new_usage_count, 1);
    }

    #[tokio::test]
    async fn late_writing_feedback_replays_original_and_cannot_overwrite() {
        let conn = setup_db().await;
        let alpha = seed_word(&conn, "alpha", "learning", Some(100)).await;
        let start_input = WritingSubmissionStartInput {
            operation_id: "writing-op-late-overwrite",
            attempt_id: "writing-attempt-late-overwrite",
            input_fingerprint: "same-input",
            title: "Writing alpha",
            raw_text: "alpha made the sentence clear.",
            tiptap_json: "{\"type\":\"doc\",\"content\":[]}",
            target_word_id: alpha,
            word_ids: &[alpha],
            usage_word_ids: &[alpha],
            total_tokens: 5,
            unique_tokens: 5,
        };
        let started = start_writing_submission_on_conn(&conn, &start_input)
            .await
            .unwrap();
        let first_payload = serde_json::json!({
            "status": "assessed",
            "corrected_text": "Alpha made the sentence clear.",
            "usage_verdict": "correct",
        });
        let first_feedback = WritingFeedback {
            material_id: started.material_id,
            corrected_text: "Alpha made the sentence clear.".to_string(),
            diff_spans: Vec::new(),
            usage_verdict: "correct".to_string(),
            usage_explanation: "The usage is clear.".to_string(),
            synonym_spans: Vec::new(),
            new_usage_count: started.new_usage_count,
            operation_id: started.operation_id.clone(),
            attempt_id: started.attempt_id.clone(),
            status: "completed".to_string(),
        };
        complete_writing_feedback_on_conn(
            &conn,
            &started.operation_id,
            "same-input",
            started.material_id,
            &started.attempt_id,
            &first_feedback,
            &first_payload,
        )
        .await
        .unwrap();

        let late_payload = serde_json::json!({
            "status": "assessed",
            "corrected_text": "Late replacement.",
            "usage_verdict": "incorrect",
        });
        let late_feedback = WritingFeedback {
            usage_verdict: "incorrect".to_string(),
            corrected_text: "Late replacement.".to_string(),
            usage_explanation: "Late feedback should not overwrite.".to_string(),
            ..first_feedback.clone()
        };
        let late = complete_writing_feedback_on_conn(
            &conn,
            &started.operation_id,
            "same-input",
            started.material_id,
            &started.attempt_id,
            &late_feedback,
            &late_payload,
        )
        .await
        .unwrap();

        assert_eq!(late.usage_verdict, "correct");
        assert_eq!(late.corrected_text, "Alpha made the sentence clear.");
        let mut rows = conn
            .query(
                "SELECT outcome, feedback_json FROM practice_attempts WHERE operation_id = ?1",
                turso::params![started.operation_id],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        let outcome: String = row.get(0).unwrap();
        let feedback_json: String = row.get(1).unwrap();
        assert_eq!(outcome, "correct");
        assert!(feedback_json.contains("Alpha made the sentence clear."));
        assert!(!feedback_json.contains("Late replacement"));
    }

    #[tokio::test]
    async fn start_writing_submission_rejects_same_operation_with_different_input() {
        let conn = setup_db().await;
        let alpha = seed_word(&conn, "alpha", "learning", Some(100)).await;
        let first = WritingSubmissionStartInput {
            operation_id: "writing-op-conflict",
            attempt_id: "writing-attempt-conflict",
            input_fingerprint: "same-input",
            title: "Writing alpha",
            raw_text: "alpha made the sentence clear.",
            tiptap_json: "{\"type\":\"doc\",\"content\":[]}",
            target_word_id: alpha,
            word_ids: &[alpha],
            usage_word_ids: &[alpha],
            total_tokens: 5,
            unique_tokens: 5,
        };
        start_writing_submission_on_conn(&conn, &first)
            .await
            .unwrap();
        let changed = WritingSubmissionStartInput {
            input_fingerprint: "changed-input",
            ..first
        };

        let err = start_writing_submission_on_conn(&conn, &changed)
            .await
            .expect_err("changed operation fingerprint should be rejected");

        assert!(err.to_string().contains("different input"));
    }
}
