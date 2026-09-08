//! Negative acceptance tests for server-side learning validation.
//!
//! These use real file-backed Turso databases and only public `db::learning`
//! helpers. They intentionally assert no partial schedule/log/attempt/session
//! side effects on invalid review submissions.

use tempfile::TempDir;
use turso::{Builder, Connection};
use wordbrain_lib::db::{
    learning::{
        record_practice_attempt_on_conn, record_session_item_event_on_conn,
        start_learning_session_on_conn, submit_review_on_conn, FullCardUpdate,
        RecordPracticeAttemptInput, SessionItemEventInput, StartLearningSessionInput,
        SubmitReviewInput,
    },
    schema,
};

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;

#[derive(Debug, Clone)]
struct Counts {
    revision: i64,
    review_logs: i64,
    attempts: i64,
    operations: i64,
    plan_json: String,
}

async fn open(path: &std::path::Path) -> Connection {
    let db = Builder::new_local(path.to_str().expect("utf8 db path"))
        .build()
        .await
        .expect("build turso db");
    let conn = db.connect().expect("connect turso db");
    conn.execute("PRAGMA foreign_keys = ON;", ()).await.unwrap();
    conn
}

async fn setup() -> (TempDir, Connection) {
    let dir = TempDir::new().expect("tempdir");
    let conn = open(&dir.path().join("learning-validation.db")).await;
    schema::apply(&conn).await.expect("apply schema");
    (dir, conn)
}

