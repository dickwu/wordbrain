//! Durable learning-session and operation helpers for the memory redesign.
//!
//! Lane A owns installing this schema in the migration. This file keeps the
//! exact SQL contract close to the helpers so the UI and activity lanes can
//! implement against one set of names before root wires the commands.

use serde::{Deserialize, Serialize};
use turso::Connection;

use super::{get_connection, learning_policy, learning_selector, DbResult};

pub const POLICY_VERSION: &str = "wordbrain-memory-v1";

pub const LEARNING_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS learning_sessions (
  session_id     TEXT PRIMARY KEY,
  policy_version TEXT NOT NULL,
  timezone       TEXT NOT NULL,
  learning_day   TEXT NOT NULL,
  plan_json      TEXT NOT NULL,
  status         TEXT NOT NULL CHECK(status IN ('active','paused','completed','failed')),
  created_at     INTEGER NOT NULL,
  updated_at     INTEGER NOT NULL,
  due_total      INTEGER NOT NULL DEFAULT 0,
  due_remaining  INTEGER NOT NULL DEFAULT 0,
  budget_task_count INTEGER NOT NULL DEFAULT 0,
  completed_budget_count INTEGER NOT NULL DEFAULT 0,
  session_minutes INTEGER NOT NULL DEFAULT 10,
  daily_new_limit INTEGER NOT NULL DEFAULT 5
);
CREATE INDEX IF NOT EXISTS idx_learning_sessions_status_day
  ON learning_sessions(status, learning_day, updated_at);

