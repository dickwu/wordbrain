//! Independent file-backed acceptance tests for public learning session flows.
//!
//! These cover record_practice_attempt and stale-session behavior outside the
//! db::learning unit tests so integration regressions show up at the public
//! helper boundary.

use tempfile::TempDir;
use turso::{Builder, Connection};
use wordbrain_lib::db::{
    learning::{
        load_session_on_conn, record_practice_attempt_on_conn, start_learning_session_on_conn,
        submit_review_on_conn, FullCardUpdate, LearningSessionPlan, RecordPracticeAttemptInput,
        StartLearningSessionInput, SubmitReviewInput,
    },
    schema,
};

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;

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
    let conn = open(&dir.path().join("learning-session-flow.db")).await;
    schema::apply(&conn).await.expect("apply schema");
    (dir, conn)
}

struct CardSeed<'a> {
    id: i64,
    lemma: &'a str,
    card_kind: &'a str,
    state: i64,
    stability: f64,
    reps: i64,
    last_review: Option<i64>,
    due: i64,
}

async fn seed_card(conn: &Connection, seed: CardSeed<'_>) {
    conn.execute(
        "INSERT INTO words (id, lemma, state, state_source, created_at, updated_at, first_seen_at) \
         VALUES (?1, ?2, 'learning', 'test', ?3, ?3, ?3)",
        turso::params![seed.id, seed.lemma, NOW - 120 * DAY],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO srs_schedule \
           (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, scheduled_days, \
            reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, \
            prompt_json, enabled, legacy_status, created_at, updated_at) \
         VALUES (?1, ?2, ?3, 0, ?4, 5.0, 0, 1, ?5, 0, ?6, ?7, 0, 0, \
            'ts-fsrs@5.4.2', '{}', ?8, 1, NULL, ?9, ?9)",
        turso::params![
            seed.id,
            seed.card_kind,
            seed.state,
            seed.stability,
            seed.reps,
            seed.last_review,
            seed.due,
            serde_json::json!({
                "card_revision": 0,
                "gloss": seed.lemma,
                "accepted_forms": [seed.lemma],
                "context": format!("A {} example stays memorable.", seed.lemma),
            })
            .to_string(),
            NOW - 120 * DAY,
        ],
    )
    .await
    .unwrap();
}

fn due_seed(id: i64, lemma: &'static str) -> CardSeed<'static> {
    CardSeed {
        id,
        lemma,
        card_kind: "meaning_recall",
        state: 2,
        stability: 5.0,
        reps: 3,
        last_review: Some(NOW - DAY),
        due: NOW,
    }
}

fn weak_seed(id: i64, lemma: &'static str) -> CardSeed<'static> {
    CardSeed {
        id,
        lemma,
        card_kind: "meaning_recall",
        state: 2,
        stability: 1.0,
        reps: 4,
        last_review: Some(NOW - 60 * DAY),
        due: NOW + 20 * DAY,
    }
}

fn start_input(id: &str, minutes: i64) -> StartLearningSessionInput {
    StartLearningSessionInput {
        operation_id: id.into(),
        timezone: "America/Winnipeg".into(),
        now_ms: NOW,
        session_minutes: Some(minutes),
        daily_new_limit: Some(5),
        learning_day: Some("2027-01-15".into()),
        form_recall_enabled: Some(false),
    }
}

async fn start_session(conn: &Connection, id: &str, minutes: i64) -> LearningSessionPlan {
    start_learning_session_on_conn(conn, &start_input(id, minutes))
        .await
        .unwrap()
}

fn item_by_word(session: &LearningSessionPlan, word_id: i64) -> serde_json::Value {
    session
        .items
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["word_id"].as_i64() == Some(word_id))
        .unwrap_or_else(|| panic!("word {word_id} not in session plan: {}", session.items))
        .clone()
}

fn context_item(session: &LearningSessionPlan) -> serde_json::Value {
    session
        .items
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["activity"].as_str() == Some("context_cloze"))
        .unwrap_or_else(|| panic!("context_cloze not in session plan: {}", session.items))
        .clone()
}

fn attempt_input(
    op: &str,
    session: &LearningSessionPlan,
    item: &serde_json::Value,
    outcome: &str,
    assisted: bool,
) -> RecordPracticeAttemptInput {
    RecordPracticeAttemptInput {
        operation_id: op.into(),
        input_fingerprint: format!("fp-{op}"),
        session_id: Some(session.session_id.clone()),
        item_id: Some(item["item_id"].as_str().unwrap().into()),
        attempt_id: item["attempt_id"].as_str().unwrap().into(),
        word_id: item["word_id"].as_i64().unwrap(),
        card_kind: item
            .get("card_kind")
            .and_then(|value| value.as_str())
            .map(str::to_string),
        activity: item["activity"].as_str().unwrap().into(),
        outcome: outcome.into(),
        assisted,
        revealed_before_answer: assisted,
        answer: Some("learner answer".into()),
        feedback_source: Some("test".into()),
        feedback_json: None,
        occurred_at: NOW + 1_000,
        duration_ms: Some(1_000),
        material_id: None,
    }
}