async fn seed_card(conn: &Connection, id: i64, lemma: &str, card_kind: &str, due: i64) {
    conn.execute(
        "INSERT INTO words (id, lemma, state, state_source, created_at, updated_at, first_seen_at) \
         VALUES (?1, ?2, 'learning', 'test', ?3, ?3, ?3)",
        turso::params![id, lemma, NOW - 60 * DAY],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO srs_schedule \
           (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, scheduled_days, \
            reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, \
            prompt_json, enabled, created_at, updated_at) \
         VALUES (?1, ?2, 2, 0, 1.0, 5.0, 0, 1, 1, 0, NULL, ?3, 0, 0, \
            'ts-fsrs@5.4.2', '{}', ?4, 1, ?5, ?5)",
        turso::params![
            id,
            card_kind,
            due,
            serde_json::json!({"card_revision": 0, "gloss": lemma, "accepted_forms": [lemma]}).to_string(),
            NOW - 60 * DAY,
        ],
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn schema_apply_backfills_learning_session_aggregates_on_internal_v2_table() {
    let dir = TempDir::new().expect("tempdir");
    let conn = open(&dir.path().join("old-internal-v2.db")).await;
    conn.execute_batch(
        "
        CREATE TABLE learning_sessions (
          session_id     TEXT PRIMARY KEY,
          policy_version TEXT NOT NULL,
          timezone       TEXT NOT NULL,
          learning_day   TEXT,
          plan_json      TEXT NOT NULL,
          status         TEXT NOT NULL DEFAULT 'active',
          created_at     INTEGER NOT NULL,
          updated_at     INTEGER NOT NULL
        );
        ",
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO learning_sessions
          (session_id, policy_version, timezone, learning_day, plan_json, status, created_at, updated_at)
         VALUES
          ('legacy-session', 'wordbrain-memory-v1', 'America/Winnipeg', '2027-01-15', '[]', 'active', ?1, ?1)",
        turso::params![NOW],
    )
    .await
    .unwrap();

    schema::apply(&conn).await.expect("apply canonical schema");

    let mut rows = conn
        .query(
            "SELECT due_total, due_remaining, budget_task_count, completed_budget_count, session_minutes, daily_new_limit
               FROM learning_sessions WHERE session_id = 'legacy-session'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 0);
    assert_eq!(row.get::<i64>(1).unwrap(), 0);
    assert_eq!(row.get::<i64>(2).unwrap(), 0);
    assert_eq!(row.get::<i64>(3).unwrap(), 0);
    assert_eq!(row.get::<i64>(4).unwrap(), 10);
    assert_eq!(row.get::<i64>(5).unwrap(), 5);
}

fn start_input(id: &str, form_recall_enabled: bool) -> StartLearningSessionInput {
    StartLearningSessionInput {
        operation_id: id.into(),
        timezone: "America/Winnipeg".into(),
        now_ms: NOW,
        session_minutes: Some(10),
        daily_new_limit: Some(5),
        learning_day: Some("2027-01-15".into()),
        form_recall_enabled: Some(form_recall_enabled),
    }
}

fn item(session: &serde_json::Value, index: usize) -> serde_json::Value {
    session.as_array().unwrap()[index].clone()
}

async fn start_session(
    conn: &Connection,
    id: &str,
    form_recall_enabled: bool,
) -> wordbrain_lib::db::learning::LearningSessionPlan {
    start_learning_session_on_conn(conn, &start_input(id, form_recall_enabled))
        .await
        .unwrap()
}

fn review_input(
    op: &str,
    session_id: &str,
    item: &serde_json::Value,
    rating: &str,
) -> SubmitReviewInput {
    SubmitReviewInput {
        operation_id: op.into(),
        input_fingerprint: format!("fp-{op}"),
        session_id: session_id.into(),
        item_id: item["item_id"].as_str().unwrap().into(),
        attempt_id: item["attempt_id"].as_str().unwrap().into(),
        word_id: item["word_id"].as_i64().unwrap(),
        card_kind: item["card_kind"].as_str().unwrap().into(),
        activity: item["activity"].as_str().unwrap().into(),
        rating: rating.into(),
        expected_revision: item["expected_revision"].as_i64().unwrap(),
        update: FullCardUpdate {
            state: if rating == "again" { 1 } else { 2 },
            stability: if rating == "again" { 0.4 } else { 2.0 },
            difficulty: 5.0,
            elapsed_days: 0,
            scheduled_days: if rating == "again" { 0 } else { 1 },
            learning_steps: if rating == "again" { 1 } else { 0 },
            reps: 2,
            lapses: if rating == "again" { 1 } else { 0 },
            last_review: Some(NOW + 1_000),
            due: if rating == "again" {
                NOW + 2_000
            } else {
                NOW + DAY
            },
        },
        reviewed_at: NOW + 1_000,
        scheduler_version: "ts-fsrs@5.4.2".into(),
        params_json: "{}".into(),
        timezone: Some("America/Winnipeg".into()),
        learning_day: Some("2027-01-15".into()),
        duration_ms: Some(1_000),
        answer: Some("answer".into()),
    }
}

async fn counts(conn: &Connection, word_id: i64, session_id: &str) -> Counts {
    let mut rows = conn
        .query(
            "SELECT revision FROM srs_schedule WHERE word_id = ?1 AND card_kind = 'meaning_recall'",
            turso::params![word_id],
        )
        .await
        .unwrap();
    let revision = rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap();
    drop(rows);

    let scalar = |sql: &'static str| async move {
        let mut rows = conn.query(sql, ()).await.unwrap();
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap()
    };
    let review_logs = scalar("SELECT COUNT(*) FROM srs_review_log").await;
    let attempts = scalar("SELECT COUNT(*) FROM practice_attempts").await;
    let operations = scalar("SELECT COUNT(*) FROM learning_operations").await;
    let mut rows = conn
        .query(
            "SELECT plan_json FROM learning_sessions WHERE session_id = ?1",
            turso::params![session_id],
        )
        .await
        .unwrap();
    let plan_json = rows
        .next()
        .await
        .unwrap()
        .map(|row| row.get::<String>(0).unwrap())
        .unwrap_or_default();
    Counts {
        revision,
        review_logs,
        attempts,
        operations,
        plan_json,
    }
}

async fn assert_no_side_effects(
    conn: &Connection,
    word_id: i64,
    session_id: &str,
    before: &Counts,
) {
    let after = counts(conn, word_id, session_id).await;
    assert_eq!(after.revision, before.revision, "schedule revision changed");
    assert_eq!(
        after.review_logs, before.review_logs,
        "review log was written"
    );
    assert_eq!(after.attempts, before.attempts, "attempt was written");
    assert_eq!(
        after.operations, before.operations,
        "operation was written/completed"
    );
    assert_eq!(after.plan_json, before.plan_json, "session plan mutated");
}

#[tokio::test]
async fn submit_review_rejects_missing_or_wrong_session_and_item_without_side_effects() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, 1, "alpha", "meaning_recall", NOW).await;
    let session = start_session(&conn, "session-missing", false).await;
    let due_item = item(&session.items, 0);
    let before = counts(&conn, 1, &session.session_id).await;

    let mut missing = review_input("missing-session", "missing-session", &due_item, "good");
    let err = submit_review_on_conn(&conn, &missing)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("session") || err.contains("item"),
        "unexpected error: {err}"
    );
    assert_no_side_effects(&conn, 1, &session.session_id, &before).await;

    missing.session_id = session.session_id.clone();
    missing.item_id = "missing-item".into();
    missing.operation_id = "missing-item".into();
    missing.input_fingerprint = "fp-missing-item".into();
    let err = submit_review_on_conn(&conn, &missing)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("item"), "unexpected error: {err}");
    assert_no_side_effects(&conn, 1, &session.session_id, &before).await;
}

