//! FSRS schedule + review-log helpers.
//!
//! Scheduling math stays in `ts-fsrs`; Rust persists the full card, validates
//! revision/operation contracts, and keeps familiarity labels separate from
//! memory evidence.

use serde::{Deserialize, Serialize};
use serde_json::json;
use turso::Connection;

use super::{get_connection, now_ms, DbResult};

pub const RATING_AGAIN: i64 = 1;
pub const DEFAULT_GRADUATION_REPS: i64 = 3;

const DEFAULT_SCHEDULER_VERSION: &str = "ts-fsrs";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    MeaningRecall,
    FormRecall,
}

impl CardKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MeaningRecall => "meaning_recall",
            Self::FormRecall => "form_recall",
        }
    }
}

impl Default for CardKind {
    fn default() -> Self {
        Self::MeaningRecall
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DueCard {
    pub word_id: i64,
    pub lemma: String,
    pub card_kind: CardKind,
    pub state: i64,
    pub learning_steps: i64,
    pub stability: f64,
    pub difficulty: f64,
    pub elapsed_days: i64,
    pub scheduled_days: i64,
    pub reps: i64,
    pub lapses: i64,
    pub last_review: Option<i64>,
    pub due: i64,
    pub revision: i64,
    pub schedule_epoch: i64,
    pub scheduler_version: String,
    pub params_json: String,
    pub prompt_json: String,
    pub enabled: bool,
    pub legacy_status: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SchedulingUpdate {
    #[serde(default)]
    pub state: i64,
    #[serde(default)]
    pub learning_steps: i64,
    pub stability: f64,
    pub difficulty: f64,
    pub elapsed_days: i64,
    pub scheduled_days: i64,
    #[serde(default)]
    pub reps: i64,
    #[serde(default)]
    pub lapses: i64,
    #[serde(default)]
    pub last_review: Option<i64>,
    pub due: i64,
    #[serde(default = "default_scheduler_version")]
    pub scheduler_version: String,
    #[serde(default = "default_json_object")]
    pub params_json: String,
    #[serde(default = "default_json_object")]
    pub prompt_json: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AddToSrsOutcome {
    pub word_id: i64,
    pub card_kind: CardKind,
    pub already_scheduled: bool,
    pub due: i64,
    pub revision: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyRatingOutcome {
    pub reps: i64,
    pub lapses: i64,
    pub due: i64,
    pub revision: i64,
    pub schedule_epoch: i64,
    pub graduated_to_known: bool,
    pub replayed: bool,
}

#[derive(Debug, Clone)]
struct ScheduleSnapshot {
    word_id: i64,
    card_kind: CardKind,
    state: i64,
    learning_steps: i64,
    stability: f64,
    difficulty: f64,
    elapsed_days: i64,
    scheduled_days: i64,
    reps: i64,
    lapses: i64,
    last_review: Option<i64>,
    due: i64,
    revision: i64,
    schedule_epoch: i64,
    scheduler_version: String,
    params_json: String,
    prompt_json: String,
    enabled: bool,
    legacy_status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ScheduleApplyInput<'a> {
    pub word_id: i64,
    pub card_kind: CardKind,
    pub rating: i64,
    pub update: &'a SchedulingUpdate,
    pub reviewed_at: i64,
    pub expected_revision: Option<i64>,
    pub operation_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptEditKind {
    AnswerCorrection,
    FocusSenseReplacement,
}

impl PromptEditKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::AnswerCorrection => "answer_correction",
            Self::FocusSenseReplacement => "focus_sense_replacement",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct UpdateLearningCardPromptInput {
    pub operation_id: String,
    pub input_fingerprint: String,
    pub lemma: String,
    pub card_kind: CardKind,
    pub expected_revision: i64,
    pub expected_schedule_epoch: i64,
    pub edit_kind: PromptEditKind,
    pub prompt: serde_json::Value,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct UpdateLearningCardPromptOutcome {
    pub revision: i64,
    pub schedule_epoch: i64,
    pub replayed: bool,
}

pub async fn add_to_srs_on_conn(
    conn: &Connection,
    lemma: &str,
    now: i64,
) -> DbResult<AddToSrsOutcome> {
    add_card_to_srs_on_conn(conn, lemma, CardKind::MeaningRecall, now).await
}

pub async fn add_card_to_srs_on_conn(
    conn: &Connection,
    lemma: &str,
    card_kind: CardKind,
    now: i64,
) -> DbResult<AddToSrsOutcome> {
    let lemma = lemma.trim();
    if lemma.is_empty() {
        return Err("add_to_srs: empty lemma".into());
    }

    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx: DbResult<AddToSrsOutcome> = async {
        conn.execute(
            "INSERT OR IGNORE INTO words \
               (lemma, state, state_source, created_at, updated_at, first_seen_at) \
             VALUES (?1, 'learning', 'srs', ?2, ?2, ?2)",
            turso::params![lemma, now],
        )
        .await?;

        let word_id = lookup_word_id(conn, lemma)
            .await?
            .ok_or_else(|| format!("add_to_srs: could not resolve word id for {lemma}"))?;

        let mut rows = conn
            .query(
                "SELECT due, revision FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
                turso::params![word_id, card_kind.as_str()],
            )
            .await?;
        if let Some(row) = rows.next().await? {
            return Ok(AddToSrsOutcome {
                word_id,
                card_kind,
                already_scheduled: true,
                due: row.get(0)?,
                revision: row.get(1)?,
            });
        }
        drop(rows);

        conn.execute(
            "INSERT INTO srs_schedule \
               (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, \
                scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, \
                scheduler_version, params_json, prompt_json, enabled, created_at, updated_at) \
             VALUES (?1, ?2, 0, 0, 0.0, 5.0, 0, 0, 0, 0, NULL, ?3, 0, 0, ?4, '{}', '{}', 1, ?3, ?3)",
            turso::params![word_id, card_kind.as_str(), now, DEFAULT_SCHEDULER_VERSION],
        )
        .await?;

        conn.execute(
            "UPDATE words \
                SET state = 'learning', state_source = 'srs', updated_at = ?1 \
              WHERE id = ?2 AND state = 'unknown'",
            turso::params![now, word_id],
        )
        .await?;

        Ok(AddToSrsOutcome {
            word_id,
            card_kind,
            already_scheduled: false,
            due: now,
            revision: 0,
        })
    }
    .await;

    commit_or_rollback(conn, tx).await
}

pub async fn add_to_srs(lemma: &str) -> DbResult<AddToSrsOutcome> {
    let conn = get_connection()?.lock().await;
    add_to_srs_on_conn(&conn, lemma, now_ms()).await
}

pub async fn is_in_srs_on_conn(conn: &Connection, lemma: &str) -> DbResult<bool> {
    let lemma = lemma.trim();
    if lemma.is_empty() {
        return Ok(false);
    }

    let mut rows = conn
        .query(
            "SELECT 1 \
               FROM srs_schedule s \
               JOIN words w ON w.id = s.word_id \
              WHERE w.lemma = ?1 COLLATE NOCASE \
                AND s.card_kind = 'meaning_recall' \
              LIMIT 1",
            turso::params![lemma],
        )
        .await?;
    Ok(rows.next().await?.is_some())
}

pub async fn is_in_srs(lemma: &str) -> DbResult<bool> {
    let conn = get_connection()?.lock().await;
    is_in_srs_on_conn(&conn, lemma).await
}

pub async fn list_due_on_conn(conn: &Connection, now: i64) -> DbResult<Vec<DueCard>> {
    let mut rows = conn
        .query(
            "SELECT s.word_id, w.lemma, s.card_kind, s.state, s.learning_steps, \
                    s.stability, s.difficulty, s.elapsed_days, s.scheduled_days, \
                    s.reps, s.lapses, s.last_review, s.due, s.revision, \
                    s.schedule_epoch, s.scheduler_version, s.params_json, s.prompt_json, \
                    s.enabled, s.legacy_status \
               FROM srs_schedule s \
               JOIN words w ON w.id = s.word_id \
              WHERE s.enabled = 1 AND s.due <= ?1 AND NOT EXISTS (SELECT 1 FROM known_names kn WHERE kn.name = w.lemma) \
              ORDER BY s.due ASC, s.word_id ASC, s.card_kind ASC",
            turso::params![now],
        )
        .await?;

    let mut out = Vec::new();
    while let Some(row) = rows.next().await? {
        out.push(DueCard {
            word_id: row.get(0)?,
            lemma: row.get(1)?,
            card_kind: parse_card_kind(row.get::<String>(2)?.as_str())?,
            state: row.get(3)?,
            learning_steps: row.get(4)?,
            stability: row.get(5)?,
            difficulty: row.get(6)?,
            elapsed_days: row.get(7)?,
            scheduled_days: row.get(8)?,
            reps: row.get(9)?,
            lapses: row.get(10)?,
            last_review: row.get(11)?,
            due: row.get(12)?,
            revision: row.get(13)?,
            schedule_epoch: row.get(14)?,
            scheduler_version: row.get(15)?,
            params_json: row.get(16)?,
            prompt_json: row.get(17)?,
            enabled: row.get::<i64>(18)? != 0,
            legacy_status: row.get(19)?,
        });
    }
    Ok(out)
}

pub async fn list_due(now: i64) -> DbResult<Vec<DueCard>> {
    let conn = get_connection()?.lock().await;
    list_due_on_conn(&conn, now).await
}

/// Library load includes all enabled directions, independent of a plan's
/// budget. New cards are a subset, including those awaiting rebaseline.
pub(super) async fn due_counts_on_conn(conn: &Connection, now: i64) -> DbResult<(i64, i64)> {
    let mut rows = conn.query(
        "SELECT COUNT(*), COUNT(CASE WHEN s.state = 0 OR s.legacy_status = 'needs_rebaseline' THEN 1 END)
          FROM srs_schedule s JOIN words w ON w.id = s.word_id
          WHERE s.enabled = 1 AND s.due <= ?1
            AND NOT EXISTS (SELECT 1 FROM known_names kn WHERE kn.name = w.lemma)",
        turso::params![now],
    ).await?;
    let row = rows.next().await?.ok_or("missing due card counts")?;
    Ok((row.get(0)?, row.get(1)?))
}

pub async fn count_due_on_conn(conn: &Connection, now: i64) -> DbResult<i64> {
    Ok(due_counts_on_conn(conn, now).await?.0)
}

pub async fn count_due(now: i64) -> DbResult<i64> {
    let conn = get_connection()?.lock().await;
    count_due_on_conn(&conn, now).await
}

pub async fn update_learning_card_prompt_on_conn(
    conn: &Connection,
    input: &UpdateLearningCardPromptInput,
) -> DbResult<UpdateLearningCardPromptOutcome> {
    validate_prompt_edit(input)?;
    let operation_fingerprint = prompt_edit_operation_fingerprint(input);

    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx: DbResult<UpdateLearningCardPromptOutcome> = async {
        if let Some(outcome) = replay_or_reject_prompt_operation(
            conn,
            &input.operation_id,
            &operation_fingerprint,
        )
        .await?
        {
            return Ok(outcome);
        }

        let word_id = lookup_word_id(conn, input.lemma.trim()).await?;
        let word_id = word_id.ok_or_else(|| {
            format!(
                "update_learning_card_prompt: word `{}` is not in the words table",
                input.lemma.trim()
            )
        })?;
        let before = read_schedule_snapshot(conn, word_id, input.card_kind).await?;
        if before.revision != input.expected_revision
            || before.schedule_epoch != input.expected_schedule_epoch
        {
            return Err(format!(
                "stale_revision: expected revision {} epoch {}, current revision {} epoch {}",
                input.expected_revision,
                input.expected_schedule_epoch,
                before.revision,
                before.schedule_epoch
            )
            .into());
        }

        let new_revision = before.revision + 1;
        let new_schedule_epoch = match input.edit_kind {
            PromptEditKind::AnswerCorrection => before.schedule_epoch,
            PromptEditKind::FocusSenseReplacement => before.schedule_epoch + 1,
        };
        let prompt_json = serde_json::to_string(&input.prompt)?;

        match input.edit_kind {
            PromptEditKind::AnswerCorrection => {
                conn.execute(
                    "UPDATE srs_schedule \
                        SET prompt_json = ?1, revision = ?2, updated_at = ?3 \
                      WHERE word_id = ?4 AND card_kind = ?5 AND revision = ?6 AND schedule_epoch = ?7",
                    turso::params![
                        prompt_json,
                        new_revision,
                        input.now_ms,
                        word_id,
                        input.card_kind.as_str(),
                        before.revision,
                        before.schedule_epoch,
                    ],
                )
                .await?;
            }
            PromptEditKind::FocusSenseReplacement => {
                conn.execute(
                    "UPDATE srs_schedule \
                        SET state = 0, learning_steps = 0, stability = 0.0, difficulty = 5.0, \
                            elapsed_days = 0, scheduled_days = 0, reps = 0, lapses = 0, \
                            last_review = NULL, revision = ?1, schedule_epoch = ?2, \
                            prompt_json = ?3, legacy_status = 'pending_new_epoch', updated_at = ?4 \
                      WHERE word_id = ?5 AND card_kind = ?6 AND revision = ?7 AND schedule_epoch = ?8",
                    turso::params![
                        new_revision,
                        new_schedule_epoch,
                        prompt_json,
                        input.now_ms,
                        word_id,
                        input.card_kind.as_str(),
                        before.revision,
                        before.schedule_epoch,
                    ],
                )
                .await?;
            }
        }

        let mut changed_rows = conn.query("SELECT changes()", ()).await?;
        let changed = changed_rows
            .next()
            .await?
            .map(|row| row.get::<i64>(0))
            .transpose()?
            .unwrap_or(0);
        drop(changed_rows);
        if changed != 1 {
            return Err("stale_revision: prompt changed during update".into());
        }

        let outcome = UpdateLearningCardPromptOutcome {
            revision: new_revision,
            schedule_epoch: new_schedule_epoch,
            replayed: false,
        };
        let after = read_schedule_snapshot(conn, word_id, input.card_kind).await?;
        let response_json = json!({
            "revision": outcome.revision,
            "schedule_epoch": outcome.schedule_epoch,
            "replayed": false,
            "before_json": snapshot_json(&before),
            "after_json": snapshot_json(&after),
            "edit_kind": input.edit_kind.as_str(),
        })
        .to_string();
        conn.execute(
            "INSERT INTO learning_operations \
             (operation_id, kind, input_fingerprint, status, response_json, created_at, updated_at) \
             VALUES (?1, 'update_learning_card_prompt', ?2, 'completed', ?3, ?4, ?4)",
            turso::params![
                input.operation_id.as_str(),
                operation_fingerprint.as_str(),
                response_json,
                input.now_ms,
            ],
        )
        .await?;
        Ok(outcome)
    }
    .await;

    commit_or_rollback(conn, tx).await
}

pub async fn update_learning_card_prompt(
    input: &UpdateLearningCardPromptInput,
) -> DbResult<UpdateLearningCardPromptOutcome> {
    let conn = get_connection()?.lock().await;
    update_learning_card_prompt_on_conn(&conn, input).await
}

pub async fn apply_rating_on_conn(
    conn: &Connection,
    lemma: &str,
    rating: i64,
    update: &SchedulingUpdate,
    reviewed_at: i64,
    _graduation_reps: i64,
) -> DbResult<ApplyRatingOutcome> {
    apply_rating_with_operation_on_conn(
        conn,
        lemma,
        CardKind::MeaningRecall,
        rating,
        update,
        reviewed_at,
        None,
        "",
        "",
    )
    .await
}

pub async fn apply_rating_with_operation_on_conn(
    conn: &Connection,
    lemma: &str,
    card_kind: CardKind,
    rating: i64,
    update: &SchedulingUpdate,
    reviewed_at: i64,
    expected_revision: Option<i64>,
    operation_id: &str,
    input_fingerprint: &str,
) -> DbResult<ApplyRatingOutcome> {
    let lemma = lemma.trim();
    if lemma.is_empty() {
        return Err("apply_rating: empty lemma".into());
    }
    validate_rating(rating)?;
    validate_update(update, reviewed_at)?;

    conn.execute("BEGIN IMMEDIATE;", ()).await?;
    let tx: DbResult<ApplyRatingOutcome> = async {
        let word_id = lookup_word_id(conn, lemma)
            .await?
            .ok_or_else(|| format!("apply_rating: word `{lemma}` is not in the words table"))?;

        if !operation_id.is_empty() {
            if let Some(outcome) =
                replay_or_reject_operation(conn, operation_id, input_fingerprint).await?
            {
                return Ok(outcome);
            }
        }

        let outcome = apply_schedule_update_in_transaction(
            conn,
            ScheduleApplyInput {
                word_id,
                card_kind,
                rating,
                update,
                reviewed_at,
                expected_revision,
                operation_id: (!operation_id.is_empty()).then_some(operation_id),
            },
        )
        .await?;

        if !operation_id.is_empty() {
            let response_json = serde_json::to_string(&outcome)?;
            conn.execute(
                "INSERT INTO learning_operations \
                 (operation_id, kind, input_fingerprint, status, response_json, created_at, updated_at) \
                 VALUES (?1, 'srs_rating', ?2, 'completed', ?3, ?4, ?4)",
                turso::params![operation_id, input_fingerprint, response_json, reviewed_at],
            )
            .await?;
        }

        Ok(outcome)
    }
    .await;

    commit_or_rollback(conn, tx).await
}

pub async fn apply_rating(
    lemma: &str,
    rating: i64,
    update: &SchedulingUpdate,
    reviewed_at: i64,
    graduation_reps: i64,
) -> DbResult<ApplyRatingOutcome> {
    let conn = get_connection()?.lock().await;
    apply_rating_on_conn(&conn, lemma, rating, update, reviewed_at, graduation_reps).await
}

/// Low-level in-transaction helper for B/D. The caller must already own the
/// transaction; this function does not issue BEGIN/COMMIT.
pub async fn apply_schedule_update_in_transaction(
    conn: &Connection,
    input: ScheduleApplyInput<'_>,
) -> DbResult<ApplyRatingOutcome> {
    validate_rating(input.rating)?;
    validate_update(input.update, input.reviewed_at)?;

    let before = read_schedule_snapshot(conn, input.word_id, input.card_kind).await?;
    if let Some(expected) = input.expected_revision {
        if before.revision != expected {
            return Err(format!(
                "stale_revision: expected {expected}, current {}",
                before.revision
            )
            .into());
        }
    }

    let new_revision = before.revision + 1;
    let new_schedule_epoch = if before.legacy_status.as_deref() == Some("needs_rebaseline") {
        before.schedule_epoch + 1
    } else {
        before.schedule_epoch
    };
    conn.execute(
        "UPDATE srs_schedule \
            SET state = ?1, learning_steps = ?2, stability = ?3, difficulty = ?4, \
                elapsed_days = ?5, scheduled_days = ?6, reps = ?7, lapses = ?8, \
                last_review = ?9, due = ?10, revision = ?11, schedule_epoch = ?12, \
                scheduler_version = ?13, params_json = ?14, prompt_json = ?15, \
                legacy_status = NULL, updated_at = ?16 \
          WHERE word_id = ?17 AND card_kind = ?18 AND revision = ?19",
        turso::params![
            input.update.state,
            input.update.learning_steps,
            input.update.stability,
            input.update.difficulty,
            input.update.elapsed_days,
            input.update.scheduled_days,
            input.update.reps,
            input.update.lapses,
            input.update.last_review,
            input.update.due,
            new_revision,
            new_schedule_epoch,
            input.update.scheduler_version.as_str(),
            input.update.params_json.as_str(),
            input.update.prompt_json.as_str(),
            input.reviewed_at,
            input.word_id,
            input.card_kind.as_str(),
            before.revision,
        ],
    )
    .await?;

    let mut changed_rows = conn.query("SELECT changes()", ()).await?;
    let changed = changed_rows
        .next()
        .await?
        .map(|row| row.get::<i64>(0))
        .transpose()?
        .unwrap_or(0);
    drop(changed_rows);
    if changed != 1 {
        return Err("stale_revision: schedule changed during update".into());
    }

    let after_json = json!({
        "state": input.update.state,
        "learning_steps": input.update.learning_steps,
        "stability": input.update.stability,
        "difficulty": input.update.difficulty,
        "elapsed_days": input.update.elapsed_days,
        "scheduled_days": input.update.scheduled_days,
        "reps": input.update.reps,
        "lapses": input.update.lapses,
        "last_review": input.update.last_review,
        "due": input.update.due,
        "revision": new_revision,
        "schedule_epoch": new_schedule_epoch,
        "scheduler_version": input.update.scheduler_version,
        "params_json": input.update.params_json,
        "prompt_json": input.update.prompt_json,
    });

    conn.execute(
        "INSERT INTO srs_review_log \
           (word_id, card_kind, schedule_epoch, operation_id, rating, reviewed_at, \
            prev_stability, new_stability, before_json, after_json, params_json, scheduler_version) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        turso::params![
            input.word_id,
            input.card_kind.as_str(),
            new_schedule_epoch,
            input.operation_id,
            input.rating,
            input.reviewed_at,
            before.stability,
            input.update.stability,
            snapshot_json(&before).to_string(),
            after_json.to_string(),
            input.update.params_json.as_str(),
            input.update.scheduler_version.as_str(),
        ],
    )
    .await?;

    Ok(ApplyRatingOutcome {
        reps: input.update.reps,
        lapses: input.update.lapses,
        due: input.update.due,
        revision: new_revision,
        schedule_epoch: new_schedule_epoch,
        graduated_to_known: false,
        replayed: false,
    })
}

async fn replay_or_reject_prompt_operation(
    conn: &Connection,
    operation_id: &str,
    operation_fingerprint: &str,
) -> DbResult<Option<UpdateLearningCardPromptOutcome>> {
    let mut rows = conn
        .query(
            "SELECT input_fingerprint, status, response_json FROM learning_operations \
              WHERE operation_id = ?1",
            turso::params![operation_id],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Ok(None);
    };
    let existing_fingerprint: String = row.get(0)?;
    if existing_fingerprint != operation_fingerprint {
        return Err(format!("operation_id reused with different input: {operation_id}").into());
    }
    let status: String = row.get(1)?;
    if status != "completed" {
        return Err(format!("operation {operation_id} is {status}").into());
    }
    let response_json: String = row.get(2)?;
    let mut outcome: UpdateLearningCardPromptOutcome = serde_json::from_str(&response_json)?;
    outcome.replayed = true;
    Ok(Some(outcome))
}

fn validate_prompt_edit(input: &UpdateLearningCardPromptInput) -> DbResult<()> {
    if input.operation_id.trim().is_empty() {
        return Err("update_learning_card_prompt: operation_id is required".into());
    }
    if input.input_fingerprint.trim().is_empty() {
        return Err("update_learning_card_prompt: input_fingerprint is required".into());
    }
    if input.lemma.trim().is_empty() {
        return Err("update_learning_card_prompt: lemma is required".into());
    }
    if input.expected_revision < 0 || input.expected_schedule_epoch < 0 {
        return Err("update_learning_card_prompt: invalid expected revision or epoch".into());
    }
    if input.now_ms <= 0 {
        return Err("update_learning_card_prompt: invalid now_ms".into());
    }
    if !input.prompt.is_object() {
        return Err("update_learning_card_prompt: prompt must be a JSON object".into());
    }
    Ok(())
}

fn prompt_edit_operation_fingerprint(input: &UpdateLearningCardPromptInput) -> String {
    json!({
        "caller_fingerprint": input.input_fingerprint,
        "lemma": input.lemma.trim(),
        "card_kind": input.card_kind.as_str(),
        "expected_revision": input.expected_revision,
        "expected_schedule_epoch": input.expected_schedule_epoch,
        "edit_kind": input.edit_kind.as_str(),
        "prompt": input.prompt,
        "now_ms": input.now_ms,
    })
    .to_string()
}

async fn replay_or_reject_operation(
    conn: &Connection,
    operation_id: &str,
    input_fingerprint: &str,
) -> DbResult<Option<ApplyRatingOutcome>> {
    let mut rows = conn
        .query(
            "SELECT input_fingerprint, status, response_json FROM learning_operations \
              WHERE operation_id = ?1",
            turso::params![operation_id],
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Ok(None);
    };
    let existing_fingerprint: String = row.get(0)?;
    if existing_fingerprint != input_fingerprint {
        return Err(format!("operation_id reused with different input: {operation_id}").into());
    }
    let status: String = row.get(1)?;
    if status != "completed" {
        return Err(format!("operation {operation_id} is {status}").into());
    }
    let response_json: String = row.get(2)?;
    let mut outcome: ApplyRatingOutcome = serde_json::from_str(&response_json)?;
    outcome.replayed = true;
    Ok(Some(outcome))
}

async fn read_schedule_snapshot(
    conn: &Connection,
    word_id: i64,
    card_kind: CardKind,
) -> DbResult<ScheduleSnapshot> {
    let mut rows = conn
        .query(
            "SELECT word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, \
                    scheduled_days, reps, lapses, last_review, due, revision, schedule_epoch, \
                    scheduler_version, params_json, prompt_json, enabled, legacy_status \
               FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
            turso::params![word_id, card_kind.as_str()],
        )
        .await?;
    if let Some(row) = rows.next().await? {
        Ok(ScheduleSnapshot {
            word_id: row.get(0)?,
            card_kind: parse_card_kind(row.get::<String>(1)?.as_str())?,
            state: row.get(2)?,
            learning_steps: row.get(3)?,
            stability: row.get(4)?,
            difficulty: row.get(5)?,
            elapsed_days: row.get(6)?,
            scheduled_days: row.get(7)?,
            reps: row.get(8)?,
            lapses: row.get(9)?,
            last_review: row.get(10)?,
            due: row.get(11)?,
            revision: row.get(12)?,
            schedule_epoch: row.get(13)?,
            scheduler_version: row.get(14)?,
            params_json: row.get(15)?,
            prompt_json: row.get(16)?,
            enabled: row.get::<i64>(17)? != 0,
            legacy_status: row.get(18)?,
        })
    } else {
        Err("apply_rating: card is not scheduled".into())
    }
}

async fn lookup_word_id(conn: &Connection, lemma: &str) -> DbResult<Option<i64>> {
    let mut rows = conn
        .query(
            "SELECT id FROM words WHERE lemma = ?1 COLLATE NOCASE",
            turso::params![lemma],
        )
        .await?;
    Ok(rows
        .next()
        .await?
        .map(|row| row.get::<i64>(0))
        .transpose()?)
}

fn validate_rating(rating: i64) -> DbResult<()> {
    if !(RATING_AGAIN..=4).contains(&rating) {
        return Err(format!("apply_rating: rating out of range (got {rating})").into());
    }
    Ok(())
}

fn validate_update(update: &SchedulingUpdate, reviewed_at: i64) -> DbResult<()> {
    if !update.stability.is_finite() || !update.difficulty.is_finite() {
        return Err("apply_rating: stability/difficulty must be finite".into());
    }
    if update.state < 0 || update.learning_steps < 0 {
        return Err("apply_rating: card state fields cannot be negative".into());
    }
    if update.elapsed_days < 0 || update.scheduled_days < 0 {
        return Err("apply_rating: day counts cannot be negative".into());
    }
    if update.reps < 0 || update.lapses < 0 {
        return Err("apply_rating: reps/lapses cannot be negative".into());
    }
    if update.due < reviewed_at {
        return Err("apply_rating: due cannot be before reviewed_at".into());
    }
    if let Some(last_review) = update.last_review {
        if last_review != reviewed_at {
            return Err("apply_rating: last_review must match reviewed_at".into());
        }
    }
    parse_json_object("params_json", &update.params_json)?;
    parse_json_object("prompt_json", &update.prompt_json)?;
    if update.scheduler_version.trim().is_empty() {
        return Err("apply_rating: scheduler_version is required".into());
    }
    Ok(())
}

fn parse_json_object(name: &str, raw: &str) -> DbResult<()> {
    let value: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| format!("apply_rating: {name} must be valid JSON: {e}"))?;
    if !value.is_object() {
        return Err(format!("apply_rating: {name} must be a JSON object").into());
    }
    Ok(())
}

fn parse_card_kind(raw: &str) -> DbResult<CardKind> {
    match raw {
        "meaning_recall" => Ok(CardKind::MeaningRecall),
        "form_recall" => Ok(CardKind::FormRecall),
        _ => Err(format!("invalid card_kind: {raw}").into()),
    }
}

fn snapshot_json(snapshot: &ScheduleSnapshot) -> serde_json::Value {
    json!({
        "word_id": snapshot.word_id,
        "card_kind": snapshot.card_kind,
        "state": snapshot.state,
        "learning_steps": snapshot.learning_steps,
        "stability": snapshot.stability,
        "difficulty": snapshot.difficulty,
        "elapsed_days": snapshot.elapsed_days,
        "scheduled_days": snapshot.scheduled_days,
        "reps": snapshot.reps,
        "lapses": snapshot.lapses,
        "last_review": snapshot.last_review,
        "due": snapshot.due,
        "revision": snapshot.revision,
        "schedule_epoch": snapshot.schedule_epoch,
        "scheduler_version": snapshot.scheduler_version,
        "params_json": snapshot.params_json,
        "prompt_json": snapshot.prompt_json,
        "enabled": snapshot.enabled,
        "legacy_status": snapshot.legacy_status,
    })
}

async fn commit_or_rollback<T>(conn: &Connection, result: DbResult<T>) -> DbResult<T> {
    match result {
        Ok(v) => {
            conn.execute("COMMIT;", ()).await?;
            Ok(v)
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK;", ()).await;
            Err(e)
        }
    }
}

fn default_scheduler_version() -> String {
    DEFAULT_SCHEDULER_VERSION.to_string()
}

fn default_json_object() -> String {
    "{}".to_string()
}