fn review_input(
    op: &str,
    session: &LearningSessionPlan,
    item: &serde_json::Value,
    rating: &str,
    due: i64,
) -> SubmitReviewInput {
    SubmitReviewInput {
        operation_id: op.into(),
        input_fingerprint: format!("fp-{op}"),
        session_id: session.session_id.clone(),
        item_id: item["item_id"].as_str().unwrap().into(),
        attempt_id: item["attempt_id"].as_str().unwrap().into(),
        word_id: item["word_id"].as_i64().unwrap(),
        card_kind: item["card_kind"].as_str().unwrap().into(),
        activity: item["activity"].as_str().unwrap().into(),
        rating: rating.into(),
        expected_revision: item["expected_revision"].as_i64().unwrap(),
        update: FullCardUpdate {
            state: 2,
            stability: 6.0,
            difficulty: 4.0,
            elapsed_days: 1,
            scheduled_days: 5,
            learning_steps: 0,
            reps: 4,
            lapses: 0,
            last_review: Some(NOW + 2_000),
            due,
        },
        reviewed_at: NOW + 2_000,
        scheduler_version: "ts-fsrs@5.4.2".into(),
        params_json: "{}".into(),
        timezone: Some(session.timezone.clone()),
        learning_day: Some(session.learning_day.clone()),
        duration_ms: Some(1_000),
        answer: Some("answer".into()),
    }
}

async fn session_item_status(conn: &Connection, session_id: &str, item_id: &str) -> String {
    let session = load_session_on_conn(conn, session_id)
        .await
        .unwrap()
        .unwrap();
    session
        .items
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["item_id"].as_str() == Some(item_id))
        .unwrap_or_else(|| panic!("item {item_id} missing from {}", session.items))["status"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn scalar_i64(conn: &Connection, sql: &str) -> i64 {
    let mut rows = conn.query(sql, ()).await.unwrap();
    rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap()
}

#[tokio::test]
async fn learning_session_flow_record_attempt_outcomes_advance_items_without_srs() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, due_seed(1, "skipword")).await;
    seed_card(&conn, due_seed(2, "blankword")).await;
    seed_card(&conn, due_seed(3, "assistword")).await;
    let session = start_session(&conn, "flow-attempt-outcomes", 10).await;

    let cases = [
        (1, "skip", false, "skipped"),
        (2, "unanswered", false, "completed"),
        (3, "correct", true, "completed"),
    ];
    for (word_id, outcome, assisted, expected_status) in cases {
        let item = item_by_word(&session, word_id);
        let input = attempt_input(
            &format!("flow-record-{word_id}"),
            &session,
            &item,
            outcome,
            assisted,
        );
        let out = record_practice_attempt_on_conn(&conn, &input)
            .await
            .unwrap();
        assert_eq!(out.status, "recorded");
        assert_eq!(out.attempt_id, input.attempt_id);
        assert_eq!(
            session_item_status(
                &conn,
                &session.session_id,
                item["item_id"].as_str().unwrap()
            )
            .await,
            expected_status
        );
    }

    assert_eq!(
        scalar_i64(&conn, "SELECT COUNT(*) FROM srs_review_log").await,
        0
    );
    assert_eq!(
        scalar_i64(&conn, "SELECT COALESCE(SUM(revision), 0) FROM srs_schedule").await,
        0
    );
    assert_eq!(
        scalar_i64(&conn, "SELECT COUNT(*) FROM practice_attempts").await,
        3
    );
}