CREATE TABLE IF NOT EXISTS known_names (
  name       TEXT PRIMARY KEY,
  source     TEXT NOT NULL DEFAULT 'builtin',
  created_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0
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
CREATE INDEX IF NOT EXISTS idx_learning_operations_status
  ON learning_operations(status, updated_at);

CREATE TABLE IF NOT EXISTS practice_attempts (
  attempt_id             TEXT PRIMARY KEY,
  operation_id           TEXT NOT NULL REFERENCES learning_operations(operation_id),
  session_id             TEXT REFERENCES learning_sessions(session_id),
  item_id                TEXT,
  word_id                INTEGER NOT NULL REFERENCES words(id),
  card_kind              TEXT CHECK(card_kind IS NULL OR card_kind IN ('meaning_recall','form_recall')),
  activity               TEXT NOT NULL CHECK(activity IN ('meaning_recall','form_recall','context_cloze','story_mcq','writing')),
  outcome                TEXT NOT NULL,
  assisted               INTEGER NOT NULL CHECK(assisted IN (0,1)),
  revealed_before_answer INTEGER NOT NULL CHECK(revealed_before_answer IN (0,1)),
  answer_json            TEXT NOT NULL DEFAULT '{}',
  feedback_json          TEXT,
  occurred_at            INTEGER NOT NULL,
  duration_ms            INTEGER,
  material_id            INTEGER REFERENCES materials(id) ON DELETE SET NULL,
  UNIQUE(operation_id, word_id, activity)
);
CREATE INDEX IF NOT EXISTS idx_practice_attempts_word_time
  ON practice_attempts(word_id, occurred_at DESC);
"#;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct LearningSessionPlan {
    pub session_id: String,
    pub policy_version: String,
    pub timezone: String,
    pub learning_day: String,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub items: serde_json::Value,
    pub due_total: i64,
    pub due_remaining: i64,
    pub budget_task_count: i64,
    pub completed_budget_count: i64,
    pub session_minutes: i64,
    pub daily_new_limit: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct StartLearningSessionInput {
    pub operation_id: String,
    pub timezone: String,
    pub now_ms: i64,
    pub session_minutes: Option<i64>,
    pub daily_new_limit: Option<i64>,
    pub learning_day: Option<String>,
    pub form_recall_enabled: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct RecordPracticeAttemptInput {
    pub operation_id: String,
    pub input_fingerprint: String,
    pub session_id: Option<String>,
    pub item_id: Option<String>,
    pub attempt_id: String,
    pub word_id: i64,
    pub card_kind: Option<String>,
    pub activity: String,
    pub outcome: String,
    pub assisted: bool,
    pub revealed_before_answer: bool,
    pub answer: Option<String>,
    pub feedback_source: Option<String>,
    pub feedback_json: Option<String>,
    pub occurred_at: i64,
    pub duration_ms: Option<i64>,
    pub material_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct RecordPracticeAttemptOutcome {
    pub status: String,
    pub attempt_id: String,
    pub operation_status: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct AddLearningCardInput {
    // Preserve old operation fingerprints when replaying an unversioned capture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduler_version: Option<String>,
    pub operation_id: String,
    pub input_fingerprint: String,
    pub lemma: String,
    pub card_kind: Option<String>,
    pub prompt: serde_json::Value,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct AddLearningCardOutcome {
    pub word_id: i64,
    pub card_kind: String,
    pub revision: i64,
    pub schedule_epoch: i64,
    pub already_scheduled: bool,
    pub word_state: Option<String>,
    pub operation_status: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SessionItemEventInput {
    pub operation_id: String,
    pub input_fingerprint: String,
    pub session_id: String,
    pub item_id: String,
    pub event: String,
    pub occurred_at: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SessionItemEventOutcome {
    pub status: String,
    pub session: Option<LearningSessionPlan>,
    pub operation_status: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SubmitReviewInput {
    pub operation_id: String,
    pub input_fingerprint: String,
    pub session_id: String,
    pub item_id: String,
    pub attempt_id: String,
    pub word_id: i64,
    pub card_kind: String,
    pub activity: String,
    pub rating: String,
    pub expected_revision: i64,
    pub update: FullCardUpdate,
    pub reviewed_at: i64,
    pub scheduler_version: String,
    pub params_json: String,
    pub timezone: Option<String>,
    pub learning_day: Option<String>,
    pub duration_ms: Option<i64>,
    pub answer: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct FullCardUpdate {
    pub state: i64,
    pub stability: f64,
    pub difficulty: f64,
    pub elapsed_days: i64,
    pub scheduled_days: i64,
    pub learning_steps: i64,
    pub reps: i64,
    pub lapses: i64,
    pub last_review: Option<i64>,
    pub due: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SubmitReviewOutcome {
    pub status: String,
    pub new_revision: Option<i64>,
    pub operation_status: String,
}

pub async fn ensure_learning_schema_on_conn(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(LEARNING_SCHEMA_SQL).await?;
    for sql in [
        "ALTER TABLE learning_sessions ADD COLUMN due_total INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE learning_sessions ADD COLUMN due_remaining INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE learning_sessions ADD COLUMN budget_task_count INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE learning_sessions ADD COLUMN completed_budget_count INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE learning_sessions ADD COLUMN session_minutes INTEGER NOT NULL DEFAULT 10",
        "ALTER TABLE learning_sessions ADD COLUMN daily_new_limit INTEGER NOT NULL DEFAULT 5",
    ] {
        let _ = conn.execute(sql, ()).await;
    }
    Ok(())
}

pub async fn start_session_on_conn(
    conn: &Connection,
    session: &LearningSessionPlan,
) -> DbResult<LearningSessionPlan> {
    conn.execute(
        "INSERT INTO learning_sessions \
           (session_id, policy_version, timezone, learning_day, plan_json, status, created_at, updated_at, \
            due_total, due_remaining, budget_task_count, completed_budget_count, session_minutes, daily_new_limit) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
         ON CONFLICT(session_id) DO UPDATE SET \
           plan_json = excluded.plan_json, status = excluded.status, updated_at = excluded.updated_at, \
           due_total = excluded.due_total, due_remaining = excluded.due_remaining, \
           budget_task_count = excluded.budget_task_count, completed_budget_count = excluded.completed_budget_count, \
           session_minutes = excluded.session_minutes, daily_new_limit = excluded.daily_new_limit",
        turso::params![
            session.session_id.clone(),
            session.policy_version.clone(),
            session.timezone.clone(),
            session.learning_day.clone(),
            serde_json::to_string(&session.items)?,
            session.status.clone(),
            session.created_at,
            session.updated_at,
            session.due_total,
            session.due_remaining,
            session.budget_task_count,
            session.completed_budget_count,
            session.session_minutes,
            session.daily_new_limit,
        ],
    )
    .await?;
    Ok(session.clone())
}

pub async fn start_learning_session(
    input: &StartLearningSessionInput,
) -> DbResult<LearningSessionPlan> {
    let conn = get_connection()?.lock().await;
    start_learning_session_on_conn(&conn, input).await
}

pub async fn start_learning_session_on_conn(
    conn: &Connection,
    input: &StartLearningSessionInput,
) -> DbResult<LearningSessionPlan> {
    validate_start_session(input)?;
    ensure_learning_schema_on_conn(conn).await?;
    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx = async {
        let operation_fingerprint = operation_fingerprint("start_session", input)?;
        if let Some(response) =
            completed_operation_response_on_conn(conn, &input.operation_id, &operation_fingerprint)
                .await?
        {
            return Ok(serde_json::from_value(response)?);
        }
        begin_operation_on_conn(
            conn,
            &input.operation_id,
            "create_session",
            &operation_fingerprint,
            input.now_ms,
        )
        .await?;

        let session_id = input.operation_id.clone();
        let session_minutes = input.session_minutes.unwrap_or(10);
        let daily_new_limit = input.daily_new_limit.unwrap_or(5);
        let form_recall_enabled = input.form_recall_enabled.unwrap_or(false);
        let learning_day = input
            .learning_day
            .clone()
            .unwrap_or_else(|| utc_learning_day(input.now_ms));
        let items = build_due_plan_items_on_conn(
            conn,
            input.now_ms,
            session_minutes,
            daily_new_limit,
            form_recall_enabled,
            &session_id,
            &input.timezone,
            &learning_day,
        )
        .await?;
        let (due_total, due_remaining, budget_task_count, completed_budget_count) =
            session_counters(&items);
        let session = LearningSessionPlan {
            session_id,
            policy_version: POLICY_VERSION.into(),
            timezone: input.timezone.clone(),
            learning_day,
            status: if has_unfinished_items(&items) {
                "active"
            } else {
                "completed"
            }
            .into(),
            created_at: input.now_ms,
            updated_at: input.now_ms,
            items,
            due_total,
            due_remaining,
            budget_task_count,
            completed_budget_count,
            session_minutes,
            daily_new_limit,
        };
        let session = start_session_on_conn(conn, &session).await?;
        let response = serde_json::to_value(&session)?;
        complete_operation_on_conn(conn, &input.operation_id, &response, input.now_ms).await?;
        Ok(session)
    }
    .await;
    finish_tx(conn, tx).await
}

fn has_unfinished_items(items: &serde_json::Value) -> bool {
    items.as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| matches!(item["status"].as_str(), Some("pending" | "buried")))
    })
}

pub async fn resume_active_session_on_conn(
    conn: &Connection,
    session_id: Option<&str>,
    learning_day: &str,
    now_ms: i64,
) -> DbResult<Option<LearningSessionPlan>> {
    ensure_learning_schema_on_conn(conn).await?;
    let mut rows = conn.query(
        "SELECT session_id, policy_version, timezone, learning_day, plan_json, status, created_at, updated_at, due_total, due_remaining, budget_task_count, completed_budget_count, session_minutes, daily_new_limit
           FROM learning_sessions WHERE learning_day = ?1
            AND ((?2 IS NULL AND status IN ('active', 'paused'))
              OR (session_id = ?2 AND status IN ('active', 'paused', 'completed')))
           ORDER BY CASE status WHEN 'active' THEN 0 ELSE 1 END, updated_at DESC",
        turso::params![learning_day, session_id],
    ).await?;
    let mut candidates = Vec::new();
    while let Some(row) = rows.next().await? {
        candidates.push(row_to_session(&row)?);
    }
    drop(rows);
    for mut session in candidates {
        refresh_session(conn, &mut session, now_ms).await?;
        if session_id.is_none() && session.status == "completed" {
            continue;
        }
        return Ok(Some(session));
    }
    Ok(None)
}

async fn refresh_session(
    conn: &Connection,
    session: &mut LearningSessionPlan,
    now_ms: i64,
) -> DbResult<()> {
    let changed = release_expired_items(conn, &mut session.items, now_ms).await?;
    // Older clients left empty and exhausted sessions active.
    let finished = !has_unfinished_items(&session.items);
    if changed || (finished && session.status != "completed") {
        persist_session_items(conn, &session.session_id, &session.items, now_ms).await?;
        session.updated_at = now_ms;
        (
            session.due_total,
            session.due_remaining,
            session.budget_task_count,
            session.completed_budget_count,
        ) = session_counters(&session.items);
        if finished {
            session.status = "completed".into();
        }
    }
    Ok(())
}

async fn release_expired_items(
    conn: &Connection,
    items: &mut serde_json::Value,
    now_ms: i64,
) -> DbResult<bool> {
    let mut changed = false;
    let array = items.as_array_mut().ok_or("invalid learning plan")?;
    for item in array {
        if item["status"] != "buried"
            || item["buried_until"]
                .as_i64()
                .is_none_or(|until| until > now_ms)
        {
            continue;
        }
        let available = match (
            item["word_id"].as_i64(),
            item["card_kind"].as_str(),
            item["expected_revision"].as_i64(),
        ) {
            (Some(word_id), Some(kind), Some(revision)) => {
                let mut rows = conn
                    .query(
                        "SELECT 1 FROM srs_schedule s JOIN words w ON w.id = s.word_id
                     WHERE s.word_id = ?1 AND s.card_kind = ?2 AND s.revision = ?3 AND s.enabled = 1
                       AND NOT EXISTS (SELECT 1 FROM known_names kn WHERE kn.name = w.lemma)",
                        turso::params![word_id, kind, revision],
                    )
                    .await?;
                rows.next().await?.is_some()
            }
            _ => item["activity"] == "context_cloze",
        };
        item["status"] = if available {
            "pending"
        } else {
            "stale_revision"
        }
        .into();
        if let Some(object) = item.as_object_mut() {
            object.remove("buried_until");
            object.remove("buried_reason");
        }
        changed = true;
    }
    Ok(changed)
}

async fn build_due_plan_items_on_conn(
    conn: &Connection,
    now_ms: i64,
    session_minutes: i64,
    daily_new_limit: i64,
    form_recall_enabled: bool,
    _session_id: &str,
    timezone: &str,
    learning_day: &str,
) -> DbResult<serde_json::Value> {
    let meaning_estimated_ms =
        median_activity_duration_ms_on_conn(conn, "meaning_recall", 30_000).await?;
    let form_estimated_ms =
        median_activity_duration_ms_on_conn(conn, "form_recall", 45_000).await?;
    let context_estimated_ms =
        median_activity_duration_ms_on_conn(conn, "context_cloze", 60_000).await?;
    let budget_ms = session_minutes.max(1) * 60_000;
    let reserved_context_cloze_slots =
        (budget_ms / (5 * meaning_estimated_ms + context_estimated_ms)).clamp(0, 2);
    let srs_budget_ms = (budget_ms - reserved_context_cloze_slots * context_estimated_ms)
        .max(meaning_estimated_ms.min(form_estimated_ms));
    let min_recall_estimated_ms = meaning_estimated_ms.min(form_estimated_ms).max(1);
    let query_limit =
        (budget_ms / min_recall_estimated_ms).clamp(1, 100) + daily_new_limit.max(0) + 8;
    learning_policy::load_or_initialize_policy_on_conn(conn, timezone, learning_day, now_ms)
        .await?;
    let first_review_quota =
        learning_policy::read_first_review_quota_on_conn(conn, learning_day).await?;
    let pending_reserved =
        count_pending_new_targets_on_conn(conn, learning_day, _session_id).await?;
    let daily_new_remaining = daily_new_limit
        .min(first_review_quota.remaining - pending_reserved)
        .max(0);
    let mut new_used = 0_i64;
    let mut rows = conn
        .query(
            "SELECT s.word_id, w.lemma, s.card_kind, s.state, s.learning_steps, s.stability, \
                    s.difficulty, s.elapsed_days, s.scheduled_days, s.reps, s.lapses, \
                    s.last_review, s.due, s.revision, s.schedule_epoch, s.scheduler_version, \
                    s.params_json, s.prompt_json, s.enabled, s.legacy_status \
               FROM srs_schedule s \
               JOIN words w ON w.id = s.word_id \
              WHERE s.enabled = 1 AND (s.due <= ?1 OR s.state IN (1,3)) \
                AND NOT EXISTS (SELECT 1 FROM known_names kn WHERE kn.name = w.lemma) \
                AND (?3 OR s.card_kind <> 'form_recall') \
              ORDER BY CASE WHEN s.state IN (1,3) THEN 0 WHEN s.state != 0 AND s.due <= ?1 THEN 1 WHEN s.state = 0 OR s.legacy_status = 'needs_rebaseline' THEN 2 ELSE 3 END, \
                       s.due ASC, s.word_id ASC, s.card_kind ASC \
              LIMIT ?2",
            turso::params![now_ms, query_limit + daily_new_remaining, form_recall_enabled],
        )
        .await?;
    let mut items = Vec::new();
    let mut estimated_total_ms = 0_i64;
    while let Some(row) = rows.next().await? {
        let word_id: i64 = row.get(0)?;
        let lemma: String = row.get(1)?;
        let card_kind: String = row.get(2)?;
        let due: i64 = row.get(12)?;
        let revision: i64 = row.get(13)?;
        let state: i64 = row.get(3)?;
        let legacy_status = nullable_string(&row, 19)?;
        let is_new_target = state == 0 || legacy_status.as_deref() == Some("needs_rebaseline");
        if is_new_target {
            if new_used >= daily_new_remaining {
                continue;
            }
            new_used += 1;
        }
        let reason = if is_new_target {
            "new_target"
        } else if state == 1 || state == 3 {
            "due_learning"
        } else if due < now_ms {
            "overdue_review"
        } else {
            "due_review"
        };
        let item_estimated_ms =
            recall_estimated_ms(&card_kind, meaning_estimated_ms, form_estimated_ms);
        if estimated_total_ms + item_estimated_ms > srs_budget_ms {
            if is_new_target {
                new_used -= 1;
            }
            continue;
        }
        let prompt_raw = nullable_string(&row, 17)?.unwrap_or_else(|| "{}".into());
        let prompt = prompt_from_json(&prompt_raw, &lemma, revision)?;
        let card = serde_json::json!({
            "word_id": word_id,
            "lemma": lemma,
            "card_kind": card_kind,
            "state": state,
            "learning_steps": row.get::<i64>(4)?,
            "stability": row.get::<f64>(5)?,
            "difficulty": row.get::<f64>(6)?,
            "elapsed_days": row.get::<i64>(7)?,
            "scheduled_days": row.get::<i64>(8)?,
            "reps": row.get::<i64>(9)?,
            "lapses": row.get::<i64>(10)?,
            "last_review": nullable_i64(&row, 11)?,
            "due": due,
            "revision": revision,
            "schedule_epoch": row.get::<i64>(14)?,
            "scheduler_version": row.get::<String>(15)?,
            "params_json": row.get::<String>(16)?,
            "prompt_json": prompt.to_string(),
            "enabled": row.get::<i64>(18)? != 0,
            "legacy_status": legacy_status,
        });
        items.push(serde_json::json!({
            "item_id": format!("{word_id}:{card_kind}:{revision}:{due}"),
            "attempt_id": format!("attempt:{word_id}:{card_kind}:{revision}:{due}"),
            "word_id": word_id,
            "lemma": lemma,
            "card_kind": card_kind,
            "activity": if card_kind == "form_recall" { "form_recall" } else { "meaning_recall" },
            "reason": reason,
            "expected_revision": revision,
            "due": due,
            "estimated_ms": item_estimated_ms,
            "prompt": prompt,
            "status": "pending",
            "card_snapshot": card,
        }));
        estimated_total_ms += item_estimated_ms;
    }
    let selected_words = items
        .iter()
        .filter_map(|item| item.get("word_id").and_then(|value| value.as_i64()))
        .collect();
    let selected_cards = items
        .iter()
        .filter_map(|item| {
            Some(learning_selector::SelectedCardRef {
                word_id: item.get("word_id")?.as_i64()?,
                card_kind: item
                    .get("card_kind")
                    .and_then(|value| value.as_str())
                    .map(str::to_string),
            })
        })
        .collect();
    let old_weak_candidates = learning_selector::select_old_weak_context_cloze_candidates_on_conn(
        conn,
        &learning_selector::OldWeakCandidateInput {
            now_ms,
            max_candidates: 16,
            low_stability_threshold: 2.0,
            long_gap_ms: 30 * 86_400_000,
            selected_words,
            selected_cards,
        },
    )
    .await?;
    let merged = learning_selector::merge_old_weak_context_cloze_items(
        items,
        old_weak_candidates,
        &learning_selector::OldWeakMergeOptions {
            session_minutes,
            max_old_weak_per_session: 2,
            cadence_non_new: 5,
            old_weak_estimated_ms: context_estimated_ms,
        },
    )?;
    let mut items = merged.items;
    scope_session_attempt_ids(&mut items, _session_id);
    Ok(items)
}

fn recall_estimated_ms(card_kind: &str, meaning_estimated_ms: i64, form_estimated_ms: i64) -> i64 {
    match card_kind {
        "form_recall" => form_estimated_ms,
        _ => meaning_estimated_ms,
    }
}

async fn median_activity_duration_ms_on_conn(
    conn: &Connection,
    activity: &str,
    default_ms: i64,
) -> DbResult<i64> {
    let mut rows = conn
        .query(
            "SELECT duration_ms FROM practice_attempts \
              WHERE activity = ?1 AND duration_ms IS NOT NULL AND duration_ms > 0 \
              ORDER BY occurred_at DESC LIMIT 21",
            turso::params![activity],
        )
        .await?;
    let mut durations = Vec::new();
    while let Some(row) = rows.next().await? {
        durations.push(row.get::<i64>(0)?);
    }
    if durations.is_empty() {
        return Ok(default_ms);
    }
    durations.sort_unstable();
    Ok(durations[durations.len() / 2].clamp(1_000, 10 * 60_000))
}

fn scope_session_attempt_ids(items: &mut serde_json::Value, session_id: &str) {
    let Some(array) = items.as_array_mut() else {
        return;
    };
    for item in array {
        if let Some(item_id) = item.get("item_id").and_then(|value| value.as_str()) {
            item["attempt_id"] =
                serde_json::Value::String(format!("attempt:{session_id}:{item_id}"));
        }
    }
}

async fn count_pending_new_targets_on_conn(
    conn: &Connection,
    learning_day: &str,
    session_id: &str,
) -> DbResult<i64> {
    if learning_day.is_empty() {
        return Ok(0);
    }
    let mut rows = conn
        .query(
            "SELECT plan_json FROM learning_sessions WHERE learning_day = ?1 AND session_id != ?2 AND status != 'failed'",
            turso::params![learning_day, session_id],
        )
        .await?;
    let mut count = 0_i64;
    while let Some(row) = rows.next().await? {
        let raw: String = row.get(0)?;
        let Ok(items) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if let Some(items) = items.as_array() {
            count += items
                .iter()
                .filter(|item| {
                    item.get("reason").and_then(|v| v.as_str()) == Some("new_target")
                        && matches!(item["status"].as_str(), Some("pending" | "buried"))
                })
                .count() as i64;
        }
    }
    Ok(count)
}

pub async fn record_practice_attempt(
    input: &RecordPracticeAttemptInput,
) -> DbResult<RecordPracticeAttemptOutcome> {
    let conn = get_connection()?.lock().await;
    record_practice_attempt_on_conn(&conn, input).await
}

pub async fn add_learning_card(input: &AddLearningCardInput) -> DbResult<AddLearningCardOutcome> {
    let conn = get_connection()?.lock().await;
    add_learning_card_on_conn(&conn, input).await
}

pub async fn record_session_item_event(
    input: &SessionItemEventInput,
) -> DbResult<SessionItemEventOutcome> {
    let conn = get_connection()?.lock().await;
    record_session_item_event_on_conn(&conn, input).await
}

pub async fn record_practice_attempt_on_conn(
    conn: &Connection,
    input: &RecordPracticeAttemptInput,
) -> DbResult<RecordPracticeAttemptOutcome> {
    validate_attempt(input)?;
    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx = async {
        let operation_fingerprint = operation_fingerprint(&input.input_fingerprint, input)?;
        if let Some(response) =
            completed_operation_response_on_conn(conn, &input.operation_id, &operation_fingerprint)
                .await?
        {
            return Ok(serde_json::from_value(response)?);
        }
        begin_operation_on_conn(
            conn,
            &input.operation_id,
            "record_attempt",
            &operation_fingerprint,
            input.occurred_at,
        )
        .await?;

        let advances_learning_session = attempt_advances_learning_session(input);
        if advances_learning_session {
            validate_attempt_session_item_on_conn(conn, input).await?;
        }
        insert_attempt_only_on_conn(conn, input).await?;
        if advances_learning_session {
            let session_id = input.session_id.as_deref().expect("validated session id");
            let item_id = input.item_id.as_deref().expect("validated item id");
            mark_session_item(
                conn,
                session_id,
                item_id,
                attempt_completion_status(&input.outcome),
                input.occurred_at,
                None,
            )
            .await?;
        }
        if is_successful_practice_outcome(&input.outcome) {
            bury_pending_sibling_items_on_conn(
                conn,
                input.word_id,
                input.session_id.as_deref(),
                input.item_id.as_deref(),
                input.card_kind.as_deref(),
                input.occurred_at + 30 * 60 * 1000,
                input.occurred_at,
            )
            .await?;
        }

        let response = serde_json::json!({
            "status": "recorded",
            "attempt_id": input.attempt_id,
            "operation_status": "completed"
        });
        complete_operation_on_conn(conn, &input.operation_id, &response, input.occurred_at).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(RecordPracticeAttemptOutcome {
            status: "recorded".into(),
            attempt_id: input.attempt_id.clone(),
            operation_status: "completed".into(),
        })
    }
    .await;
    finish_tx(conn, tx).await
}

pub async fn add_learning_card_on_conn(
    conn: &Connection,
    input: &AddLearningCardInput,
) -> DbResult<AddLearningCardOutcome> {
    validate_add_learning_card(input)?;
    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx = async {
        let operation_fingerprint = operation_fingerprint(&input.input_fingerprint, input)?;
        if let Some(response) =
            completed_operation_response_on_conn(conn, &input.operation_id, &operation_fingerprint)
                .await?
        {
            return Ok(serde_json::from_value(response)?);
        }
        begin_operation_on_conn(
            conn,
            &input.operation_id,
            "add_learning_card",
            &operation_fingerprint,
            input.now_ms,
        )
        .await?;
        conn.execute(
            "INSERT OR IGNORE INTO words \
               (lemma, state, state_source, created_at, updated_at, first_seen_at) \
             VALUES (?1, 'learning', 'manual', ?2, ?2, ?2)",
            turso::params![input.lemma.trim(), input.now_ms],
        )
        .await?;
        let word_id = lookup_word_id(conn, input.lemma.trim()).await?;
        conn.execute(
            "UPDATE words SET state = 'learning', state_source = 'manual', updated_at = ?1 \
              WHERE id = ?2 AND state = 'unknown'",
            turso::params![input.now_ms, word_id],
        )
        .await?;

        let mut words = conn.query("SELECT state FROM words WHERE id = ?1", turso::params![word_id]).await?;
        let word_state: String = words.next().await?.ok_or("captured word not found")?.get(0)?;
        drop(words);
        let card_kind = input.card_kind.as_deref().unwrap_or("meaning_recall");
        let mut rows = conn
            .query(
                "SELECT revision, schedule_epoch FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
                turso::params![word_id, card_kind],
            )
            .await?;
        let existing = rows.next().await?;
        drop(rows);
        let (revision, schedule_epoch, already_scheduled) = if let Some(row) = existing {
            (row.get::<i64>(0)?, row.get::<i64>(1)?, true)
        } else {
            conn.execute(
                "INSERT INTO srs_schedule \
                   (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, \
                    scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, \
                    scheduler_version, params_json, prompt_json, enabled, legacy_status) \
                 VALUES (?1, ?2, 0, 0, 0.0, 5.0, 0, 0, 0, 0, NULL, ?3, 0, 0, \
                    ?5, '{}', ?4, 1, NULL)",
                turso::params![
                    word_id,
                    card_kind,
                    input.now_ms,
                    serde_json::to_string(&input.prompt)?,
                    input.scheduler_version.as_deref().unwrap_or("ts-fsrs"),
                ],
            )
            .await?;
            (0, 0, false)
        };

        let response = serde_json::json!({
            "word_id": word_id,
            "card_kind": card_kind,
            "revision": revision,
            "schedule_epoch": schedule_epoch,
            "already_scheduled": already_scheduled,
            "word_state": word_state,
            "operation_status": "completed"
        });
        complete_operation_on_conn(conn, &input.operation_id, &response, input.now_ms).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(serde_json::from_value(response)?)
    }
    .await;
    finish_tx(conn, tx).await
}

pub async fn record_session_item_event_on_conn(
    conn: &Connection,
    input: &SessionItemEventInput,
) -> DbResult<SessionItemEventOutcome> {
    validate_session_item_event(input)?;
    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx = async {
        let operation_fingerprint = operation_fingerprint(&input.input_fingerprint, input)?;
        if let Some(response) =
            completed_operation_response_on_conn(conn, &input.operation_id, &operation_fingerprint)
                .await?
        {
            return Ok(serde_json::from_value(response)?);
        }
        begin_operation_on_conn(
            conn,
            &input.operation_id,
            "session_event",
            &operation_fingerprint,
            input.occurred_at,
        )
        .await?;
        match input.event.as_str() {
            "skip" => {
                mark_session_item(conn, &input.session_id, &input.item_id, "skipped", input.occurred_at, None)
                    .await?;
            }
            "pause" | "resume" => {
                let (from, to) = if input.event == "pause" { ("active", "paused") } else { ("paused", "active") };
                let changed = conn.execute(
                    "UPDATE learning_sessions SET status = ?1, updated_at = ?2 WHERE session_id = ?3 AND status = ?4",
                    turso::params![to, input.occurred_at, input.session_id.clone(), from],
                ).await?;
                if changed == 0 {
                    return Err(format!("learning session is not {from}").into());
                }
            }
            "reveal" => {
                let mut items = active_session_items(conn, &input.session_id).await?;
                let item = pending_item_mut(&mut items, &input.item_id)?;
                let word_id = item["word_id"].as_i64().ok_or("learning session item is missing word_id")?;
                let card_kind = item["card_kind"].as_str().map(str::to_owned);
                item["revealed_before_answer"] = true.into();
                item["assisted"] = true.into();
                item["revealed_at"] = input.occurred_at.into();
                persist_session_items(conn, &input.session_id, &items, input.occurred_at).await?;
                bury_pending_sibling_items_on_conn(
                    conn,
                    word_id,
                    Some(&input.session_id),
                    Some(&input.item_id),
                    card_kind.as_deref(),
                    input.occurred_at + 30 * 60 * 1000,
                    input.occurred_at,
                )
                .await?;
            }
            _ => return Err("invalid session event".into()),
        }
        let mut session = load_session_on_conn(conn, &input.session_id).await?.ok_or("learning session not found")?;
        if input.event == "resume" {
            refresh_session(conn, &mut session, input.occurred_at).await?;
        }
        let response = serde_json::json!({
            "status": "recorded",
            "session": session,
            "operation_status": "completed"
        });
        complete_operation_on_conn(conn, &input.operation_id, &response, input.occurred_at).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(serde_json::from_value(response)?)
    }
    .await;
    finish_tx(conn, tx).await
}

pub async fn submit_review_on_conn(
    conn: &Connection,
    input: &SubmitReviewInput,
) -> DbResult<SubmitReviewOutcome> {
    validate_review(input)?;
    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx = async {
        let operation_fingerprint = operation_fingerprint(&input.input_fingerprint, input)?;
        if let Some(response) =
            completed_operation_response_on_conn(conn, &input.operation_id, &operation_fingerprint).await?
        {
            return Ok(serde_json::from_value(response)?);
        }
        begin_operation_on_conn(
            conn,
            &input.operation_id,
            "submit_review",
            &operation_fingerprint,
            input.reviewed_at,
        )
        .await?;

        let session_item = read_review_item(conn, input, false).await?;
        let current_revision = read_schedule_revision(conn, input.word_id, &input.card_kind).await?;
        if current_revision != input.expected_revision {
            if session_item.get("status").and_then(|v| v.as_str()) == Some("pending") {
                mark_session_item(
                    conn,
                    &input.session_id,
                    &input.item_id,
                    "stale_revision",
                    input.reviewed_at,
                    None,
                )
                .await?;
            }
            let response = serde_json::json!({
                "status": "stale_revision",
                "new_revision": current_revision,
                "operation_status": "completed"
            });
            complete_operation_on_conn(conn, &input.operation_id, &response, input.reviewed_at).await?;
            return Ok(SubmitReviewOutcome {
                status: "stale_revision".into(),
                new_revision: Some(current_revision),
                operation_status: "completed".into(),
            });
        }

        let session_item = read_review_item(conn, input, true).await?;
        let current_prompt = read_current_prompt(conn, input.word_id, &input.card_kind).await?;
        if session_item.get("prompt") != Some(&current_prompt) {
            return Err("learning session item prompt is stale".into());
        }

        validate_schedule_clock(conn, input).await?;
        reject_recent_independent_success(conn, input).await?;
        let consumes_first_review_quota =
            requires_first_actual_review_quota(conn, input.word_id, &input.card_kind).await?;
        let (review_timezone, review_learning_day) = review_policy_calendar(conn, input).await?;
        if consumes_first_review_quota {
            learning_policy::record_first_actual_review_on_conn(
                conn,
                &review_timezone,
                &review_learning_day,
                input.reviewed_at,
            )
            .await?;
        }

        let next_revision = current_revision + 1;
        let before_json = read_schedule_json(conn, input.word_id, &input.card_kind).await?;
        let after_json = serde_json::to_string(&input.update)?;
        let current_epoch = read_schedule_epoch(conn, input.word_id, &input.card_kind).await?;
        let needs_rebaseline = read_legacy_status(conn, input.word_id, &input.card_kind)
            .await?
            .as_deref()
            == Some("needs_rebaseline");
        let next_epoch = if needs_rebaseline {
            current_epoch + 1
        } else {
            current_epoch
        };
        conn.execute(
            "UPDATE srs_schedule \
                SET state = ?1, stability = ?2, difficulty = ?3, elapsed_days = ?4, scheduled_days = ?5, \
                    learning_steps = ?6, reps = ?7, lapses = ?8, last_review = ?9, due = ?10, \
                    revision = ?11, schedule_epoch = ?12, scheduler_version = ?13, params_json = ?14, \
                    legacy_status = NULL \
              WHERE word_id = ?15 AND card_kind = ?16 AND revision = ?17",
            turso::params![
                input.update.state,
                input.update.stability,
                input.update.difficulty,
                input.update.elapsed_days,
                input.update.scheduled_days,
                input.update.learning_steps,
                input.update.reps,
                input.update.lapses,
                input.update.last_review,
                input.update.due,
                next_revision,
                next_epoch,
                input.scheduler_version.clone(),
                input.params_json.clone(),
                input.word_id,
                input.card_kind.clone(),
                input.expected_revision,
            ],
        )
        .await?;
        conn.execute(
            "INSERT INTO srs_review_log \
               (word_id, card_kind, schedule_epoch, operation_id, rating, reviewed_at, before_json, after_json, params_json, scheduler_version) \
             VALUES (?1, ?2, (SELECT schedule_epoch FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2), ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            turso::params![
                input.word_id,
                input.card_kind.clone(),
                input.operation_id.clone(),
                rating_code(&input.rating)?,
                input.reviewed_at,
                before_json,
                after_json,
                input.params_json.clone(),
                input.scheduler_version.as_str(),
            ],
        )
        .await?;

        let attempt = RecordPracticeAttemptInput {
            operation_id: input.operation_id.clone(),
            input_fingerprint: input.input_fingerprint.clone(),
            session_id: Some(input.session_id.clone()),
            item_id: Some(input.item_id.clone()),
            attempt_id: input.attempt_id.clone(),
            word_id: input.word_id,
            card_kind: Some(input.card_kind.clone()),
            activity: input.activity.clone(),
            outcome: input.rating.clone(),
            assisted: false,
            revealed_before_answer: false,
            answer: input.answer.clone(),
            feedback_source: Some("self".into()),
            feedback_json: None,
            occurred_at: input.reviewed_at,
            duration_ms: input.duration_ms,
            material_id: None,
        };
        insert_attempt_only_on_conn(conn, &attempt).await?;
        let again = if input.rating == "again"
            && input.update.due <= input.reviewed_at + 30 * 60 * 1000
            && session_has_duration_budget_remaining_on_conn(conn, &input.session_id).await?
        {
            Some(again_item(session_item, input, next_revision, next_epoch)?)
        } else {
            None
        };
        mark_session_item(
            conn,
            &input.session_id,
            &input.item_id,
            "completed",
            input.reviewed_at,
            again,
        )
        .await?;
        if is_successful_practice_outcome(&input.rating) {
            bury_pending_sibling_items_on_conn(
                conn,
                input.word_id,
                Some(&input.session_id),
                Some(&input.item_id),
                Some(&input.card_kind),
                input.reviewed_at + 30 * 60 * 1000,
                input.reviewed_at,
            )
            .await?;
        }
        let response = serde_json::json!({
            "status": "applied",
            "new_revision": next_revision,
            "operation_status": "completed"
        });
        complete_operation_on_conn(conn, &input.operation_id, &response, input.reviewed_at).await?;
        Ok(SubmitReviewOutcome {
            status: "applied".into(),
            new_revision: Some(next_revision),
            operation_status: "completed".into(),
        })
    }
    .await;
    finish_tx(conn, tx).await
}

fn operation_fingerprint<T: Serialize>(caller_fingerprint: &str, input: &T) -> DbResult<String> {
    Ok(format!(
        "caller:{caller_fingerprint}|actual:{}",
        serde_json::to_string(input)?
    ))
}

pub async fn begin_operation_on_conn(
    conn: &Connection,
    operation_id: &str,
    kind: &str,
    input_fingerprint: &str,
    now: i64,
) -> DbResult<()> {
    let mut rows = conn
        .query(
            "SELECT input_fingerprint FROM learning_operations WHERE operation_id = ?1",
            turso::params![operation_id],
        )
        .await?;
    if let Some(row) = rows.next().await? {
        let existing: String = row.get(0)?;
        if existing != input_fingerprint {
            return Err("operation_id already used with different input".into());
        }
        return Ok(());
    }
    drop(rows);
    conn.execute(
        "INSERT INTO learning_operations \
           (operation_id, kind, input_fingerprint, status, created_at, updated_at) \
         VALUES (?1, ?2, ?3, 'pending', ?4, ?4)",
        turso::params![operation_id, kind, input_fingerprint, now],
    )
    .await?;
    Ok(())
}

async fn completed_operation_response_on_conn(
    conn: &Connection,
    operation_id: &str,
    input_fingerprint: &str,
) -> DbResult<Option<serde_json::Value>> {
    let mut rows = conn
        .query(
            "SELECT input_fingerprint, status, response_json FROM learning_operations WHERE operation_id = ?1",
            turso::params![operation_id],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Ok(None);
    };
    let existing: String = row.get(0)?;
    if existing != input_fingerprint {
        return Err("operation_id already used with different input".into());
    }
    let status: String = row.get(1)?;
    if status != "completed" {
        return Ok(None);
    }
    let response_json = nullable_string(&row, 2)?.unwrap_or_else(|| "{}".into());
    Ok(Some(serde_json::from_str(&response_json)?))
}

pub async fn complete_operation_on_conn(
    conn: &Connection,
    operation_id: &str,
    response: &serde_json::Value,
    now: i64,
) -> DbResult<()> {
    conn.execute(
        "UPDATE learning_operations SET status = 'completed', response_json = ?1, updated_at = ?2 \
          WHERE operation_id = ?3",
        turso::params![serde_json::to_string(response)?, now, operation_id],
    )
    .await?;
    Ok(())
}

pub async fn fail_operation_on_conn(
    conn: &Connection,
    operation_id: &str,
    error: &str,
    now: i64,
) -> DbResult<()> {
    conn.execute(
        "UPDATE learning_operations SET status = 'failed', error = ?1, updated_at = ?2 \
          WHERE operation_id = ?3",
        turso::params![error, now, operation_id],
    )
    .await?;
    Ok(())
}

async fn insert_attempt_only_on_conn(
    conn: &Connection,
    input: &RecordPracticeAttemptInput,
) -> DbResult<()> {
    validate_attempt(input)?;
    conn.execute(
        "INSERT INTO practice_attempts \
           (attempt_id, operation_id, session_id, item_id, word_id, card_kind, activity, outcome, \
            assisted, revealed_before_answer, answer_json, feedback_json, occurred_at, duration_ms, material_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
         ON CONFLICT(operation_id, word_id, activity) DO NOTHING",
        turso::params![
            input.attempt_id.clone(),
            input.operation_id.clone(),
            input.session_id.clone(),
            input.item_id.clone(),
            input.word_id,
            input.card_kind.clone(),
            input.activity.clone(),
            input.outcome.clone(),
            input.assisted as i64,
            input.revealed_before_answer as i64,
            answer_payload(input),
            input.feedback_json.clone(),
            input.occurred_at,
            input.duration_ms,
            input.material_id,
        ],
    )
    .await?;
    Ok(())
}

async fn read_schedule_revision(conn: &Connection, word_id: i64, card_kind: &str) -> DbResult<i64> {
    let mut rows = conn
        .query(
            "SELECT revision FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
            turso::params![word_id, card_kind],
        )
        .await?;
    rows.next()
        .await?
        .map(|row| row.get::<i64>(0))
        .transpose()?
        .ok_or_else(|| "scheduled card not found".into())
}

async fn read_schedule_epoch(conn: &Connection, word_id: i64, card_kind: &str) -> DbResult<i64> {
    let mut rows = conn
        .query(
            "SELECT schedule_epoch FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
            turso::params![word_id, card_kind],
        )
        .await?;
    rows.next()
        .await?
        .map(|row| row.get::<i64>(0))
        .transpose()?
        .ok_or_else(|| "scheduled card not found".into())
}

async fn read_legacy_status(
    conn: &Connection,
    word_id: i64,
    card_kind: &str,
) -> DbResult<Option<String>> {
    let mut rows = conn
        .query(
            "SELECT legacy_status FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
            turso::params![word_id, card_kind],
        )
        .await?;
    if let Some(row) = rows.next().await? {
        nullable_string(&row, 0)
    } else {
        Err("scheduled card not found".into())
    }
}

async fn read_schedule_json(conn: &Connection, word_id: i64, card_kind: &str) -> DbResult<String> {
    let mut rows = conn
        .query(
            "SELECT json_object('word_id', word_id, 'card_kind', card_kind, 'state', state, \
                 'stability', stability, 'difficulty', difficulty, 'elapsed_days', elapsed_days, \
                 'scheduled_days', scheduled_days, 'learning_steps', learning_steps, 'reps', reps, \
                 'lapses', lapses, 'last_review', last_review, 'due', due, 'revision', revision, \
                 'schedule_epoch', schedule_epoch, 'scheduler_version', scheduler_version) \
               FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
            turso::params![word_id, card_kind],
        )
        .await?;
    rows.next()
        .await?
        .map(|row| row.get::<String>(0))
        .transpose()?
        .ok_or_else(|| "scheduled card not found".into())
}

async fn validate_attempt_session_item_on_conn(
    conn: &Connection,
    input: &RecordPracticeAttemptInput,
) -> DbResult<()> {
    match (&input.session_id, &input.item_id) {
        (None, None) => return Ok(()),
        (Some(_), Some(_)) => {}
        _ => return Err("attempt session_id and item_id must be provided together".into()),
    }
    let session_id = input.session_id.as_deref().expect("checked session id");
    let item_id = input.item_id.as_deref().expect("checked item id");
    let mut rows = conn
        .query(
            "SELECT plan_json, status FROM learning_sessions WHERE session_id = ?1",
            turso::params![session_id],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Err("learning session not found".into());
    };
    let session_status: String = row.get(1)?;
    if session_status != "active" {
        return Err("learning session is not active".into());
    }
    let raw: String = row.get(0)?;
    drop(rows);
    let items: serde_json::Value = serde_json::from_str(&raw)?;
    let Some(array) = items.as_array() else {
        return Err("learning session plan is invalid".into());
    };
    let Some(item) = array
        .iter()
        .find(|item| item.get("item_id").and_then(|v| v.as_str()) == Some(item_id))
    else {
        return Err("learning session item not found".into());
    };
    let item_card_kind = item.get("card_kind").and_then(|v| v.as_str());
    if item.get("word_id").and_then(|v| v.as_i64()) != Some(input.word_id)
        || item_card_kind != input.card_kind.as_deref()
        || item.get("activity").and_then(|v| v.as_str()) != Some(input.activity.as_str())
        || item.get("attempt_id").and_then(|v| v.as_str()) != Some(input.attempt_id.as_str())
    {
        return Err("learning session item does not match attempt input".into());
    }
    if item.get("status").and_then(|v| v.as_str()) != Some("pending") {
        return Err("learning session item is not pending".into());
    }
    Ok(())
}

fn attempt_advances_learning_session(input: &RecordPracticeAttemptInput) -> bool {
    match (&input.session_id, &input.item_id) {
        (Some(_), Some(_)) => matches!(
            input.activity.as_str(),
            "meaning_recall" | "form_recall" | "context_cloze"
        ),
        (None, None) => false,
        _ => true,
    }
}

fn attempt_completion_status(outcome: &str) -> &'static str {
    match outcome {
        "skip" | "skipped" => "skipped",
        _ => "completed",
    }
}

async fn read_review_item(
    conn: &Connection,
    input: &SubmitReviewInput,
    require_pending_checks: bool,
) -> DbResult<serde_json::Value> {
    let mut rows = conn
        .query(
            "SELECT plan_json, status FROM learning_sessions WHERE session_id = ?1",
            turso::params![input.session_id.clone()],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Err("learning session not found".into());
    };
    let session_status: String = row.get(1)?;
    // A concurrent loser can arrive after the winner closed the session.
    // Permit identity validation for the stale-revision response only. The
    // second pass still requires an active session before any grading.
    if session_status != "active" && (require_pending_checks || session_status != "completed") {
        return Err("learning session is not active".into());
    }
    let raw: String = row.get(0)?;
    drop(rows);
    let items = parse_plan_items(&raw)?;
    let Some(array) = items.as_array() else {
        return Err("learning session plan is invalid".into());
    };
    let Some(item) = array
        .iter()
        .find(|item| item.get("item_id").and_then(|v| v.as_str()) == Some(input.item_id.as_str()))
        .cloned()
    else {
        return Err("learning session item not found".into());
    };
    if item.get("word_id").and_then(|v| v.as_i64()) != Some(input.word_id)
        || item.get("card_kind").and_then(|v| v.as_str()) != Some(input.card_kind.as_str())
        || item.get("activity").and_then(|v| v.as_str()) != Some(input.activity.as_str())
        || item.get("expected_revision").and_then(|v| v.as_i64()) != Some(input.expected_revision)
        || item.get("attempt_id").and_then(|v| v.as_str()) != Some(input.attempt_id.as_str())
    {
        return Err("learning session item does not match review input".into());
    }
    if require_pending_checks {
        let item_status = item.get("status").and_then(|v| v.as_str());
        if item_status == Some("buried") {
            return Err("learning session item is buried by recent sibling practice".into());
        } else if item_status != Some("pending") {
            return Err("learning session item is not pending".into());
        }
        if item
            .get("assisted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || item
                .get("revealed_before_answer")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        {
            return Err("assisted session item is not eligible for FSRS grading".into());
        }
        if array.iter().any(|other| {
            other.get("item_id").and_then(|v| v.as_str()) != Some(input.item_id.as_str())
                && other.get("word_id").and_then(|v| v.as_i64()) == Some(input.word_id)
                && is_sibling_item(other, &input.card_kind)
                && other
                    .get("revealed_at")
                    .and_then(|v| v.as_i64())
                    .is_some_and(|revealed_at| {
                        input.reviewed_at >= revealed_at
                            && input.reviewed_at - revealed_at < 30 * 60 * 1000
                    })
        }) {
            return Err("sibling card is buried after a recent reveal".into());
        }
    }
    let prompt = item
        .get("prompt")
        .ok_or_else(|| "learning session item is missing prompt".to_string())?;
    if !prompt.is_object() {
        return Err("learning session item prompt is invalid".into());
    }
    if prompt.get("card_revision").and_then(|v| v.as_i64()) != Some(input.expected_revision) {
        return Err("learning session item prompt revision is stale".into());
    }
    let card = item
        .get("card_snapshot")
        .ok_or_else(|| "learning session item is missing card snapshot".to_string())?;
    if card.get("revision").and_then(|v| v.as_i64()) != Some(input.expected_revision)
        || card.get("word_id").and_then(|v| v.as_i64()) != Some(input.word_id)
        || card.get("card_kind").and_then(|v| v.as_str()) != Some(input.card_kind.as_str())
    {
        return Err("learning session item card snapshot is stale".into());
    }
    validate_review_prompt_available(&item, input)?;
    Ok(item)
}

fn validate_review_prompt_available(
    item: &serde_json::Value,
    input: &SubmitReviewInput,
) -> DbResult<()> {
    let prompt = item
        .get("prompt")
        .ok_or_else(|| "learning session item is missing prompt".to_string())?;
    match input.activity.as_str() {
        "meaning_recall" => {
            if has_meaning_cue(prompt) {
                Ok(())
            } else {
                Err("meaning recall prompt is missing an answer cue".into())
            }
        }
        "form_recall" => {
            if has_meaning_cue(prompt) && has_accepted_forms(prompt) {
                Ok(())
            } else {
                Err("form recall prompt is missing cue or accepted forms".into())
            }
        }
        _ => Ok(()),
    }
}

fn has_meaning_cue(prompt: &serde_json::Value) -> bool {
    non_empty_prompt_string(prompt, &["gloss", "focus_gloss", "accepted_meaning"])
        || prompt
            .get("accepted_meanings")
            .and_then(|value| value.as_array())
            .is_some_and(|values| {
                values
                    .iter()
                    .any(|value| value.as_str().is_some_and(|s| !s.trim().is_empty()))
            })
        || prompt.get("focus_sense").is_some_and(|focus| {
            non_empty_prompt_string(focus, &["gloss", "definition", "meaning"])
        })
}

fn has_accepted_forms(prompt: &serde_json::Value) -> bool {
    prompt
        .get("accepted_forms")
        .and_then(|value| value.as_array())
        .is_some_and(|values| {
            values
                .iter()
                .any(|value| value.as_str().is_some_and(|s| !s.trim().is_empty()))
        })
}

fn non_empty_prompt_string(prompt: &serde_json::Value, keys: &[&str]) -> bool {
    keys.iter().any(|key| {
        prompt
            .get(*key)
            .and_then(|value| value.as_str())
            .is_some_and(|value| !value.trim().is_empty())
    })
}

async fn validate_schedule_clock(conn: &Connection, input: &SubmitReviewInput) -> DbResult<()> {
    let mut rows = conn
        .query(
            "SELECT due, last_review FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
            turso::params![input.word_id, input.card_kind.clone()],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Err("scheduled card not found".into());
    };
    let due = row.get::<i64>(0)?;
    let last_review = nullable_i64(&row, 1)?;
    if input.reviewed_at < due {
        return Err("review clock is before scheduled due time".into());
    }
    if last_review.is_some_and(|last| input.reviewed_at <= last) {
        return Err("review clock must be after previous review".into());
    }
    Ok(())
}

async fn reject_recent_independent_success(
    conn: &Connection,
    input: &SubmitReviewInput,
) -> DbResult<()> {
    let window_start = input.reviewed_at - 30 * 60 * 1000;
    let mut rows = conn
        .query(
            "SELECT 1 FROM practice_attempts               WHERE word_id = ?1 AND occurred_at > ?2 AND occurred_at <= ?3                 AND lower(outcome) IN ('correct', 'success', 'good', 'hard', 'easy')                 AND COALESCE(item_id, '') != ?4                 AND (card_kind IS NULL OR card_kind != ?5)               LIMIT 1",
            turso::params![
                input.word_id,
                window_start,
                input.reviewed_at,
                input.item_id.clone(),
                input.card_kind.clone()
            ],
        )
        .await?;
    if rows.next().await?.is_some() {
        return Err("sibling card is buried after recent independent practice".into());
    }
    Ok(())
}

async fn requires_first_actual_review_quota(
    conn: &Connection,
    word_id: i64,
    card_kind: &str,
) -> DbResult<bool> {
    let mut rows = conn
        .query(
            "SELECT state, legacy_status FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
            turso::params![word_id, card_kind],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Err("scheduled card not found".into());
    };
    let state = row.get::<i64>(0)?;
    let legacy_status = nullable_string(&row, 1)?;
    Ok(state == 0
        || matches!(
            legacy_status.as_deref(),
            Some("needs_rebaseline" | "pending_new_epoch")
        ))
}

async fn review_policy_calendar(
    conn: &Connection,
    input: &SubmitReviewInput,
) -> DbResult<(String, String)> {
    if let (Some(timezone), Some(learning_day)) = (&input.timezone, &input.learning_day) {
        return Ok((timezone.clone(), learning_day.clone()));
    }
    let mut rows = conn
        .query(
            "SELECT timezone, learning_day FROM learning_sessions WHERE session_id = ?1",
            turso::params![input.session_id.clone()],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Err("learning session not found".into());
    };
    Ok((row.get::<String>(0)?, row.get::<String>(1)?))
}

async fn read_current_prompt(
    conn: &Connection,
    word_id: i64,
    card_kind: &str,
) -> DbResult<serde_json::Value> {
    let mut rows = conn
        .query(
            "SELECT COALESCE(s.prompt_json, '{}'), w.lemma, s.revision \
               FROM srs_schedule s JOIN words w ON w.id = s.word_id \
              WHERE s.word_id = ?1 AND s.card_kind = ?2",
            turso::params![word_id, card_kind],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Err("scheduled card not found".into());
    };
    let raw: String = row.get(0)?;
    let lemma: String = row.get(1)?;
    let revision: i64 = row.get(2)?;
    prompt_from_json(&raw, &lemma, revision)
}

async fn active_session_items(conn: &Connection, session_id: &str) -> DbResult<serde_json::Value> {
    let mut rows = conn
        .query(
            "SELECT plan_json FROM learning_sessions WHERE session_id = ?1 AND status = 'active'",
            turso::params![session_id],
        )
        .await?;
    let row = rows.next().await?.ok_or("learning session is not active")?;
    parse_plan_items(&row.get::<String>(0)?)
}

fn pending_item_mut<'a>(
    items: &'a mut serde_json::Value,
    item_id: &str,
) -> DbResult<&'a mut serde_json::Value> {
    let item = items
        .as_array_mut()
        .ok_or("learning session plan is invalid")?
        .iter_mut()
        .find(|item| item["item_id"] == item_id)
        .ok_or("learning session item not found")?;
    if item["status"] != "pending" {
        return Err("learning session item is not pending".into());
    }
    Ok(item)
}

async fn mark_session_item(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
    status: &str,
    now: i64,
    again: Option<serde_json::Value>,
) -> DbResult<()> {
    let mut items = active_session_items(conn, session_id).await?;
    pending_item_mut(&mut items, item_id)?["status"] = status.into();
    if let Some(next) = again {
        let array = items
            .as_array_mut()
            .ok_or("learning session plan is invalid")?;
        if !array.iter().any(|item| {
            item["word_id"] == next["word_id"]
                && item["card_kind"] == next["card_kind"]
                && item["status"] == "pending"
        }) {
            array.push(next);
        }
    }
    persist_session_items(conn, session_id, &items, now).await
}

async fn persist_session_items(
    conn: &Connection,
    session_id: &str,
    items: &serde_json::Value,
    now: i64,
) -> DbResult<()> {
    let (due_total, due_remaining, budget_task_count, completed_budget_count) =
        session_counters(items);
    conn.execute(
        "UPDATE learning_sessions SET plan_json = ?1, updated_at = ?2, due_total = ?3, due_remaining = ?4,
          budget_task_count = ?5, completed_budget_count = ?6,
          status = CASE WHEN ?8 = 1 THEN status ELSE 'completed' END WHERE session_id = ?7",
        turso::params![
            serde_json::to_string(&items)?,
            now,
            due_total,
            due_remaining,
            budget_task_count,
            completed_budget_count,
            session_id, i64::from(has_unfinished_items(items)),
        ],
    )
    .await?;
    Ok(())
}

async fn bury_pending_sibling_items_on_conn(
    conn: &Connection,
    word_id: i64,
    source_session_id: Option<&str>,
    source_item_id: Option<&str>,
    source_card_kind: Option<&str>,
    buried_until: i64,
    now: i64,
) -> DbResult<()> {
    let mut rows = conn
        .query(
            "SELECT session_id, plan_json FROM learning_sessions WHERE status IN ('active','paused')",
            (),
        )
        .await?;
    let mut updates = Vec::new();
    while let Some(row) = rows.next().await? {
        let session_id: String = row.get(0)?;
        let raw: String = row.get(1)?;
        let mut items: serde_json::Value = serde_json::from_str(&raw)?;
        let Some(array) = items.as_array_mut() else {
            continue;
        };
        let mut changed = false;
        for item in array {
            if source_session_id == Some(session_id.as_str())
                && source_item_id.is_some_and(|item_id| {
                    item.get("item_id").and_then(|v| v.as_str()) == Some(item_id)
                })
            {
                continue;
            }
            if !matches!(item["status"].as_str(), Some("pending" | "buried"))
                || item["buried_until"]
                    .as_i64()
                    .is_some_and(|until| until >= buried_until)
                || item.get("word_id").and_then(|v| v.as_i64()) != Some(word_id)
                || !is_sibling_item(item, source_card_kind.unwrap_or_default())
            {
                continue;
            }
            item["status"] = serde_json::Value::String("buried".into());
            item["buried_until"] = serde_json::Value::Number(buried_until.into());
            item["buried_reason"] = serde_json::Value::String("recent_sibling_practice".into());
            changed = true;
        }
        if changed {
            updates.push((session_id, items));
        }
    }
    drop(rows);
    for (session_id, items) in updates {
        persist_session_items(conn, &session_id, &items, now).await?;
    }
    Ok(())
}

fn is_sibling_item(item: &serde_json::Value, card_kind: &str) -> bool {
    item.get("card_kind")
        .and_then(|value| value.as_str())
        .is_none_or(|other_kind| other_kind != card_kind)
}

fn is_successful_practice_outcome(outcome: &str) -> bool {
    matches!(
        outcome.to_ascii_lowercase().as_str(),
        "correct" | "success" | "good" | "hard" | "easy"
    )
}

async fn session_has_duration_budget_remaining_on_conn(
    conn: &Connection,
    session_id: &str,
) -> DbResult<bool> {
    let mut rows = conn
        .query(
            "SELECT session_minutes FROM learning_sessions WHERE session_id = ?1",
            turso::params![session_id],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Err("learning session not found".into());
    };
    let budget_ms = row.get::<i64>(0)?.max(1) * 60_000;
    drop(rows);
    let mut rows = conn
        .query(
            "SELECT COALESCE(SUM(duration_ms), 0) FROM practice_attempts \
              WHERE session_id = ?1 AND duration_ms IS NOT NULL AND duration_ms > 0",
            turso::params![session_id],
        )
        .await?;
    let elapsed_ms = rows
        .next()
        .await?
        .map(|row| row.get::<i64>(0))
        .transpose()?
        .unwrap_or(0);
    Ok(elapsed_ms < budget_ms)
}

fn again_item(
    mut next: serde_json::Value,
    input: &SubmitReviewInput,
    revision: i64,
    epoch: i64,
) -> DbResult<serde_json::Value> {
    let due = input.update.due;
    let item_id = format!("{}:{}:{revision}:{due}", input.word_id, input.card_kind);
    next["attempt_id"] = format!("attempt:{}:{item_id}", input.session_id).into();
    next["item_id"] = item_id.into();
    next["expected_revision"] = revision.into();
    next["prompt"]["card_revision"] = revision.into();
    next["due"] = due.into();
    next["status"] = "pending".into();
    next["reason"] = "due_learning".into();
    let prompt_json = next["prompt"].to_string();
    let card = &mut next["card_snapshot"];
    for (field, value) in serde_json::to_value(&input.update)?
        .as_object()
        .ok_or("invalid card update")?
    {
        card[field] = value.clone();
    }
    card["revision"] = revision.into();
    card["schedule_epoch"] = epoch.into();
    card["legacy_status"] = serde_json::Value::Null;
    card["scheduler_version"] = input.scheduler_version.clone().into();
    card["params_json"] = input.params_json.clone().into();
    card["prompt_json"] = prompt_json.into();
    Ok(next)
}

fn session_counters(items: &serde_json::Value) -> (i64, i64, i64, i64) {
    let Some(array) = items.as_array() else {
        return (0, 0, 0, 0);
    };
    let due_total = array.iter().filter(|item| is_due_reason(item)).count() as i64;
    let due_remaining = array
        .iter()
        .filter(|item| {
            is_due_reason(item) && matches!(item["status"].as_str(), Some("pending" | "buried"))
        })
        .count() as i64;
    let budget_task_count = array.len() as i64;
    let completed_budget_count = array
        .iter()
        .filter(|item| item.get("status").and_then(|v| v.as_str()) == Some("completed"))
        .count() as i64;
    (
        due_total,
        due_remaining,
        budget_task_count,
        completed_budget_count,
    )
}

fn answer_payload(input: &RecordPracticeAttemptInput) -> String {
    serde_json::json!({
        "answer": input.answer,
        "feedback_source": input.feedback_source,
    })
    .to_string()
}

fn is_due_reason(item: &serde_json::Value) -> bool {
    matches!(
        item.get("reason").and_then(|v| v.as_str()),
        Some("due_learning" | "overdue_review" | "due_review")
    )
}

async fn finish_tx<T>(conn: &Connection, result: DbResult<T>) -> DbResult<T> {
    match result {
        Ok(value) => {
            conn.execute("COMMIT;", ()).await?;
            Ok(value)
        }
        Err(err) => {
            let _ = conn.execute("ROLLBACK;", ()).await;
            Err(err)
        }
    }
}

fn validate_attempt(input: &RecordPracticeAttemptInput) -> DbResult<()> {
    require_id("operation_id", &input.operation_id)?;
    require_id("attempt_id", &input.attempt_id)?;
    validate_card_kind(input.card_kind.as_deref())?;
    if !matches!(
        input.activity.as_str(),
        "meaning_recall" | "form_recall" | "context_cloze" | "story_mcq" | "writing"
    ) {
        return Err("invalid activity".into());
    }
    if input.occurred_at <= 0 {
        return Err("invalid occurred_at".into());
    }
    if input.duration_ms.is_some_and(|v| v < 0) {
        return Err("invalid duration_ms".into());
    }
    Ok(())
}

fn validate_start_session(input: &StartLearningSessionInput) -> DbResult<()> {
    require_id("operation_id", &input.operation_id)?;
    if input.timezone.trim().is_empty() {
        return Err("timezone cannot be empty".into());
    }
    if input.now_ms <= 0 {
        return Err("invalid now_ms".into());
    }
    if input.session_minutes.is_some_and(|v| v <= 0) {
        return Err("invalid session_minutes".into());
    }
    Ok(())
}

fn validate_review(input: &SubmitReviewInput) -> DbResult<()> {
    validate_card_kind(Some(&input.card_kind))?;
    if !matches!(input.activity.as_str(), "meaning_recall" | "form_recall") {
        return Err("review activity must be a recall activity".into());
    }
    rating_code(&input.rating)?;
    if input.expected_revision < 0 || input.reviewed_at <= 0 {
        return Err("invalid review revision or time".into());
    }
    if input.scheduler_version.trim().is_empty() {
        return Err("scheduler_version cannot be empty".into());
    }
    serde_json::from_str::<serde_json::Value>(&input.params_json)
        .map_err(|e| format!("params_json is invalid: {e}"))?;
    let u = &input.update;
    if !(0..=3).contains(&u.state)
        || !u.stability.is_finite()
        || !u.difficulty.is_finite()
        || u.elapsed_days < 0
        || u.scheduled_days < 0
        || u.learning_steps < 0
        || u.reps < 0
        || u.lapses < 0
        || u.due <= 0
        || u.due < input.reviewed_at
    {
        return Err("invalid card update due/time".into());
    }
    if u.last_review != Some(input.reviewed_at) {
        return Err("schedule update last_review must match reviewed_at".into());
    }
    Ok(())
}

fn validate_add_learning_card(input: &AddLearningCardInput) -> DbResult<()> {
    if let Some(version) = &input.scheduler_version {
        require_id("scheduler_version", version)?;
    }
    require_id("operation_id", &input.operation_id)?;
    if input.lemma.trim().is_empty() {
        return Err("lemma cannot be empty".into());
    }
    validate_card_kind(input.card_kind.as_deref())?;
    if input.now_ms <= 0 {
        return Err("invalid now_ms".into());
    }
    Ok(())
}

fn validate_session_item_event(input: &SessionItemEventInput) -> DbResult<()> {
    require_id("operation_id", &input.operation_id)?;
    require_id("session_id", &input.session_id)?;
    require_id("item_id", &input.item_id)?;
    if !matches!(input.event.as_str(), "pause" | "resume" | "skip" | "reveal") {
        return Err("invalid session event".into());
    }
    if input.occurred_at <= 0 {
        return Err("invalid occurred_at".into());
    }
    Ok(())
}

fn require_id(name: &str, value: &str) -> DbResult<()> {
    if value.trim().is_empty() {
        Err(format!("{name} cannot be empty").into())
    } else {
        Ok(())
    }
}

fn validate_card_kind(value: Option<&str>) -> DbResult<()> {
    if matches!(value, None | Some("meaning_recall" | "form_recall")) {
        Ok(())
    } else {
        Err("invalid card_kind".into())
    }
}

fn rating_code(value: &str) -> DbResult<i64> {
    match value {
        "again" => Ok(1),
        "hard" => Ok(2),
        "good" => Ok(3),
        "easy" => Ok(4),
        _ => Err("invalid rating".into()),
    }
}

async fn lookup_word_id(conn: &Connection, lemma: &str) -> DbResult<i64> {
    let mut rows = conn
        .query(
            "SELECT id FROM words WHERE lemma = ?1",
            turso::params![lemma],
        )
        .await?;
    rows.next()
        .await?
        .map(|row| row.get::<i64>(0))
        .transpose()?
        .ok_or_else(|| "word not found".into())
}

pub async fn load_session_on_conn(
    conn: &Connection,
    session_id: &str,
) -> DbResult<Option<LearningSessionPlan>> {
    ensure_learning_schema_on_conn(conn).await?;
    let mut rows = conn
        .query(
            "SELECT session_id, policy_version, timezone, learning_day, plan_json, status, created_at, updated_at, due_total, due_remaining, budget_task_count, completed_budget_count, session_minutes, daily_new_limit                FROM learning_sessions WHERE session_id = ?1 LIMIT 1",
            turso::params![session_id],
        )
        .await?;
    rows.next()
        .await?
        .map(|row| row_to_session(&row))
        .transpose()
}

// Plans written by older versions could carry the prompt's creation revision.
// Only restore the derived revision when the two independent snapshots agree.
// Submission still checks the live schedule revision and full prompt contents.
fn parse_plan_items(raw: &str) -> DbResult<serde_json::Value> {
    let mut items: serde_json::Value = serde_json::from_str(raw)?;
    if let Some(array) = items.as_array_mut() {
        for item in array {
            if let Some(revision) = item["expected_revision"].as_i64() {
                if matches!(item["status"].as_str(), Some("pending" | "buried"))
                    && item["card_snapshot"]["revision"] == revision
                    && item["prompt"]["card_revision"]
                        .as_i64()
                        .is_some_and(|old| old < revision)
                {
                    item["prompt"]["card_revision"] = revision.into();
                    item["card_snapshot"]["prompt_json"] = item["prompt"].to_string().into();
                }
            }
        }
    }
    Ok(items)
}

fn row_to_session(row: &turso::Row) -> DbResult<LearningSessionPlan> {
    let plan_json: String = row.get(4)?;
    let items = parse_plan_items(&plan_json)?;
    // Older plans stored a library-wide total until the first attempt.
    let (due_total, due_remaining, budget_task_count, completed_budget_count) =
        session_counters(&items);
    Ok(LearningSessionPlan {
        session_id: row.get(0)?,
        policy_version: row.get(1)?,
        timezone: row.get(2)?,
        learning_day: row.get(3)?,
        items,
        status: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        due_total,
        due_remaining,
        budget_task_count,
        completed_budget_count,
        session_minutes: row.get::<i64>(12).unwrap_or(10),
        daily_new_limit: row.get::<i64>(13).unwrap_or(5),
    })
}

fn prompt_from_json(raw: &str, _lemma: &str, revision: i64) -> DbResult<serde_json::Value> {
    let mut prompt =
        serde_json::from_str::<serde_json::Value>(raw).unwrap_or_else(|_| serde_json::json!({}));
    if !prompt.is_object() {
        prompt = serde_json::json!({});
    }
    let object = prompt.as_object_mut().expect("object prompt");
    object
        .entry("prompt_version")
        .or_insert_with(|| serde_json::Value::Number(1.into()));
    object.insert("card_revision".into(), revision.into());
    object
        .entry("focus_sense")
        .or_insert(serde_json::Value::Null);
    object.entry("gloss").or_insert(serde_json::Value::Null);
    object
        .entry("part_of_speech")
        .or_insert(serde_json::Value::Null);
    object
        .entry("accepted_forms")
        .or_insert_with(|| serde_json::Value::Array(Vec::new()));
    object.entry("context").or_insert(serde_json::Value::Null);
    object
        .entry("provenance")
        .or_insert_with(|| serde_json::Value::String("schedule".into()));
    Ok(prompt)
}

fn utc_learning_day(now_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(now_ms)
        .map(|dt| dt.date_naive().to_string())
        .unwrap_or_else(|| "1970-01-01".into())
}

fn nullable_string(row: &turso::Row, col: usize) -> DbResult<Option<String>> {
    match row.get_value(col)? {
        turso::Value::Null => Ok(None),
        turso::Value::Text(value) => Ok(Some(value.clone())),
        _ => Err("expected nullable text column".into()),
    }
}

fn nullable_i64(row: &turso::Row, col: usize) -> DbResult<Option<i64>> {
    match row.get_value(col)? {
        turso::Value::Null => Ok(None),
        turso::Value::Integer(value) => Ok(Some(value)),
        _ => Err("expected nullable integer column".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turso::Builder;

    async fn setup() -> Connection {
        let db = Builder::new_local(":memory:").build().await.unwrap();
        let conn = db.connect().unwrap();
        conn.execute("PRAGMA foreign_keys = ON;", ()).await.unwrap();
        conn.execute_batch(
            "
            CREATE TABLE words (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              lemma TEXT NOT NULL UNIQUE,
              first_seen_at INTEGER,
              created_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE materials (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              title TEXT NOT NULL,
              created_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE word_materials (
              word_id INTEGER NOT NULL REFERENCES words(id),
              material_id INTEGER NOT NULL REFERENCES materials(id),
              sentence_preview TEXT,
              occurrences INTEGER NOT NULL DEFAULT 1,
              PRIMARY KEY(word_id, material_id)
            );
            CREATE TABLE settings (
              key TEXT PRIMARY KEY,
              value TEXT NOT NULL,
              updated_at INTEGER NOT NULL
            );
            CREATE TABLE srs_schedule (
              word_id INTEGER NOT NULL REFERENCES words(id),
              card_kind TEXT NOT NULL CHECK(card_kind IN ('meaning_recall','form_recall')),
              state INTEGER NOT NULL,
              learning_steps INTEGER NOT NULL,
              stability REAL NOT NULL,
              difficulty REAL NOT NULL,
              elapsed_days INTEGER NOT NULL,
              scheduled_days INTEGER NOT NULL,
              reps INTEGER NOT NULL DEFAULT 0,
              lapses INTEGER NOT NULL DEFAULT 0,
              last_review INTEGER,
              due INTEGER NOT NULL,
              revision INTEGER NOT NULL DEFAULT 0,
              schedule_epoch INTEGER NOT NULL DEFAULT 0,
              scheduler_version TEXT NOT NULL,
              params_json TEXT NOT NULL,
              prompt_json TEXT,
              enabled INTEGER NOT NULL DEFAULT 1,
              legacy_status TEXT,
              created_at INTEGER NOT NULL DEFAULT 0,
              updated_at INTEGER NOT NULL DEFAULT 0,
              PRIMARY KEY(word_id, card_kind)
            );
            CREATE TABLE srs_review_log (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              word_id INTEGER NOT NULL REFERENCES words(id),
              card_kind TEXT NOT NULL,
              schedule_epoch INTEGER NOT NULL,
              operation_id TEXT,
              rating INTEGER NOT NULL,
              reviewed_at INTEGER NOT NULL,
              before_json TEXT,
              after_json TEXT,
              params_json TEXT,
              scheduler_version TEXT
            );
            ",
        )
        .await
        .unwrap();
        ensure_learning_schema_on_conn(&conn).await.unwrap();
        conn
    }

    async fn seed_card(conn: &Connection, revision: i64) -> i64 {
        conn.execute("INSERT INTO words (lemma) VALUES ('ephemeral')", ())
            .await
            .unwrap();
        let mut rows = conn
            .query("SELECT id FROM words WHERE lemma = 'ephemeral'", ())
            .await
            .unwrap();
        let word_id: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        drop(rows);
        let prompt = serde_json::json!({
            "prompt_version": 1,
            "card_revision": revision,
            "focus_sense": null,
            "gloss": "temporary meaning",
            "part_of_speech": null,
            "accepted_forms": ["ephemeral"],
            "context": null,
            "provenance": "schedule"
        })
        .to_string();
        conn.execute(
            "INSERT INTO srs_schedule \
               (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, \
                scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, prompt_json) \
             VALUES (?1, 'meaning_recall', 2, 0, 1.0, 5.0, 0, 1, 1, 0, NULL, 1700000000000, ?2, 0, 'ts-fsrs@5.4.2', '{}', ?3)",
            turso::params![word_id, revision, prompt],
        )
        .await
        .unwrap();
        word_id
    }

    async fn seed_named_card(
        conn: &Connection,
        lemma: &str,
        state: i64,
        stability: f64,
        due: i64,
        revision: i64,
        last_review: Option<i64>,
    ) -> i64 {
        conn.execute(
            "INSERT INTO words (lemma, first_seen_at, created_at) VALUES (?1, ?2, ?2)",
            turso::params![lemma, 1_695_000_000_000_i64],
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
        let word_id: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        drop(rows);
        let prompt = serde_json::json!({
            "prompt_version": 1,
            "card_revision": revision,
            "gloss": format!("{lemma} gloss"),
            "accepted_forms": [lemma]
        })
        .to_string();
        conn.execute(
            "INSERT INTO srs_schedule \
               (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, \
                scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, prompt_json) \
             VALUES (?1, 'meaning_recall', ?2, 0, ?3, 5.0, 0, 1, 1, 0, ?4, ?5, ?6, 0, 'ts-fsrs@5.4.2', '{}', ?7)",
            turso::params![word_id, state, stability, last_review, due, revision, prompt],
        )
        .await
        .unwrap();
        word_id
    }

    async fn seed_form_card(conn: &Connection, word_id: i64, revision: i64) {
        let prompt = serde_json::json!({
            "prompt_version": 1,
            "card_revision": revision,
            "focus_sense": null,
            "gloss": "temporary meaning",
            "part_of_speech": null,
            "accepted_forms": ["ephemeral"],
            "context": null,
            "provenance": "schedule"
        })
        .to_string();
        conn.execute(
            "INSERT INTO srs_schedule \
               (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, \
                scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, prompt_json) \
             VALUES (?1, 'form_recall', 2, 0, 1.0, 5.0, 0, 1, 1, 0, NULL, 1700000000000, ?2, 0, 'ts-fsrs@5.4.2', '{}', ?3)",
            turso::params![word_id, revision, prompt],
        )
        .await
        .unwrap();
    }

    fn review_input(word_id: i64, op: &str, fp: &str, expected_revision: i64) -> SubmitReviewInput {
        SubmitReviewInput {
            operation_id: op.into(),
            input_fingerprint: fp.into(),
            session_id: "session-1".into(),
            item_id: "item-1".into(),
            attempt_id: "attempt-1".into(),
            word_id,
            card_kind: "meaning_recall".into(),
            activity: "meaning_recall".into(),
            rating: "good".into(),
            expected_revision,
            update: FullCardUpdate {
                state: 2,
                stability: 2.0,
                difficulty: 4.8,
                elapsed_days: 1,
                scheduled_days: 2,
                learning_steps: 0,
                reps: 2,
                lapses: 0,
                last_review: Some(1_700_000_010_000),
                due: 1_700_172_800_000,
            },
            reviewed_at: 1_700_000_010_000,
            scheduler_version: "ts-fsrs@5.4.2".into(),
            params_json: "{}".into(),
            timezone: Some("America/Winnipeg".into()),
            learning_day: Some("2026-09-04".into()),
            duration_ms: Some(1_000),
            answer: Some("brief".into()),
        }
    }

    fn review_plan_item(word_id: i64, revision: i64, status: &str) -> serde_json::Value {
        serde_json::json!({
            "item_id": "item-1",
            "attempt_id": "attempt-1",
            "word_id": word_id,
            "lemma": "ephemeral",
            "card_kind": "meaning_recall",
            "activity": "meaning_recall",
            "reason": "overdue_review",
            "expected_revision": revision,
            "due": 1_700_000_000_000_i64,
            "estimated_ms": 30_000,
            "prompt": {
                "prompt_version": 1,
                "card_revision": revision,
                "focus_sense": null,
                "gloss": "temporary meaning",
                "part_of_speech": null,
                "accepted_forms": ["ephemeral"],
                "context": null,
                "provenance": "schedule"
            },
            "status": status,
            "card_snapshot": {
                "word_id": word_id,
                "lemma": "ephemeral",
                "card_kind": "meaning_recall",
                "revision": revision
            }
        })
    }

    fn review_session(word_id: i64, revision: i64, status: &str) -> LearningSessionPlan {
        LearningSessionPlan {
            session_id: "session-1".into(),
            policy_version: POLICY_VERSION.into(),
            timezone: "America/Winnipeg".into(),
            learning_day: "2026-09-04".into(),
            status: "active".into(),
            created_at: 1,
            updated_at: 1,
            items: serde_json::Value::Array(vec![review_plan_item(word_id, revision, status)]),
            due_total: 1,
            due_remaining: if status == "pending" { 1 } else { 0 },
            budget_task_count: 1,
            completed_budget_count: if status == "completed" { 1 } else { 0 },
            session_minutes: 10,
            daily_new_limit: 5,
        }
    }

    async fn start_review_session(conn: &Connection, word_id: i64, revision: i64, status: &str) {
        start_session_on_conn(conn, &review_session(word_id, revision, status))
            .await
            .unwrap();
    }

    async fn review_side_effect_counts(conn: &Connection) -> (i64, i64) {
        let mut rows = conn
            .query("SELECT COUNT(*) FROM srs_review_log", ())
            .await
            .unwrap();
        let logs = rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap();
        drop(rows);
        let mut rows = conn
            .query("SELECT COUNT(*) FROM practice_attempts", ())
            .await
            .unwrap();
        let attempts = rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap();
        (logs, attempts)
    }

    #[tokio::test]
    async fn empty_session_is_terminal() {
        let conn = setup().await;
        let session = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "empty".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(false),
            },
        )
        .await
        .unwrap();
        assert_eq!(session.status, "completed");
        assert!(
            resume_active_session_on_conn(&conn, None, "2026-09-04", 1_700_000_020_000)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn legacy_pending_item_with_old_prompt_revision_remains_gradable() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let mut session = review_session(word_id, 1, "pending");
        session.items[0]["prompt"]["card_revision"] = 0.into();
        start_session_on_conn(&conn, &session).await.unwrap();
        let resumed = resume_active_session_on_conn(&conn, None, "2026-09-04", 1_700_000_020_000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resumed.items[0]["prompt"]["card_revision"], 1);
        submit_review_on_conn(&conn, &review_input(word_id, "legacy", "legacy", 1))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn again_and_next_plan_use_updated_prompt_revision() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 0).await;
        start_review_session(&conn, word_id, 0, "pending").await;
        let mut first = review_input(word_id, "first", "first", 0);
        first.rating = "again".into();
        first.update.state = 1;
        first.update.due = first.reviewed_at + 60_000;
        submit_review_on_conn(&conn, &first).await.unwrap();

        let session = load_session_on_conn(&conn, "session-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.status, "active");
        let next = &session.items[1];
        assert_eq!(next["prompt"]["card_revision"], 1);
        let mut second = review_input(word_id, "second", "second", 1);
        second.item_id = next["item_id"].as_str().unwrap().into();
        second.attempt_id = next["attempt_id"].as_str().unwrap().into();
        second.reviewed_at = first.update.due;
        second.update.last_review = Some(second.reviewed_at);
        submit_review_on_conn(&conn, &second).await.unwrap();
        assert_eq!(
            load_session_on_conn(&conn, "session-1")
                .await
                .unwrap()
                .unwrap()
                .status,
            "completed"
        );

        let plan = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "next-plan".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: second.update.due,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-06".into()),
                form_recall_enabled: Some(false),
            },
        )
        .await
        .unwrap();
        let item = &plan.items[0];
        assert_eq!(item["prompt"]["card_revision"], 2);
        let mut third = review_input(word_id, "third", "third", 2);
        third.session_id = plan.session_id;
        third.item_id = item["item_id"].as_str().unwrap().into();
        third.attempt_id = item["attempt_id"].as_str().unwrap().into();
        third.reviewed_at = second.update.due;
        third.update.last_review = Some(third.reviewed_at);
        third.update.due = third.reviewed_at + 86_400_000;
        third.learning_day = Some("2026-09-06".into());
        submit_review_on_conn(&conn, &third).await.unwrap();
        assert_eq!(review_side_effect_counts(&conn).await, (3, 3));
    }

    #[tokio::test]
    async fn start_session_respects_form_recall_opt_in() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        seed_form_card(&conn, word_id, 1).await;

        let meaning_only = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "session-meaning-only".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(false),
            },
        )
        .await
        .unwrap();
        let meaning_items = meaning_only.items.as_array().unwrap();
        assert_eq!(meaning_items.len(), 1);
        assert_eq!(meaning_only.due_total, 1);
        assert_eq!(
            meaning_items[0]
                .get("card_kind")
                .and_then(|value| value.as_str()),
            Some("meaning_recall")
        );

        let with_form = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "session-with-form".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(true),
            },
        )
        .await
        .unwrap();
        let kinds: Vec<_> = with_form
            .items
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.get("card_kind").and_then(|value| value.as_str()))
            .collect();
        assert_eq!(kinds, vec!["form_recall", "meaning_recall"]);
        assert_eq!(with_form.due_total, 2);
    }

    #[tokio::test]
    async fn record_attempt_replays_same_operation_without_duplicate_rows() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let input = RecordPracticeAttemptInput {
            operation_id: "op-1".into(),
            input_fingerprint: "same".into(),
            session_id: None,
            item_id: None,
            attempt_id: "attempt-1".into(),
            word_id,
            card_kind: Some("meaning_recall".into()),
            activity: "story_mcq".into(),
            outcome: "incorrect".into(),
            assisted: true,
            revealed_before_answer: true,
            answer: Some("wrong".into()),
            feedback_source: None,
            feedback_json: None,
            occurred_at: 1_700_000_000_000,
            duration_ms: Some(500),
            material_id: None,
        };

        let first = record_practice_attempt_on_conn(&conn, &input)
            .await
            .unwrap();
        let second = record_practice_attempt_on_conn(&conn, &input)
            .await
            .unwrap();
        assert_eq!(first.status, "recorded");
        assert_eq!(second.status, "recorded");

        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM practice_attempts WHERE operation_id = 'op-1'",
                (),
            )
            .await
            .unwrap();
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn assisted_again_completes_item_without_scheduling() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        start_review_session(&conn, word_id, 1, "pending").await;
        record_session_item_event_on_conn(
            &conn,
            &SessionItemEventInput {
                operation_id: "reveal".into(),
                input_fingerprint: "reveal".into(),
                session_id: "session-1".into(),
                item_id: "item-1".into(),
                event: "reveal".into(),
                occurred_at: 1_700_000_020_000,
            },
        )
        .await
        .unwrap();
        let input = RecordPracticeAttemptInput {
            operation_id: "assisted-again-op".into(),
            input_fingerprint: "assisted-again".into(),
            session_id: Some("session-1".into()),
            item_id: Some("item-1".into()),
            attempt_id: "attempt-1".into(),
            word_id,
            card_kind: Some("meaning_recall".into()),
            activity: "meaning_recall".into(),
            outcome: "again".into(),
            assisted: true,
            revealed_before_answer: true,
            answer: None,
            feedback_source: Some("self".into()),
            feedback_json: None,
            occurred_at: 1_700_000_030_000,
            duration_ms: Some(500),
            material_id: None,
        };
        record_practice_attempt_on_conn(&conn, &input)
            .await
            .unwrap();
        let session = load_session_on_conn(&conn, "session-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.items[0]["status"], "completed");
        assert_eq!(review_side_effect_counts(&conn).await, (0, 1));
        assert_eq!(session.status, "completed");
        assert_eq!(session.due_remaining, 0);
        assert_eq!(session.completed_budget_count, 1);
    }

    #[tokio::test]
    async fn record_attempt_skip_marks_session_item_skipped() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        start_review_session(&conn, word_id, 1, "pending").await;
        let input = RecordPracticeAttemptInput {
            operation_id: "skip-attempt-op".into(),
            input_fingerprint: "skip-attempt".into(),
            session_id: Some("session-1".into()),
            item_id: Some("item-1".into()),
            attempt_id: "attempt-1".into(),
            word_id,
            card_kind: Some("meaning_recall".into()),
            activity: "meaning_recall".into(),
            outcome: "skipped".into(),
            assisted: false,
            revealed_before_answer: false,
            answer: None,
            feedback_source: Some("self".into()),
            feedback_json: None,
            occurred_at: 1_700_000_030_000,
            duration_ms: Some(500),
            material_id: None,
        };
        record_practice_attempt_on_conn(&conn, &input)
            .await
            .unwrap();
        let session = load_session_on_conn(&conn, "session-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.items[0]["status"], "skipped");
        assert_eq!(session.status, "completed");
        assert_eq!(session.due_remaining, 0);
        assert_eq!(session.completed_budget_count, 0);
    }

    #[tokio::test]
    async fn record_attempt_marks_session_item_done_and_updates_counters() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let context_item = serde_json::json!({
            "item_id": "context-item-1",
            "attempt_id": "attempt:session-1:context-item-1",
            "word_id": word_id,
            "lemma": "ephemeral",
            "card_kind": null,
            "activity": "context_cloze",
            "reason": "old_weak",
            "expected_revision": null,
            "due": 1_700_000_000_000_i64,
            "estimated_ms": 60_000,
            "prompt": { "mode": "context_cloze", "cloze_text": "____ appears here" },
            "status": "pending"
        });
        let mut session = review_session(word_id, 1, "pending");
        session.items = serde_json::Value::Array(vec![context_item]);
        session.due_total = 1;
        session.due_remaining = 1;
        start_session_on_conn(&conn, &session).await.unwrap();

        let input = RecordPracticeAttemptInput {
            operation_id: "context-attempt-op".into(),
            input_fingerprint: "context-attempt".into(),
            session_id: Some("session-1".into()),
            item_id: Some("context-item-1".into()),
            attempt_id: "attempt:session-1:context-item-1".into(),
            word_id,
            card_kind: None,
            activity: "context_cloze".into(),
            outcome: "correct".into(),
            assisted: false,
            revealed_before_answer: false,
            answer: Some("ephemeral".into()),
            feedback_source: Some("self".into()),
            feedback_json: None,
            occurred_at: 1_700_000_030_000,
            duration_ms: Some(2_000),
            material_id: None,
        };

        let first = record_practice_attempt_on_conn(&conn, &input)
            .await
            .unwrap();
        let replay = record_practice_attempt_on_conn(&conn, &input)
            .await
            .unwrap();
        assert_eq!(first.status, "recorded");
        assert_eq!(replay.status, "recorded");

        let session = load_session_on_conn(&conn, "session-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.items[0]["status"], "completed");
        assert_eq!(session.due_remaining, 0);
        assert_eq!(session.completed_budget_count, 1);
        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM practice_attempts WHERE attempt_id = ?1",
                turso::params![input.attempt_id],
            )
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn record_attempt_rejects_mismatched_session_item_without_side_effects() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        start_review_session(&conn, word_id, 1, "pending").await;
        let err = record_practice_attempt_on_conn(
            &conn,
            &RecordPracticeAttemptInput {
                operation_id: "bad-attempt-op".into(),
                input_fingerprint: "bad-attempt".into(),
                session_id: Some("session-1".into()),
                item_id: Some("item-1".into()),
                attempt_id: "wrong-attempt".into(),
                word_id,
                card_kind: Some("meaning_recall".into()),
                activity: "meaning_recall".into(),
                outcome: "skipped".into(),
                assisted: false,
                revealed_before_answer: false,
                answer: None,
                feedback_source: None,
                feedback_json: None,
                occurred_at: 1_700_000_030_000,
                duration_ms: None,
                material_id: None,
            },
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("does not match"), "unexpected error: {err}");
        assert_eq!(review_side_effect_counts(&conn).await, (0, 0));
        let session = load_session_on_conn(&conn, "session-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.items[0]["status"], "pending");
    }

    #[tokio::test]
    async fn start_session_uses_local_median_activity_duration_estimates() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        seed_form_card(&conn, word_id, 1).await;
        for (index, duration_ms) in [10_000_i64, 50_000, 90_000].into_iter().enumerate() {
            record_practice_attempt_on_conn(
                &conn,
                &RecordPracticeAttemptInput {
                    operation_id: format!("form-history-{index}"),
                    input_fingerprint: format!("form-history-{index}"),
                    session_id: None,
                    item_id: None,
                    attempt_id: format!("form-history-attempt-{index}"),
                    word_id,
                    card_kind: Some("form_recall".into()),
                    activity: "form_recall".into(),
                    outcome: "correct".into(),
                    assisted: false,
                    revealed_before_answer: false,
                    answer: None,
                    feedback_source: Some("self".into()),
                    feedback_json: None,
                    occurred_at: 1_700_000_000_000 + index as i64,
                    duration_ms: Some(duration_ms),
                    material_id: None,
                },
            )
            .await
            .unwrap();
        }
        let session = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "median-estimates".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(true),
            },
        )
        .await
        .unwrap();
        let form_item = session
            .items
            .as_array()
            .unwrap()
            .iter()
            .find(|item| {
                item.get("activity").and_then(|value| value.as_str()) == Some("form_recall")
            })
            .unwrap();
        assert_eq!(form_item["estimated_ms"], 50_000);
    }

    #[tokio::test]
    async fn again_review_does_not_append_next_item_after_duration_budget_is_spent() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let mut session = review_session(word_id, 1, "pending");
        session.session_minutes = 1;
        start_session_on_conn(&conn, &session).await.unwrap();
        let mut input = review_input(word_id, "again-budget-spent", "same", 1);
        input.rating = "again".into();
        input.duration_ms = Some(60_000);
        input.update = FullCardUpdate {
            state: 1,
            stability: 1.0,
            difficulty: 5.0,
            elapsed_days: 0,
            scheduled_days: 0,
            learning_steps: 1,
            reps: 2,
            lapses: 1,
            last_review: Some(input.reviewed_at),
            due: input.reviewed_at + 1_000,
        };

        submit_review_on_conn(&conn, &input).await.unwrap();
        let session = load_session_on_conn(&conn, "session-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.items.as_array().unwrap().len(), 1);
        assert_eq!(session.items[0]["status"], "completed");
    }

    #[tokio::test]
    async fn start_session_attempt_ids_are_unique_per_session() {
        let conn = setup().await;
        seed_card(&conn, 1).await;
        let first = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "attempt-session-a".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(false),
            },
        )
        .await
        .unwrap();
        let second = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "attempt-session-b".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(false),
            },
        )
        .await
        .unwrap();
        let first_attempt = first.items[0]["attempt_id"].as_str().unwrap();
        let second_attempt = second.items[0]["attempt_id"].as_str().unwrap();
        assert_ne!(first_attempt, second_attempt);
        assert!(first_attempt.contains("attempt-session-a"));
        assert!(second_attempt.contains("attempt-session-b"));
    }

    #[tokio::test]
    async fn operation_id_with_different_fingerprint_is_rejected() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let mut first = RecordPracticeAttemptInput {
            operation_id: "op-1".into(),
            input_fingerprint: "one".into(),
            session_id: None,
            item_id: None,
            attempt_id: "attempt-1".into(),
            word_id,
            card_kind: Some("meaning_recall".into()),
            activity: "story_mcq".into(),
            outcome: "incorrect".into(),
            assisted: true,
            revealed_before_answer: true,
            answer: None,
            feedback_source: None,
            feedback_json: None,
            occurred_at: 1_700_000_000_000,
            duration_ms: None,
            material_id: None,
        };
        record_practice_attempt_on_conn(&conn, &first)
            .await
            .unwrap();
        first.input_fingerprint = "two".into();
        let err = record_practice_attempt_on_conn(&conn, &first)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("different input"));
    }

    #[tokio::test]
    async fn start_session_routes_new_cards_through_daily_quota() {
        let conn = setup().await;
        for lemma in ["alpha", "bravo", "charlie"] {
            conn.execute(
                "INSERT INTO words (lemma) VALUES (?1)",
                turso::params![lemma],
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
            let word_id: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
            drop(rows);
            conn.execute(
                "INSERT INTO srs_schedule \
                   (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, \
                    scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, legacy_status) \
                 VALUES (?1, 'meaning_recall', 0, 0, 99.0, 9.0, 0, 0, 12, 2, NULL, 1699999999000, 4, 0, 'ts-fsrs@5.4.2', '{}', ?2)",
                turso::params![
                    word_id,
                    if lemma == "charlie" {
                        Some("needs_rebaseline")
                    } else {
                        None
                    }
                ],
            )
            .await
            .unwrap();
        }

        let session = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "session-new-quota".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(2),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(false),
            },
        )
        .await
        .unwrap();

        let items = session.items.as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(session.due_total, 0);
        assert!(items
            .iter()
            .all(|item| item.get("reason").and_then(|v| v.as_str()) == Some("new_target")));
    }

    #[tokio::test]
    async fn submit_review_applies_revision_log_attempt_and_session_item() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        start_review_session(&conn, word_id, 1, "pending").await;

        let out = submit_review_on_conn(&conn, &review_input(word_id, "op-1", "same", 1))
            .await
            .unwrap();
        assert_eq!(out.status, "applied");
        assert_eq!(out.new_revision, Some(2));

        let mut rows = conn
            .query(
                "SELECT revision, reps FROM srs_schedule WHERE word_id = ?1 AND card_kind = 'meaning_recall'",
                turso::params![word_id],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 2);
        assert_eq!(row.get::<i64>(1).unwrap(), 2);
        drop(rows);

        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM srs_review_log WHERE operation_id = 'op-1'",
                (),
            )
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            1
        );
        drop(rows);

        let session = resume_active_session_on_conn(
            &conn,
            Some("session-1"),
            "2026-09-04",
            1_700_000_020_000,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(session.items[0]["status"], "completed");
    }

    #[tokio::test]
    async fn submit_review_rebaselines_legacy_cards_into_new_epoch() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        conn.execute(
            "UPDATE srs_schedule SET legacy_status = 'needs_rebaseline', schedule_epoch = 4, reps = 19, lapses = 3 WHERE word_id = ?1",
            turso::params![word_id],
        )
        .await
        .unwrap();
        start_review_session(&conn, word_id, 1, "pending").await;

        submit_review_on_conn(&conn, &review_input(word_id, "op-rebaseline", "same", 1))
            .await
            .unwrap();

        let mut rows = conn
            .query(
                "SELECT schedule_epoch, legacy_status, reps FROM srs_schedule WHERE word_id = ?1",
                turso::params![word_id],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 5);
        assert!(nullable_string(&row, 1).unwrap().is_none());
        assert_eq!(row.get::<i64>(2).unwrap(), 2);
        drop(rows);

        let mut rows = conn
            .query(
                "SELECT schedule_epoch FROM srs_review_log WHERE operation_id = 'op-rebaseline'",
                (),
            )
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            5
        );
    }

    #[tokio::test]
    async fn submit_review_rejects_missing_meaning_prompt_without_side_effects() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        conn.execute(
            "UPDATE srs_schedule SET prompt_json = '{}' WHERE word_id = ?1 AND card_kind = 'meaning_recall'",
            turso::params![word_id],
        )
        .await
        .unwrap();
        let mut item = review_plan_item(word_id, 1, "pending");
        item["prompt"] = prompt_from_json("{}", "ephemeral", 1).unwrap();
        let mut session = review_session(word_id, 1, "pending");
        session.items = serde_json::Value::Array(vec![item]);
        start_session_on_conn(&conn, &session).await.unwrap();

        let err = submit_review_on_conn(&conn, &review_input(word_id, "missing-prompt", "same", 1))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("missing an answer cue"),
            "unexpected error: {err}"
        );
        assert_eq!(review_side_effect_counts(&conn).await, (0, 0));
    }

    #[tokio::test]
    async fn stale_revision_marks_losing_pending_item_without_extra_review_or_attempt() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let mut winner = review_session(word_id, 1, "pending");
        winner.session_id = "winner-session".into();
        winner.items = serde_json::Value::Array(vec![{
            let mut item = review_plan_item(word_id, 1, "pending");
            item["item_id"] = serde_json::Value::String("winner-item".into());
            item["attempt_id"] = serde_json::Value::String("winner-attempt".into());
            item
        }]);
        start_session_on_conn(&conn, &winner).await.unwrap();
        let mut loser = review_session(word_id, 1, "pending");
        loser.session_id = "loser-session".into();
        loser.items = serde_json::Value::Array(vec![{
            let mut item = review_plan_item(word_id, 1, "pending");
            item["item_id"] = serde_json::Value::String("loser-item".into());
            item["attempt_id"] = serde_json::Value::String("loser-attempt".into());
            item
        }]);
        start_session_on_conn(&conn, &loser).await.unwrap();

        let mut winner_input = review_input(word_id, "winner-op", "winner", 1);
        winner_input.session_id = "winner-session".into();
        winner_input.item_id = "winner-item".into();
        winner_input.attempt_id = "winner-attempt".into();
        submit_review_on_conn(&conn, &winner_input).await.unwrap();

        let mut loser_input = review_input(word_id, "loser-op", "loser", 1);
        loser_input.session_id = "loser-session".into();
        loser_input.item_id = "loser-item".into();
        loser_input.attempt_id = "loser-attempt".into();
        let out = submit_review_on_conn(&conn, &loser_input).await.unwrap();
        assert_eq!(out.status, "stale_revision");
        assert_eq!(out.new_revision, Some(2));

        let loser = load_session_on_conn(&conn, "loser-session")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loser.items[0]["status"], "stale_revision");
        assert_eq!(loser.due_remaining, 0);
        assert_eq!(review_side_effect_counts(&conn).await, (1, 1));
    }

    #[tokio::test]
    async fn stale_revision_completes_operation_without_writing_log_or_attempt() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 2).await;
        start_review_session(&conn, word_id, 1, "pending").await;
        let out = submit_review_on_conn(&conn, &review_input(word_id, "op-1", "same", 1))
            .await
            .unwrap();

        assert_eq!(out.status, "stale_revision");
        assert_eq!(out.new_revision, Some(2));
        let mut rows = conn
            .query("SELECT COUNT(*) FROM srs_review_log", ())
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            0
        );
        drop(rows);
        let mut rows = conn
            .query("SELECT COUNT(*) FROM practice_attempts", ())
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn submit_review_requires_pending_matching_unassisted_session_item() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let missing =
            submit_review_on_conn(&conn, &review_input(word_id, "missing-item", "same", 1))
                .await
                .unwrap_err()
                .to_string();
        assert!(missing.contains("session"));
        assert_eq!(review_side_effect_counts(&conn).await, (0, 0));

        start_review_session(&conn, word_id, 1, "completed").await;
        let completed =
            submit_review_on_conn(&conn, &review_input(word_id, "completed-item", "same", 1))
                .await
                .unwrap_err()
                .to_string();
        assert!(
            completed.contains("not pending"),
            "unexpected error: {completed}"
        );
        assert_eq!(review_side_effect_counts(&conn).await, (0, 0));
    }

    #[tokio::test]
    async fn submit_review_rejects_assisted_or_stale_prompt_before_srs_write() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let mut item = review_plan_item(word_id, 1, "pending");
        item["assisted"] = serde_json::Value::Bool(true);
        let mut session = review_session(word_id, 1, "pending");
        session.items = serde_json::Value::Array(vec![item]);
        start_session_on_conn(&conn, &session).await.unwrap();
        let assisted =
            submit_review_on_conn(&conn, &review_input(word_id, "assisted-item", "same", 1))
                .await
                .unwrap_err()
                .to_string();
        assert!(
            assisted.contains("not eligible"),
            "unexpected error: {assisted}"
        );
        assert_eq!(review_side_effect_counts(&conn).await, (0, 0));

        start_review_session(&conn, word_id, 1, "pending").await;
        conn.execute(
            "UPDATE srs_schedule SET prompt_json = ?1 WHERE word_id = ?2 AND card_kind = 'meaning_recall'",
            turso::params![serde_json::json!({"gloss":"changed"}).to_string(), word_id],
        )
        .await
        .unwrap();
        let stale_prompt =
            submit_review_on_conn(&conn, &review_input(word_id, "stale-prompt", "same", 1))
                .await
                .unwrap_err()
                .to_string();
        assert!(
            stale_prompt.contains("prompt is stale"),
            "unexpected error: {stale_prompt}"
        );
        assert_eq!(review_side_effect_counts(&conn).await, (0, 0));
    }

    #[tokio::test]
    async fn same_card_again_step_ignores_prior_same_card_reveal_quarantine() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let previous = serde_json::json!({
            "item_id": "previous-meaning-step",
            "attempt_id": "attempt:session-1:previous-meaning-step",
            "word_id": word_id,
            "lemma": "ephemeral",
            "card_kind": "meaning_recall",
            "activity": "meaning_recall",
            "reason": "due_learning",
            "expected_revision": 0,
            "due": 1_700_000_000_000_i64,
            "estimated_ms": 30_000,
            "prompt": {"card_revision": 0, "gloss": "temporary meaning", "accepted_forms": ["ephemeral"]},
            "status": "completed",
            "revealed_at": 1_700_000_000_100_i64,
            "card_snapshot": {"word_id": word_id, "lemma": "ephemeral", "card_kind": "meaning_recall", "revision": 0}
        });
        let mut current = review_plan_item(word_id, 1, "pending");
        current["item_id"] = serde_json::Value::String("next-meaning-step".into());
        current["attempt_id"] =
            serde_json::Value::String("attempt:session-1:next-meaning-step".into());
        let mut session = review_session(word_id, 1, "pending");
        session.items = serde_json::Value::Array(vec![previous, current.clone()]);
        start_session_on_conn(&conn, &session).await.unwrap();
        let mut input = review_input(word_id, "same-card-after-reveal", "same", 1);
        input.item_id = "next-meaning-step".into();
        input.attempt_id = "attempt:session-1:next-meaning-step".into();
        input.reviewed_at = 1_700_000_010_000;
        input.update.last_review = Some(input.reviewed_at);
        input.update.due = input.reviewed_at + 86_400_000;

        let out = submit_review_on_conn(&conn, &input).await.unwrap();
        assert_eq!(out.status, "applied");
    }

    #[tokio::test]
    async fn successful_fsrs_review_buries_pending_sibling_across_sessions() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        seed_form_card(&conn, word_id, 1).await;
        let first = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "sibling-bury-a".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(true),
            },
        )
        .await
        .unwrap();
        let second = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "sibling-bury-b".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(true),
            },
        )
        .await
        .unwrap();
        let meaning_item = first
            .items
            .as_array()
            .unwrap()
            .iter()
            .find(|item| {
                item.get("card_kind").and_then(|value| value.as_str()) == Some("meaning_recall")
            })
            .unwrap()
            .clone();
        let second_form = second
            .items
            .as_array()
            .unwrap()
            .iter()
            .find(|item| {
                item.get("card_kind").and_then(|value| value.as_str()) == Some("form_recall")
            })
            .unwrap()
            .clone();
        let mut input = review_input(word_id, "bury-winner", "winner", 1);
        input.session_id = first.session_id.clone();
        input.item_id = meaning_item["item_id"].as_str().unwrap().into();
        input.attempt_id = meaning_item["attempt_id"].as_str().unwrap().into();
        input.update.last_review = Some(input.reviewed_at);
        submit_review_on_conn(&conn, &input).await.unwrap();

        let second_reloaded = load_session_on_conn(&conn, &second.session_id)
            .await
            .unwrap()
            .unwrap();
        let reloaded_form = second_reloaded
            .items
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item.get("item_id") == second_form.get("item_id"))
            .unwrap();
        assert_eq!(reloaded_form["status"], "buried");
        assert_eq!(second_reloaded.due_remaining, 2);

        let mut too_soon = review_input(word_id, "buried-too-soon", "too-soon", 1);
        too_soon.session_id = second.session_id.clone();
        too_soon.item_id = second_form["item_id"].as_str().unwrap().into();
        too_soon.attempt_id = second_form["attempt_id"].as_str().unwrap().into();
        too_soon.card_kind = "form_recall".into();
        too_soon.activity = "form_recall".into();
        let err = submit_review_on_conn(&conn, &too_soon)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("buried") || err.contains("sibling"),
            "unexpected error: {err}"
        );

        let expires = input.reviewed_at + 30 * 60 * 1000;
        let before = resume_active_session_on_conn(
            &conn,
            Some(&second.session_id),
            &second.learning_day,
            expires - 1,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(before.items[0]["status"], "buried");
        let after = resume_active_session_on_conn(
            &conn,
            Some(&second.session_id),
            &second.learning_day,
            expires,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(after.items[0]["status"], "pending");
        assert!(after.items[0].get("buried_until").is_none());
        too_soon.reviewed_at = expires;
        too_soon.update.last_review = Some(expires);
        submit_review_on_conn(&conn, &too_soon).await.unwrap();

        let stale = resume_active_session_on_conn(
            &conn,
            Some(&first.session_id),
            &first.learning_day,
            expires,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(stale.items[0]["status"], "stale_revision");
        assert_eq!(stale.status, "completed");
        assert_eq!(stale.due_remaining, 0);
    }

    #[tokio::test]
    async fn successful_story_attempt_buries_learning_sibling_item() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        seed_form_card(&conn, word_id, 1).await;
        let session = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "story-bury-session".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(true),
            },
        )
        .await
        .unwrap();
        record_practice_attempt_on_conn(
            &conn,
            &RecordPracticeAttemptInput {
                operation_id: "story-bury-attempt".into(),
                input_fingerprint: "story-bury-attempt".into(),
                session_id: Some(session.session_id.clone()),
                item_id: Some("story-item".into()),
                attempt_id: "story-attempt".into(),
                word_id,
                card_kind: None,
                activity: "story_mcq".into(),
                outcome: "correct".into(),
                assisted: false,
                revealed_before_answer: false,
                answer: Some("ephemeral".into()),
                feedback_source: Some("self".into()),
                feedback_json: None,
                occurred_at: 1_700_000_010_000,
                duration_ms: Some(1_000),
                material_id: None,
            },
        )
        .await
        .unwrap();
        let session = load_session_on_conn(&conn, &session.session_id)
            .await
            .unwrap()
            .unwrap();
        assert!(session.items.as_array().unwrap().iter().all(|item| {
            item.get("word_id").and_then(|value| value.as_i64()) != Some(word_id)
                || item.get("status").and_then(|value| value.as_str()) == Some("buried")
        }));
    }

    #[tokio::test]
    async fn submit_review_rejects_recently_revealed_sibling_before_srs_write() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let sibling = serde_json::json!({
            "item_id": "sibling-form",
            "word_id": word_id,
            "card_kind": "form_recall",
            "status": "pending",
            "revealed_at": 1_700_000_000_001_i64
        });
        let mut session = review_session(word_id, 1, "pending");
        let mut items = session.items.as_array().unwrap().clone();
        items.push(sibling);
        session.items = serde_json::Value::Array(items);
        start_session_on_conn(&conn, &session).await.unwrap();
        let err = submit_review_on_conn(&conn, &review_input(word_id, "sibling-buried", "same", 1))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("sibling"), "unexpected error: {err}");
        assert_eq!(review_side_effect_counts(&conn).await, (0, 0));
    }

    #[tokio::test]
    async fn paused_sessions_reject_item_events_and_allow_idempotent_replay() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        start_review_session(&conn, word_id, 1, "pending").await;
        let event = |name: &str| SessionItemEventInput {
            operation_id: format!("event-{name}"),
            input_fingerprint: name.into(),
            session_id: "session-1".into(),
            item_id: "item-1".into(),
            event: name.into(),
            occurred_at: 1_700_000_020_000,
        };
        let send = async |name: &str| record_session_item_event_on_conn(&conn, &event(name)).await;
        send("pause").await.unwrap();
        send("pause").await.unwrap();
        for name in ["skip", "reveal"] {
            assert!(send(name).await.unwrap_err().to_string().contains("active"));
        }
        let session = send("resume").await.unwrap().session.unwrap();
        assert_eq!(session.items[0]["status"], "pending");
        assert!(session.items[0].get("assisted").is_none());
        send("reveal").await.unwrap();
        send("skip").await.unwrap();
        send("skip").await.unwrap();
        // Replaying a prior operation must not revive the finished session.
        send("resume").await.unwrap();
        assert_eq!(
            load_session_on_conn(&conn, "session-1")
                .await
                .unwrap()
                .unwrap()
                .status,
            "completed"
        );
    }

    #[tokio::test]
    async fn unpausing_restores_a_sibling_that_expired_while_paused() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let mut session = review_session(word_id, 1, "buried");
        session.status = "paused".into();
        session.items[0]["buried_until"] = 1_700_000_020_000_i64.into();
        start_session_on_conn(&conn, &session).await.unwrap();
        let resumed = record_session_item_event_on_conn(
            &conn,
            &SessionItemEventInput {
                operation_id: "resume-buried".into(),
                input_fingerprint: "resume".into(),
                session_id: session.session_id,
                item_id: "__session__".into(),
                event: "resume".into(),
                occurred_at: 1_700_000_020_000,
            },
        )
        .await
        .unwrap()
        .session
        .unwrap();
        assert_eq!(resumed.items[0]["status"], "pending");
    }

    #[tokio::test]
    async fn resume_session_returns_paused_session_without_starting_a_new_one() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        start_review_session(&conn, word_id, 1, "pending").await;
        record_session_item_event_on_conn(
            &conn,
            &SessionItemEventInput {
                operation_id: "pause-op".into(),
                input_fingerprint: "pause".into(),
                session_id: "session-1".into(),
                item_id: "__session__".into(),
                event: "pause".into(),
                occurred_at: 1_700_000_020_000,
            },
        )
        .await
        .unwrap();

        let explicit = resume_active_session_on_conn(
            &conn,
            Some("session-1"),
            "2026-09-04",
            1_700_000_020_000,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(explicit.session_id, "session-1");
        assert_eq!(explicit.status, "paused");
        assert_eq!(explicit.items.as_array().unwrap().len(), 1);

        let latest = resume_active_session_on_conn(&conn, None, "2026-09-04", 1_700_000_020_000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest.session_id, "session-1");
        assert_eq!(latest.status, "paused");
        for id in [None, Some("session-1")] {
            assert!(
                resume_active_session_on_conn(&conn, id, "2026-09-05", 1_700_000_020_000)
                    .await
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[tokio::test]
    async fn start_session_replays_same_input_and_rejects_changed_payload() {
        let conn = setup().await;
        let word_id = seed_card(&conn, 1).await;
        let input = StartLearningSessionInput {
            operation_id: "start-idempotent".into(),
            timezone: "America/Winnipeg".into(),
            now_ms: 1_700_000_000_000,
            session_minutes: Some(10),
            daily_new_limit: Some(5),
            learning_day: Some("2026-09-04".into()),
            form_recall_enabled: Some(false),
        };
        let first = start_learning_session_on_conn(&conn, &input).await.unwrap();
        let replay = start_learning_session_on_conn(&conn, &input).await.unwrap();
        assert_eq!(first.session_id, replay.session_id);
        assert_eq!(first.items, replay.items);

        let changed = StartLearningSessionInput {
            session_minutes: Some(5),
            ..input
        };
        let err = start_learning_session_on_conn(&conn, &changed)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("different input"), "unexpected error: {err}");

        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM learning_sessions WHERE session_id = 'start-idempotent'",
                (),
            )
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            1
        );
        let _ = word_id;
    }

    #[tokio::test]
    async fn start_session_interleaves_old_weak_context_cloze_with_time_budget() {
        let conn = setup().await;
        for index in 0..10 {
            seed_named_card(
                &conn,
                &format!("due{index}"),
                2,
                5.0,
                1_700_000_000_000,
                index + 1,
                Some(1_699_900_000_000),
            )
            .await;
        }
        for (index, lemma) in ["weakalpha", "weakbravo"].iter().enumerate() {
            let word_id = seed_named_card(
                &conn,
                lemma,
                2,
                1.0,
                1_700_900_000_000,
                20 + index as i64,
                Some(1_696_000_000_000),
            )
            .await;
            conn.execute(
                "INSERT INTO materials (title, created_at) VALUES (?1, ?2)",
                turso::params![
                    format!("material-{index}"),
                    1_699_000_000_000_i64 + index as i64
                ],
            )
            .await
            .unwrap();
            let mut rows = conn
                .query(
                    "SELECT id FROM materials WHERE title = ?1",
                    turso::params![format!("material-{index}")],
                )
                .await
                .unwrap();
            let material_id: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
            drop(rows);
            conn.execute(
                "INSERT INTO word_materials (word_id, material_id, sentence_preview) VALUES (?1, ?2, ?3)",
                turso::params![word_id, material_id, format!("A sentence hides {lemma} for context practice.")],
            )
            .await
            .unwrap();
        }

        let session = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "selector-old-weak-integrated".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(false),
            },
        )
        .await
        .unwrap();

        let items = session.items.as_array().unwrap();
        let old_weak: Vec<_> = items
            .iter()
            .filter(|item| item.get("reason").and_then(|value| value.as_str()) == Some("old_weak"))
            .collect();
        assert_eq!(old_weak.len(), 2);
        assert!(old_weak.iter().all(|item| {
            item.get("activity").and_then(|value| value.as_str()) == Some("context_cloze")
                && item.get("card_kind").is_some_and(|value| value.is_null())
                && item.get("estimated_ms").and_then(|value| value.as_i64()) == Some(60_000)
        }));
        let recall_count = items
            .iter()
            .filter(|item| {
                item.get("activity").and_then(|value| value.as_str()) == Some("meaning_recall")
            })
            .count();
        assert_eq!(recall_count, 10);
        let total_estimated_ms: i64 = items
            .iter()
            .filter_map(|item| item.get("estimated_ms").and_then(|value| value.as_i64()))
            .sum();
        assert!(total_estimated_ms <= 10 * 60_000);
        assert_eq!(session.budget_task_count, items.len() as i64);
    }

    #[tokio::test]
    async fn selector_excludes_known_names_and_orders_due_review_before_new() {
        let conn = setup().await;
        let due_word = seed_card(&conn, 1).await;
        conn.execute("INSERT INTO words (lemma) VALUES ('nameonly')", ())
            .await
            .unwrap();
        let mut rows = conn
            .query("SELECT id FROM words WHERE lemma = 'nameonly'", ())
            .await
            .unwrap();
        let name_word_id: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        drop(rows);
        conn.execute(
            "INSERT INTO known_names (name, source, created_at, updated_at) VALUES ('nameonly', 'test', 1, 1)",
            (),
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO srs_schedule                (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days,                 scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json)              VALUES (?1, 'meaning_recall', 2, 0, 1.0, 5.0, 0, 1, 1, 0, NULL, 1700000000000, 0, 0, 'ts-fsrs@5.4.2', '{}')",
            turso::params![name_word_id],
        )
        .await
        .unwrap();
        conn.execute("INSERT INTO words (lemma) VALUES ('newtarget')", ())
            .await
            .unwrap();
        let mut rows = conn
            .query("SELECT id FROM words WHERE lemma = 'newtarget'", ())
            .await
            .unwrap();
        let new_word_id: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        drop(rows);
        conn.execute(
            "INSERT INTO srs_schedule                (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days,                 scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json)              VALUES (?1, 'meaning_recall', 0, 0, 1.0, 5.0, 0, 0, 0, 0, NULL, 1699999999000, 0, 0, 'ts-fsrs@5.4.2', '{}')",
            turso::params![new_word_id],
        )
        .await
        .unwrap();

        let session = start_learning_session_on_conn(
            &conn,
            &StartLearningSessionInput {
                operation_id: "selector-order".into(),
                timezone: "America/Winnipeg".into(),
                now_ms: 1_700_000_000_000,
                session_minutes: Some(10),
                daily_new_limit: Some(5),
                learning_day: Some("2026-09-04".into()),
                form_recall_enabled: Some(false),
            },
        )
        .await
        .unwrap();
        let lemmas: Vec<_> = session
            .items
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.get("lemma").and_then(|value| value.as_str()))
            .collect();
        assert!(!lemmas.contains(&"nameonly"));
        assert_eq!(lemmas.first(), Some(&"ephemeral"));
        assert!(lemmas.contains(&"newtarget"));
        assert_eq!(session.due_total, 1);
        let _ = due_word;
    }
}