#[tokio::test]
async fn submit_review_rejects_mismatched_word_card_and_activity_without_side_effects() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, 1, "alpha", "meaning_recall", NOW).await;
    seed_card(&conn, 2, "beta", "form_recall", NOW).await;
    let session = start_session(&conn, "session-mismatch", true).await;
    let due_item = item(&session.items, 0);
    let before = counts(&conn, 1, &session.session_id).await;

    let mut wrong_word = review_input("wrong-word", &session.session_id, &due_item, "good");
    wrong_word.word_id = 2;
    wrong_word.card_kind = "form_recall".into();
    wrong_word.activity = "form_recall".into();
    let err = submit_review_on_conn(&conn, &wrong_word)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("item") || err.contains("word") || err.contains("card"),
        "unexpected error: {err}"
    );
    assert_no_side_effects(&conn, 1, &session.session_id, &before).await;

    let mut wrong_activity = review_input("wrong-activity", &session.session_id, &due_item, "good");
    wrong_activity.activity = "form_recall".into();
    let err = submit_review_on_conn(&conn, &wrong_activity)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("activity") || err.contains("card") || err.contains("does not match"),
        "unexpected error: {err}"
    );
    assert_no_side_effects(&conn, 1, &session.session_id, &before).await;
}

#[tokio::test]
async fn submit_review_rejects_completed_skipped_and_revealed_good_items_without_side_effects() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, 1, "alpha", "meaning_recall", NOW).await;
    seed_card(&conn, 2, "beta", "meaning_recall", NOW).await;
    seed_card(&conn, 3, "gamma", "meaning_recall", NOW).await;
    let session = start_session(&conn, "session-status", false).await;
    let items = session.items.as_array().unwrap();

    let completed_item = items[0].clone();
    let first = submit_review_on_conn(
        &conn,
        &review_input(
            "complete-first",
            &session.session_id,
            &completed_item,
            "good",
        ),
    )
    .await
    .unwrap();
    assert_eq!(first.status, "applied");
    let before_completed_retry = counts(
        &conn,
        completed_item["word_id"].as_i64().unwrap(),
        &session.session_id,
    )
    .await;
    let mut retry_completed = review_input(
        "completed-retry",
        &session.session_id,
        &completed_item,
        "good",
    );
    retry_completed.expected_revision = 1;
    retry_completed.update.reps = 3;
    let err = submit_review_on_conn(&conn, &retry_completed)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("completed") || err.contains("item"),
        "unexpected error: {err}"
    );
    assert_no_side_effects(
        &conn,
        completed_item["word_id"].as_i64().unwrap(),
        &session.session_id,
        &before_completed_retry,
    )
    .await;

    let skipped_item = items[1].clone();
    record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "skip-item".into(),
            input_fingerprint: "skip-item".into(),
            session_id: session.session_id.clone(),
            item_id: skipped_item["item_id"].as_str().unwrap().into(),
            event: "skip".into(),
            occurred_at: NOW + 2_000,
        },
    )
    .await
    .unwrap();
    let before_skip = counts(
        &conn,
        skipped_item["word_id"].as_i64().unwrap(),
        &session.session_id,
    )
    .await;
    let err = submit_review_on_conn(
        &conn,
        &review_input("skipped-review", &session.session_id, &skipped_item, "good"),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("skipped") || err.contains("item"),
        "unexpected error: {err}"
    );
    assert_no_side_effects(
        &conn,
        skipped_item["word_id"].as_i64().unwrap(),
        &session.session_id,
        &before_skip,
    )
    .await;

    let revealed_item = items[2].clone();
    record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "reveal-item".into(),
            input_fingerprint: "reveal-item".into(),
            session_id: session.session_id.clone(),
            item_id: revealed_item["item_id"].as_str().unwrap().into(),
            event: "reveal".into(),
            occurred_at: NOW + 3_000,
        },
    )
    .await
    .unwrap();
    let before_reveal = counts(
        &conn,
        revealed_item["word_id"].as_i64().unwrap(),
        &session.session_id,
    )
    .await;
    let err = submit_review_on_conn(
        &conn,
        &review_input("revealed-good", &session.session_id, &revealed_item, "good"),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("revealed") || err.contains("assisted"),
        "unexpected error: {err}"
    );
    assert_no_side_effects(
        &conn,
        revealed_item["word_id"].as_i64().unwrap(),
        &session.session_id,
        &before_reveal,
    )
    .await;
}