#[tokio::test]
async fn learning_session_flow_context_cloze_attempt_completes_once_without_srs() {
    let (_dir, conn) = setup().await;
    for (id, lemma) in [
        (1, "dueone"),
        (2, "duetwo"),
        (3, "duethree"),
        (4, "duefour"),
        (5, "duefive"),
    ] {
        seed_card(&conn, due_seed(id, lemma)).await;
    }
    seed_card(&conn, weak_seed(10, "fragile")).await;
    let session = start_session(&conn, "flow-context-cloze", 4).await;
    let item = context_item(&session);
    assert_eq!(item["card_kind"], serde_json::Value::Null);
    assert_eq!(item["expected_revision"], serde_json::Value::Null);

    let input = attempt_input(
        "flow-context-cloze-attempt",
        &session,
        &item,
        "correct",
        false,
    );
    let first = record_practice_attempt_on_conn(&conn, &input)
        .await
        .unwrap();
    let replay = record_practice_attempt_on_conn(&conn, &input)
        .await
        .unwrap();
    assert_eq!(first.status, "recorded");
    assert_eq!(replay.status, "recorded");
    assert_eq!(
        session_item_status(
            &conn,
            &session.session_id,
            item["item_id"].as_str().unwrap()
        )
        .await,
        "completed"
    );
    assert_eq!(
        scalar_i64(
            &conn,
            "SELECT COUNT(*) FROM practice_attempts WHERE activity = 'context_cloze'"
        )
        .await,
        1
    );
    assert_eq!(
        scalar_i64(&conn, "SELECT COUNT(*) FROM srs_review_log").await,
        0
    );
    assert_eq!(
        scalar_i64(
            &conn,
            "SELECT revision FROM srs_schedule WHERE word_id = 10"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn learning_session_flow_record_attempt_rejects_wrong_session_item_or_attempt() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, due_seed(1, "alpha")).await;
    let session = start_session(&conn, "flow-record-rejects", 10).await;
    let item = item_by_word(&session, 1);

    let mut wrong_session = attempt_input("flow-wrong-session", &session, &item, "correct", false);
    wrong_session.session_id = Some("missing-session".into());
    let err = record_practice_attempt_on_conn(&conn, &wrong_session)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("session"), "unexpected error: {err}");

    let mut wrong_item = attempt_input("flow-wrong-item", &session, &item, "correct", false);
    wrong_item.item_id = Some("missing-item".into());
    let err = record_practice_attempt_on_conn(&conn, &wrong_item)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("item"), "unexpected error: {err}");

    let mut wrong_attempt = attempt_input("flow-wrong-attempt", &session, &item, "correct", false);
    wrong_attempt.attempt_id = "wrong-attempt".into();
    let err = record_practice_attempt_on_conn(&conn, &wrong_attempt)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("match attempt"), "unexpected error: {err}");

    assert_eq!(
        scalar_i64(&conn, "SELECT COUNT(*) FROM practice_attempts").await,
        0
    );
    assert_eq!(
        session_item_status(
            &conn,
            &session.session_id,
            item["item_id"].as_str().unwrap()
        )
        .await,
        "pending"
    );
}

#[tokio::test]
async fn learning_session_flow_same_card_two_sessions_get_unique_attempt_ids() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, due_seed(1, "alpha")).await;
    let first = start_session(&conn, "flow-session-a", 10).await;
    let second = start_session(&conn, "flow-session-b", 10).await;
    let first_item = item_by_word(&first, 1);
    let second_item = item_by_word(&second, 1);

    assert_eq!(first_item["item_id"], second_item["item_id"]);
    assert_ne!(first_item["attempt_id"], second_item["attempt_id"]);
    assert!(first_item["attempt_id"]
        .as_str()
        .unwrap()
        .contains("flow-session-a"));
    assert!(second_item["attempt_id"]
        .as_str()
        .unwrap()
        .contains("flow-session-b"));
}

#[tokio::test]
async fn learning_session_flow_stale_victim_item_leaves_queue_after_winner_review() {
    let (_dir, conn) = setup().await;
    seed_card(&conn, due_seed(1, "alpha")).await;
    let winner = start_session(&conn, "flow-stale-winner", 10).await;
    let victim = start_session(&conn, "flow-stale-victim", 10).await;
    let winner_item = item_by_word(&winner, 1);
    let victim_item = item_by_word(&victim, 1);

    let applied = submit_review_on_conn(
        &conn,
        &review_input(
            "flow-winner-review",
            &winner,
            &winner_item,
            "good",
            NOW + 10 * DAY,
        ),
    )
    .await
    .unwrap();
    assert_eq!(applied.status, "applied");
    assert_eq!(applied.new_revision, Some(1));

    let stale = submit_review_on_conn(
        &conn,
        &review_input(
            "flow-stale-victim-review",
            &victim,
            &victim_item,
            "easy",
            NOW + 20 * DAY,
        ),
    )
    .await
    .unwrap();
    assert_eq!(stale.status, "stale_revision");
    assert_eq!(stale.new_revision, Some(1));
    assert_eq!(
        session_item_status(
            &conn,
            &victim.session_id,
            victim_item["item_id"].as_str().unwrap()
        )
        .await,
        "stale_revision"
    );

    let after = start_learning_session_on_conn(
        &conn,
        &StartLearningSessionInput {
            operation_id: "flow-stale-after".into(),
            now_ms: NOW + 3_000,
            ..start_input("flow-stale-after-unused", 10)
        },
    )
    .await
    .unwrap();
    assert!(
        after
            .items
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["word_id"].as_i64() != Some(1)),
        "reviewed stale victim should not remain in a later queue: {}",
        after.items
    );
}
