//! Tauri IPC surface for the durable learning engine.
//!
//! The frontend computes FSRS previews with `ts-fsrs`; these commands own DB
//! persistence, operation replay, attempt logging, and revision-CAS outcomes.

use crate::db;

#[tauri::command]
pub async fn start_learning_session(
    input: db::learning::StartLearningSessionInput,
) -> Result<db::learning::LearningSessionPlan, String> {
    db::learning::start_learning_session(&input)
        .await
        .map_err(|e| format!("start_learning_session: {e}"))
}

#[tauri::command]
pub async fn add_learning_card(
    input: db::learning::AddLearningCardInput,
) -> Result<db::learning::AddLearningCardOutcome, String> {
    db::learning::add_learning_card(&input)
        .await
        .map_err(|e| format!("add_learning_card: {e}"))
}

#[tauri::command]
pub async fn capture_learning_target(
    input: CaptureLearningTargetInput,
) -> Result<db::learning::AddLearningCardOutcome, String> {
    let prompt = serde_json::json!({
        "prompt_version": 1,
        "card_revision": 0,
        "focus_sense": input.focus_sense,
        "gloss": input.prompt_snapshot.text,
        "part_of_speech": null,
        "accepted_forms": input.accepted_forms,
        "context": null,
        "provenance": input.dictionary_slug,
        "dictionary_name": input.dictionary_name,
        "entry_headword": input.entry_headword,
        "surface": input.surface,
        "snapshot": input.prompt_snapshot,
    });
    let add = db::learning::AddLearningCardInput {
        scheduler_version: input.scheduler_version,
        operation_id: input.operation_id,
        input_fingerprint: input.input_fingerprint,
        lemma: input.lemma,
        card_kind: Some("meaning_recall".into()),
        prompt,
        now_ms: input.now_ms,
    };
    db::learning::add_learning_card(&add)
        .await
        .map_err(|e| format!("capture_learning_target: {e}"))
}

#[tauri::command]
pub async fn resume_learning_session(
    input: ResumeLearningSessionInput,
) -> Result<Option<db::learning::LearningSessionPlan>, String> {
    if input.timezone.trim().is_empty() {
        return Err("resume_learning_session: timezone cannot be empty".into());
    }
    if input.now_ms <= 0 {
        return Err("resume_learning_session: invalid now_ms".into());
    }
    let conn = db::get_connection()
        .map_err(|e| format!("resume_learning_session: {e}"))?
        .lock()
        .await;
    db::learning::resume_active_session_on_conn(
        &conn,
        input.session_id.as_deref(),
        &input.learning_day,
        input.now_ms,
    )
    .await
    .map_err(|e| format!("resume_learning_session: {e}"))
}

#[tauri::command]
pub async fn record_session_item_event(
    input: db::learning::SessionItemEventInput,
) -> Result<db::learning::SessionItemEventOutcome, String> {
    db::learning::record_session_item_event(&input)
        .await
        .map_err(|e| format!("record_session_item_event: {e}"))
}

#[tauri::command]
pub async fn pause_learning_session(
    input: PauseLearningSessionInput,
) -> Result<db::learning::LearningSessionPlan, String> {
    let event = db::learning::SessionItemEventInput {
        operation_id: input.operation_id,
        input_fingerprint: input.input_fingerprint,
        session_id: input.session_id,
        item_id: "__session__".into(),
        event: "pause".into(),
        occurred_at: input.now_ms,
    };
    db::learning::record_session_item_event(&event)
        .await
        .map_err(|e| format!("pause_learning_session: {e}"))?
        .session
        .ok_or_else(|| "pause_learning_session: session not found".into())
}

#[tauri::command]
pub async fn submit_learning_review(
    input: db::learning::SubmitReviewInput,
) -> Result<db::learning::SubmitReviewOutcome, String> {
    let conn = db::get_connection()
        .map_err(|e| format!("submit_learning_review: {e}"))?
        .lock()
        .await;
    db::learning::submit_review_on_conn(&conn, &input)
        .await
        .map_err(|e| format!("submit_learning_review: {e}"))
}

#[tauri::command]
pub async fn record_practice_attempt(
    input: db::learning::RecordPracticeAttemptInput,
) -> Result<db::learning::RecordPracticeAttemptOutcome, String> {
    db::learning::record_practice_attempt(&input)
        .await
        .map_err(|e| format!("record_practice_attempt: {e}"))
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ResumeLearningSessionInput {
    pub learning_day: String,
    pub session_id: Option<String>,
    pub timezone: String,
    pub now_ms: i64,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PauseLearningSessionInput {
    pub operation_id: String,
    pub input_fingerprint: String,
    pub session_id: String,
    pub now_ms: i64,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CaptureLearningTargetInput {
    pub scheduler_version: Option<String>,
    pub operation_id: String,
    pub input_fingerprint: String,
    pub lemma: String,
    pub surface: String,
    pub focus_sense: String,
    pub accepted_forms: Vec<String>,
    pub dictionary_slug: Option<String>,
    pub dictionary_name: Option<String>,
    pub entry_headword: Option<String>,
    pub prompt_snapshot: CapturePromptSnapshot,
    pub now_ms: i64,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CapturePromptSnapshot {
    pub query: String,
    pub html: Option<String>,
    pub text: Option<String>,
}