#[tokio::test]
async fn revealed_item_again_is_not_fsrs_eligible_without_side_effects() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, 1, "alpha", "meaning_recall", NOW).await;
    let session = start_session(&conn, "session-again-reveal", false).await;
    let due_item = item(&session.items, 0);
    record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "reveal-before-again".into(),
            input_fingerprint: "reveal-before-again".into(),
            session_id: session.session_id.clone(),
            item_id: due_item["item_id"].as_str().unwrap().into(),
            event: "reveal".into(),
            occurred_at: NOW + 100,
        },
    )
    .await
    .unwrap();
    let before = counts(&conn, 1, &session.session_id).await;

    let err = submit_review_on_conn(
        &conn,
        &review_input("revealed-again", &session.session_id, &due_item, "again"),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("assisted") || err.contains("eligible"),
        "unexpected error: {err}"
    );
    assert_no_side_effects(&conn, 1, &session.session_id, &before).await;
}

#[tokio::test]
async fn original_again_before_hint_appends_next_due_learning_item() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, 1, "alpha", "meaning_recall", NOW).await;
    let session = start_session(&conn, "session-again-before-hint", false).await;
    let due_item = item(&session.items, 0);

    let out = submit_review_on_conn(
        &conn,
        &review_input(
            "original-again-before-hint",
            &session.session_id,
            &due_item,
            "again",
        ),
    )
    .await
    .unwrap();
    assert_eq!(out.status, "applied");

    let mut rows = conn
        .query(
            "SELECT revision, lapses FROM srs_schedule WHERE word_id = 1 AND card_kind = 'meaning_recall'",
            (),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 1);
    assert_eq!(row.get::<i64>(1).unwrap(), 1);
    drop(rows);

    let mut rows = conn
        .query(
            "SELECT plan_json FROM learning_sessions WHERE session_id = ?1",
            turso::params![session.session_id.clone()],
        )
        .await
        .unwrap();
    let plan_json: String = rows.next().await.unwrap().unwrap().get(0).unwrap();
    let items: serde_json::Value = serde_json::from_str(&plan_json).unwrap();
    let pending_next: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .filter(|candidate| {
            candidate["word_id"].as_i64() == Some(1)
                && candidate["card_kind"].as_str() == Some("meaning_recall")
                && candidate["status"].as_str() == Some("pending")
                && candidate["expected_revision"].as_i64() == Some(1)
        })
        .collect();
    assert_eq!(pending_next.len(), 1);
}

async fn expect_invalid_review<F>(name: &str, mutate: F) -> String
where
    F: FnOnce(&mut SubmitReviewInput),
{
    let (_dir, conn) = setup().await;
    seed_card(&conn, 1, "alpha", "meaning_recall", NOW).await;
    let session = start_session(&conn, &format!("session-{name}"), false).await;
    let due_item = item(&session.items, 0);
    let before = counts(&conn, 1, &session.session_id).await;
    let mut input = review_input(name, &session.session_id, &due_item, "good");
    mutate(&mut input);

    match submit_review_on_conn(&conn, &input).await {
        Ok(out) => {
            let after = counts(&conn, 1, &session.session_id).await;
            panic!(
                "invalid review {name} was applied: {out:?}; before={before:?}; after={after:?}"
            );
        }
        Err(err) => {
            assert_no_side_effects(&conn, 1, &session.session_id, &before).await;
            err.to_string()
        }
    }
}

#[tokio::test]
async fn submit_review_rejects_empty_scheduler_without_side_effects() {
    let err = expect_invalid_review("empty-scheduler", |input| {
        input.scheduler_version = " ".into();
    })
    .await;
    assert!(err.contains("scheduler"), "unexpected error: {err}");
}

#[tokio::test]
async fn submit_review_rejects_invalid_params_json_without_side_effects() {
    let err = expect_invalid_review("invalid-params", |input| {
        input.params_json = "not-json".into();
    })
    .await;
    assert!(err.contains("params"), "unexpected error: {err}");
}

#[tokio::test]
async fn submit_review_rejects_due_before_review_without_side_effects() {
    let err = expect_invalid_review("due-before-review", |input| {
        input.update.due = input.reviewed_at - 1;
    })
    .await;
    assert!(
        err.contains("due") || err.contains("time"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn submit_review_rejects_last_review_mismatch_without_side_effects() {
    let err = expect_invalid_review("last-review-mismatch", |input| {
        input.update.last_review = Some(input.reviewed_at - 1);
    })
    .await;
    assert!(
        err.contains("last_review") || err.contains("review"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn submit_review_rejects_clock_backwards_without_side_effects() {
    let err = expect_invalid_review("clock-back", |input| {
        input.reviewed_at = NOW - DAY;
        input.update.last_review = Some(NOW - DAY);
        input.update.due = NOW - DAY + 1_000;
    })
    .await;
    assert!(
        err.contains("clock") || err.contains("time") || err.contains("review"),
        "unexpected error: {err}"
    );
}

async fn setup_sibling_session(
    id: &str,
) -> (
    TempDir,
    Connection,
    String,
    serde_json::Value,
    serde_json::Value,
) {
    let (dir, conn) = setup().await;
    seed_card(&conn, 1, "alpha", "meaning_recall", NOW).await;
    conn.execute(
        "INSERT INTO srs_schedule \
           (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, scheduled_days, \
            reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, \
            prompt_json, enabled, created_at, updated_at) \
         VALUES (1, 'form_recall', 2, 0, 1.0, 5.0, 0, 1, 1, 0, NULL, ?1, 0, 0, \
            'ts-fsrs@5.4.2', '{}', ?2, 1, ?3, ?3)",
        turso::params![
            NOW,
            serde_json::json!({"card_revision": 0, "gloss": "alpha", "accepted_forms": ["alpha"]}).to_string(),
            NOW - 60 * DAY,
        ],
    )
    .await
    .unwrap();
    let session = start_session(&conn, id, true).await;
    let items = session.items.as_array().unwrap();
    let meaning_item = items
        .iter()
        .find(|item| item["card_kind"].as_str() == Some("meaning_recall"))
        .unwrap()
        .clone();
    let form_item = items
        .iter()
        .find(|item| item["card_kind"].as_str() == Some("form_recall"))
        .unwrap()
        .clone();
    (dir, conn, session.session_id, meaning_item, form_item)
}

async fn record_same_word_attempt(
    conn: &Connection,
    session_id: &str,
    op: &str,
    activity: &str,
    occurred_at: i64,
) {
    record_practice_attempt_on_conn(
        conn,
        &RecordPracticeAttemptInput {
            operation_id: op.into(),
            input_fingerprint: op.into(),
            session_id: Some(session_id.into()),
            item_id: Some(format!("{op}-item")),
            attempt_id: format!("{op}-attempt"),
            word_id: 1,
            card_kind: None,
            activity: activity.into(),
            outcome: "correct".into(),
            assisted: false,
            revealed_before_answer: false,
            answer: Some("alpha".into()),
            feedback_source: None,
            feedback_json: None,
            occurred_at,
            duration_ms: Some(1_000),
            material_id: None,
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn same_word_recent_story_success_blocks_sibling_review_for_thirty_minutes() {
    let (_dir, conn, session_id, _meaning_item, form_item) =
        setup_sibling_session("session-sibling-story").await;
    record_same_word_attempt(
        &conn,
        &session_id,
        "story-practice",
        "story_mcq",
        NOW + 1_000,
    )
    .await;

    let err = submit_review_on_conn(
        &conn,
        &review_input("story-sibling-too-soon", &session_id, &form_item, "good"),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("sibling") || err.contains("30") || err.contains("independent"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn same_word_recent_writing_success_blocks_sibling_review_for_thirty_minutes() {
    let (_dir, conn, session_id, _meaning_item, form_item) =
        setup_sibling_session("session-sibling-writing").await;
    record_same_word_attempt(
        &conn,
        &session_id,
        "writing-practice",
        "writing",
        NOW + 1_000,
    )
    .await;

    let err = submit_review_on_conn(
        &conn,
        &review_input("writing-sibling-too-soon", &session_id, &form_item, "good"),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("sibling") || err.contains("30") || err.contains("independent"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn same_word_recent_reveal_blocks_sibling_review_but_expires_after_thirty_minutes() {
    let (_dir, conn, session_id, meaning_item, form_item) =
        setup_sibling_session("session-sibling-reveal").await;
    record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "sibling-reveal".into(),
            input_fingerprint: "sibling-reveal".into(),
            session_id: session_id.clone(),
            item_id: meaning_item["item_id"].as_str().unwrap().into(),
            event: "reveal".into(),
            occurred_at: NOW + 1_000,
        },
    )
    .await
    .unwrap();

    let err = submit_review_on_conn(
        &conn,
        &review_input("reveal-sibling-too-soon", &session_id, &form_item, "good"),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("sibling") || err.contains("30") || err.contains("independent"),
        "unexpected error: {err}"
    );

    let mut same_session_later = review_input(
        "reveal-sibling-same-session-after-window",
        &session_id,
        &form_item,
        "good",
    );
    same_session_later.reviewed_at = NOW + 31 * 60 * 1000;
    same_session_later.update.last_review = Some(same_session_later.reviewed_at);
    same_session_later.update.due = same_session_later.reviewed_at + DAY;
    let err = submit_review_on_conn(&conn, &same_session_later)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("buried"), "unexpected error: {err}");

    let later_session = start_learning_session_on_conn(
        &conn,
        &StartLearningSessionInput {
            operation_id: "session-sibling-reveal-after-window".into(),
            timezone: "America/Winnipeg".into(),
            now_ms: NOW + 31 * 60 * 1000,
            session_minutes: Some(10),
            daily_new_limit: Some(5),
            learning_day: Some("2027-01-15".into()),
            form_recall_enabled: Some(true),
        },
    )
    .await
    .unwrap();
    let later_form_item = later_session
        .items
        .as_array()
        .unwrap()
        .iter()
        .find(|item| {
            item["word_id"].as_i64() == Some(1) && item["card_kind"].as_str() == Some("form_recall")
        })
        .unwrap()
        .clone();
    let mut later = review_input(
        "reveal-sibling-new-session-after-window",
        &later_session.session_id,
        &later_form_item,
        "good",
    );
    later.reviewed_at = NOW + 31 * 60 * 1000;
    later.update.last_review = Some(later.reviewed_at);
    later.update.due = later.reviewed_at + DAY;
    let out = submit_review_on_conn(&conn, &later).await.unwrap();
    assert_eq!(out.status, "applied");
}
