//! Acceptance tests for the durable learning API contracts.
//!
//! These tests intentionally use real Turso file-backed databases plus the
//! public `db::learning::*_on_conn` helpers. They exercise the API contract
//! owned by lane B without reaching into private implementation details.

use tempfile::TempDir;
use turso::{Builder, Connection};
use wordbrain_lib::db::{
    learning::{
        add_learning_card_on_conn, load_session_on_conn, record_session_item_event_on_conn,
        start_learning_session_on_conn, submit_review_on_conn, AddLearningCardInput,
        FullCardUpdate, LearningSessionPlan, SessionItemEventInput, StartLearningSessionInput,
        SubmitReviewInput, POLICY_VERSION,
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
    let conn = open(&dir.path().join("learning-acceptance.db")).await;
    schema::apply(&conn).await.expect("apply schema");
    (dir, conn)
}

async fn seed_card(
    conn: &Connection,
    id: i64,
    lemma: &str,
    word_state: &str,
    card_kind: &str,
    fsrs_state: i64,
    reps: i64,
    due: i64,
    legacy_status: Option<&str>,
) {
    conn.execute(
        "INSERT INTO words (id, lemma, state, state_source, created_at, updated_at, first_seen_at) \
         VALUES (?1, ?2, ?3, 'test', ?4, ?4, ?4)",
        turso::params![id, lemma, word_state, NOW - 90 * DAY],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO srs_schedule \
           (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, scheduled_days, \
            reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, \
            prompt_json, enabled, legacy_status, created_at, updated_at) \
         VALUES (?1, ?2, ?3, 0, 1.0, 5.0, 0, 1, ?4, 0, NULL, ?5, 0, 0, \
            'ts-fsrs@5.4.2', '{}', ?6, 1, ?7, ?8, ?8)",
        turso::params![
            id,
            card_kind,
            fsrs_state,
            reps,
            due,
            serde_json::json!({"gloss": lemma, "accepted_forms": [lemma]}).to_string(),
            legacy_status,
            NOW - 90 * DAY,
        ],
    )
    .await
    .unwrap();
}

async fn seed_unscheduled_word(conn: &Connection, id: i64, lemma: &str) {
    conn.execute(
        "INSERT INTO words (id, lemma, state, state_source, created_at, updated_at, first_seen_at) \
         VALUES (?1, ?2, 'unknown', 'import', ?3, ?3, NULL)",
        turso::params![id, lemma, NOW - 90 * DAY],
    )
    .await
    .unwrap();
}

fn start_input(
    id: &str,
    minutes: i64,
    daily_new_limit: i64,
    form_enabled: bool,
) -> StartLearningSessionInput {
    StartLearningSessionInput {
        operation_id: id.into(),
        timezone: "America/Winnipeg".into(),
        now_ms: NOW,
        session_minutes: Some(minutes),
        daily_new_limit: Some(daily_new_limit),
        learning_day: Some("2027-01-15".into()),
        form_recall_enabled: Some(form_enabled),
    }
}

fn first_item(session: &LearningSessionPlan) -> serde_json::Value {
    session.items.as_array().unwrap().first().unwrap().clone()
}

fn item_ids(session: &LearningSessionPlan) -> Vec<String> {
    session
        .items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["lemma"].as_str().unwrap().to_string())
        .collect()
}

fn is_first_review(item: &serde_json::Value) -> bool {
    let card = &item["card_snapshot"];
    card["reps"].as_i64() == Some(0)
        || card["legacy_status"].as_str() == Some("legacy_new")
        || card["legacy_status"].as_str() == Some("needs_rebaseline")
}

fn review_input(
    op: &str,
    fp: &str,
    session: &LearningSessionPlan,
    item: &serde_json::Value,
    rating: &str,
    due: i64,
) -> SubmitReviewInput {
    SubmitReviewInput {
        operation_id: op.into(),
        input_fingerprint: fp.into(),
        session_id: session.session_id.clone(),
        item_id: item["item_id"].as_str().unwrap().into(),
        attempt_id: item["attempt_id"].as_str().unwrap().into(),
        word_id: item["word_id"].as_i64().unwrap(),
        card_kind: item["card_kind"].as_str().unwrap().into(),
        activity: item["activity"].as_str().unwrap().into(),
        rating: rating.into(),
        expected_revision: item["expected_revision"].as_i64().unwrap(),
        update: FullCardUpdate {
            state: if rating == "again" { 1 } else { 2 },
            stability: if rating == "again" { 0.5 } else { 2.0 },
            difficulty: 5.0,
            elapsed_days: 0,
            scheduled_days: 0,
            learning_steps: if rating == "again" { 1 } else { 0 },
            reps: 1,
            lapses: if rating == "again" { 1 } else { 0 },
            last_review: Some(NOW + 1_000),
            due,
        },
        reviewed_at: NOW + 1_000,
        scheduler_version: "ts-fsrs@5.4.2".into(),
        params_json: "{}".into(),
        timezone: Some(session.timezone.clone()),
        learning_day: Some(session.learning_day.clone()),
        duration_ms: Some(1_000),
        answer: Some("answer".into()),
    }
}

#[tokio::test]
async fn q01_orders_learning_overdue_due_and_includes_known_due_cards() {
    let (_dir, conn) = setup().await;
    seed_card(
        &conn,
        1,
        "review-due",
        "learning",
        "meaning_recall",
        2,
        3,
        NOW,
        None,
    )
    .await;
    seed_card(
        &conn,
        2,
        "learning-step",
        "learning",
        "meaning_recall",
        1,
        0,
        NOW + 10,
        None,
    )
    .await;
    seed_card(
        &conn,
        3,
        "overdue-review",
        "learning",
        "meaning_recall",
        2,
        5,
        NOW - DAY,
        None,
    )
    .await;
    seed_card(
        &conn,
        4,
        "known-due",
        "known",
        "meaning_recall",
        2,
        8,
        NOW - 2 * DAY,
        None,
    )
    .await;

    let session = start_learning_session_on_conn(&conn, &start_input("q01", 10, 5, false))
        .await
        .unwrap();
    let lemmas = item_ids(&session);

    assert_eq!(
        lemmas[0], "learning-step",
        "learning/relearning steps have first priority"
    );
    assert!(
        lemmas.contains(&"known-due".into()),
        "known enabled due cards must enter the queue"
    );
    assert!(
        lemmas.iter().position(|v| v == "overdue-review").unwrap()
            < lemmas.iter().position(|v| v == "review-due").unwrap()
    );
    assert_eq!(
        session.due_total, 4,
        "plan review totals include future learning steps"
    );
}

#[tokio::test]
async fn global_due_and_plan_remaining_use_consistent_scopes() {
    let (_dir, conn) = setup().await;
    for id in 1..=8 {
        let state = if id == 1 {
            0
        } else if id == 2 {
            1
        } else {
            2
        };
        let due = if id == 2 { NOW + 60_000 } else { NOW };
        seed_card(
            &conn,
            id,
            &format!("word{id}"),
            "learning",
            "meaning_recall",
            state,
            1,
            due,
            None,
        )
        .await;
    }
    conn.execute("UPDATE srs_schedule SET enabled = 0 WHERE word_id = 3", ())
        .await
        .unwrap();
    conn.execute("INSERT INTO known_names (name, source, created_at, updated_at) VALUES ('word4', 'test', 1, 1)", ()).await.unwrap();
    let stats = wordbrain_lib::db::stats::learning_stats_on_conn(&conn, 7, 0, NOW)
        .await
        .unwrap();
    assert_eq!(stats.due_now, 5);
    assert_eq!(stats.new_available_count, 1);
    assert_eq!(
        wordbrain_lib::db::srs::count_due_on_conn(&conn, NOW)
            .await
            .unwrap(),
        stats.due_now
    );
    let plan = start_learning_session_on_conn(&conn, &start_input("small-budget", 1, 5, false))
        .await
        .unwrap();
    assert_eq!((plan.due_total, plan.due_remaining), (2, 2));
    let first = first_item(&plan);
    let next = record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "small-skip".into(),
            input_fingerprint: "small-skip".into(),
            session_id: plan.session_id,
            item_id: first["item_id"].as_str().unwrap().into(),
            event: "skip".into(),
            occurred_at: NOW + 1,
        },
    )
    .await
    .unwrap()
    .session
    .unwrap();
    assert_eq!((next.due_total, next.due_remaining), (2, 1));
}

#[tokio::test]
async fn q02_old_joined_weak_cards_are_candidates_but_unjoined_import_words_are_not() {
    let (_dir, conn) = setup().await;
    seed_card(
        &conn,
        1,
        "old-joined",
        "learning",
        "meaning_recall",
        2,
        1,
        NOW - 30 * DAY,
        None,
    )
    .await;
    seed_card(
        &conn,
        2,
        "known-due",
        "known",
        "meaning_recall",
        2,
        4,
        NOW - 90 * DAY,
        None,
    )
    .await;
    seed_unscheduled_word(&conn, 3, "import-only").await;

    let session = start_learning_session_on_conn(&conn, &start_input("q02", 10, 5, false))
        .await
        .unwrap();
    let lemmas = item_ids(&session);

    assert!(lemmas.contains(&"old-joined".into()), "old weak cards explicitly joined to learning must not be excluded by a recent-first-seen window");
    assert!(
        lemmas.contains(&"known-due".into()),
        "known due cards are valid queue items"
    );
    assert!(
        !lemmas.contains(&"import-only".into()),
        "words without a learning/SRS record must not become tasks automatically"
    );
}

#[tokio::test]
async fn q05_pause_resume_preserves_items_and_skip_does_not_immediately_requeue() {
    let (_dir, conn) = setup().await;
    seed_card(
        &conn,
        1,
        "pause-word",
        "learning",
        "meaning_recall",
        2,
        1,
        NOW,
        None,
    )
    .await;
    seed_card(
        &conn,
        2,
        "skip-word",
        "learning",
        "meaning_recall",
        2,
        1,
        NOW,
        None,
    )
    .await;

    let session = start_learning_session_on_conn(&conn, &start_input("q05", 1, 5, false))
        .await
        .unwrap();
    let before_items = session.items.clone();
    let first = first_item(&session);

    record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "q05-pause".into(),
            input_fingerprint: "pause".into(),
            session_id: session.session_id.clone(),
            item_id: "__session__".into(),
            event: "pause".into(),
            occurred_at: NOW + 10,
        },
    )
    .await
    .unwrap();
    let paused = load_session_on_conn(&conn, &session.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paused.status, "paused");
    assert_eq!(
        paused.items, before_items,
        "pause must not mutate the stable item plan"
    );

    let resumed = record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "q05-resume".into(),
            input_fingerprint: "resume".into(),
            session_id: session.session_id.clone(),
            item_id: "__session__".into(),
            event: "resume".into(),
            occurred_at: NOW + 20,
        },
    )
    .await
    .unwrap()
    .session
    .unwrap();
    assert_eq!(resumed.status, "active");
    assert_eq!(
        resumed.items, before_items,
        "resume must continue the same stable plan"
    );

    let skipped = record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "q05-skip".into(),
            input_fingerprint: "skip".into(),
            session_id: session.session_id.clone(),
            item_id: first["item_id"].as_str().unwrap().into(),
            event: "skip".into(),
            occurred_at: NOW + 30,
        },
    )
    .await
    .unwrap()
    .session
    .unwrap();
    let matching: Vec<_> = skipped
        .items
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["word_id"] == first["word_id"])
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "skip must not append an immediate duplicate in the same session"
    );
    assert_eq!(matching[0]["status"].as_str(), Some("skipped"));
}

#[tokio::test]
async fn q05_again_due_soon_reenters_same_session_as_new_pending_item() {
    let (_dir, conn) = setup().await;
    seed_card(
        &conn,
        1,
        "again-word",
        "learning",
        "meaning_recall",
        2,
        1,
        NOW,
        None,
    )
    .await;

    let session = start_learning_session_on_conn(&conn, &start_input("q05-again", 2, 5, false))
        .await
        .unwrap();
    let item = first_item(&session);
    let out = submit_review_on_conn(
        &conn,
        &review_input(
            "q05-again-review",
            "again",
            &session,
            &item,
            "again",
            NOW + 1_500,
        ),
    )
    .await
    .unwrap();
    assert_eq!(out.status, "applied");

    let reloaded = load_session_on_conn(&conn, &session.session_id)
        .await
        .unwrap()
        .unwrap();
    let same_word_pending: Vec<_> = reloaded
        .items
        .as_array()
        .unwrap()
        .iter()
        .filter(|candidate| {
            candidate["word_id"] == item["word_id"]
                && candidate["status"].as_str() == Some("pending")
                && candidate["expected_revision"].as_i64() == Some(1)
        })
        .collect();
    assert_eq!(same_word_pending.len(), 1, "Again with an in-session due must create the next learning item instead of ending the word for the session");
}

#[tokio::test]
async fn m03_daily_first_review_quota_is_shared_across_new_legacy_and_form_cards() {
    let (_dir, conn) = setup().await;
    for i in 0..3 {
        seed_card(
            &conn,
            10 + i,
            &format!("new-{i}"),
            "learning",
            "meaning_recall",
            0,
            0,
            NOW,
            None,
        )
        .await;
    }
    seed_card(
        &conn,
        20,
        "legacy-new",
        "learning",
        "meaning_recall",
        0,
        0,
        NOW,
        Some("legacy_new"),
    )
    .await;
    seed_card(
        &conn,
        21,
        "legacy-rebaseline",
        "learning",
        "meaning_recall",
        2,
        4,
        NOW,
        Some("needs_rebaseline"),
    )
    .await;
    seed_card(
        &conn,
        30,
        "form-new",
        "learning",
        "form_recall",
        0,
        0,
        NOW,
        None,
    )
    .await;
    seed_card(
        &conn,
        31,
        "form-new-two",
        "learning",
        "form_recall",
        0,
        0,
        NOW,
        None,
    )
    .await;
    seed_card(
        &conn,
        40,
        "review-old",
        "learning",
        "meaning_recall",
        2,
        6,
        NOW,
        None,
    )
    .await;

    let session = start_learning_session_on_conn(&conn, &start_input("m03-a", 10, 5, true))
        .await
        .unwrap();
    let first_review_count = session
        .items
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| is_first_review(item))
        .count();
    assert!(first_review_count <= 5, "new + legacy rebaseline + form first reviews must share daily_new_limit=5, got {first_review_count}");
    assert!(
        item_ids(&session).contains(&"review-old".into()),
        "non-first-review due work must remain eligible when first-review quota is saturated"
    );

    // The allowance is consumed by real reviews, not merely by seeing a plan.
    for (index, item) in session
        .items
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| is_first_review(item))
        .enumerate()
    {
        let input = review_input(
            &format!("m03-review-{index}"),
            "review",
            &session,
            item,
            "good",
            NOW + DAY,
        );
        let outcome = submit_review_on_conn(&conn, &input).await.unwrap();
        assert_eq!(outcome.status, "applied");
    }
    let mut next_start = start_input("m03-b", 10, 5, true);
    next_start.now_ms = NOW + 2_000;
    let second = start_learning_session_on_conn(&conn, &next_start)
        .await
        .unwrap();
    let second_first_review_count = second
        .items
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| is_first_review(item))
        .count();
    assert!(
        second_first_review_count <= 5_usize.saturating_sub(first_review_count),
        "same learning day must not mint a fresh first-review quota after actual reviews"
    );
}

#[tokio::test]
async fn m03_skipping_planned_new_cards_preserves_first_actual_review_allowance() {
    let (_dir, conn) = setup().await;
    for id in 1..=6 {
        seed_card(
            &conn,
            id,
            &format!("skip-new-{id}"),
            "learning",
            "meaning_recall",
            0,
            0,
            NOW,
            None,
        )
        .await;
    }
    let first =
        start_learning_session_on_conn(&conn, &start_input("quota-skip-first", 10, 5, false))
            .await
            .unwrap();
    assert_eq!(first.items.as_array().unwrap().len(), 5);
    for (index, item) in first.items.as_array().unwrap().iter().enumerate() {
        record_session_item_event_on_conn(
            &conn,
            &SessionItemEventInput {
                operation_id: format!("quota-skip-{index}"),
                input_fingerprint: "skip".into(),
                session_id: first.session_id.clone(),
                item_id: item["item_id"].as_str().unwrap().into(),
                event: "skip".into(),
                occurred_at: NOW + 1_000,
            },
        )
        .await
        .unwrap();
    }
    let mut next_start = start_input("quota-skip-second", 10, 5, false);
    next_start.now_ms = NOW + 2_000;
    let second = start_learning_session_on_conn(&conn, &next_start)
        .await
        .unwrap();
    assert_eq!(
        second.items.as_array().unwrap().len(),
        5,
        "skips must release plan reservations without consuming actual-review quota"
    );
}

#[tokio::test]
async fn t01_t03_review_operations_are_idempotent_and_stale_revision_loses_without_side_effects() {
    let (_dir, conn) = setup().await;
    seed_card(
        &conn,
        1,
        "concurrent-card",
        "learning",
        "meaning_recall",
        2,
        1,
        NOW,
        None,
    )
    .await;
    let session = start_learning_session_on_conn(&conn, &start_input("t01", 10, 5, false))
        .await
        .unwrap();
    let item = first_item(&session);

    let first = submit_review_on_conn(
        &conn,
        &review_input("t01-op", "same", &session, &item, "good", NOW + DAY),
    )
    .await
    .unwrap();
    assert_eq!(first.status, "applied");
    assert_eq!(first.new_revision, Some(1));

    let replay = submit_review_on_conn(
        &conn,
        &review_input("t01-op", "same", &session, &item, "good", NOW + DAY),
    )
    .await
    .unwrap();
    assert_eq!(replay.status, "applied");
    assert_eq!(replay.new_revision, Some(1));

    let stale = submit_review_on_conn(
        &conn,
        &review_input("t03-loser", "loser", &session, &item, "easy", NOW + 2 * DAY),
    )
    .await
    .unwrap();
    assert_eq!(stale.status, "stale_revision");
    assert_eq!(stale.new_revision, Some(1));

    let mut rows = conn
        .query("SELECT COUNT(*) FROM srs_review_log WHERE word_id = 1", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        1
    );
    drop(rows);
    let mut rows = conn
        .query(
            "SELECT COUNT(*) FROM practice_attempts WHERE word_id = 1",
            (),
        )
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        1
    );
}

#[tokio::test]
async fn capture_and_review_record_the_scheduler_that_performed_each_operation() {
    let (_dir, conn) = setup().await;
    let mut capture = AddLearningCardInput {
        scheduler_version: Some(" ".into()),
        operation_id: "versioned-capture".into(),
        input_fingerprint: "versioned-capture".into(),
        lemma: "versioned".into(),
        card_kind: None,
        prompt: serde_json::json!({"gloss":"versioned", "card_revision":0, "prompt_version":1}),
        now_ms: NOW,
    };
    assert!(add_learning_card_on_conn(&conn, &capture).await.is_err());
    capture.scheduler_version = Some("ts-fsrs@6.0.0".into());
    add_learning_card_on_conn(&conn, &capture).await.unwrap();
    let session =
        start_learning_session_on_conn(&conn, &start_input("versioned-plan", 10, 5, false))
            .await
            .unwrap();
    let item = first_item(&session);
    assert_eq!(item["card_snapshot"]["scheduler_version"], "ts-fsrs@6.0.0");
    let mut review = review_input(
        "versioned-rating",
        "versioned-rating",
        &session,
        &item,
        "good",
        NOW + DAY,
    );
    review.scheduler_version = "ts-fsrs@6.0.1".into();
    submit_review_on_conn(&conn, &review).await.unwrap();
    let mut rows = conn.query("SELECT s.scheduler_version, l.scheduler_version FROM srs_schedule s JOIN srs_review_log l ON s.word_id = l.word_id AND s.card_kind = l.card_kind WHERE l.operation_id = 'versioned-rating'", ()).await.unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>(0).unwrap(), review.scheduler_version);
    assert_eq!(row.get::<String>(1).unwrap(), review.scheduler_version);
}

#[tokio::test]
async fn capture_returns_actual_classification_and_keeps_known_words() {
    let (_dir, conn) = setup().await;
    for (lemma, state, expected) in [
        ("familiar", "known", "known"),
        ("fresh", "unknown", "learning"),
    ] {
        conn.execute(
            "INSERT INTO words (lemma, state, state_source, created_at, updated_at) VALUES (?1, ?2, 'test', ?3, ?3)",
            turso::params![lemma, state, NOW],
        ).await.unwrap();
        let outcome = add_learning_card_on_conn(
            &conn,
            &AddLearningCardInput {
                scheduler_version: None,
                operation_id: lemma.into(),
                input_fingerprint: lemma.into(),
                lemma: lemma.into(),
                card_kind: None,
                prompt: serde_json::json!({"gloss": "meaning"}),
                now_ms: NOW,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            serde_json::to_value(outcome).unwrap()["word_state"],
            expected
        );
    }
}

#[tokio::test]
async fn t02_same_operation_id_same_fingerprint_but_different_payload_is_rejected() {
    let (_dir, conn) = setup().await;
    let first = AddLearningCardInput {
        scheduler_version: None,
        operation_id: "t02-op".into(),
        input_fingerprint: "caller-reused-fingerprint".into(),
        lemma: "payload-one".into(),
        card_kind: Some("meaning_recall".into()),
        prompt: serde_json::json!({"gloss":"one"}),
        now_ms: NOW,
    };
    add_learning_card_on_conn(&conn, &first).await.unwrap();

    let second = AddLearningCardInput {
        scheduler_version: None,
        operation_id: "t02-op".into(),
        input_fingerprint: "caller-reused-fingerprint".into(),
        lemma: "payload-two".into(),
        card_kind: Some("meaning_recall".into()),
        prompt: serde_json::json!({"gloss":"two"}),
        now_ms: NOW + 1,
    };
    let err = add_learning_card_on_conn(&conn, &second)
        .await
        .expect_err("same operation id must not replay a different payload even when the caller repeats the fingerprint")
        .to_string();
    assert!(
        err.contains("different input") || err.contains("operation_id"),
        "unexpected error: {err}"
    );

    let mut rows = conn
        .query("SELECT COUNT(*) FROM words WHERE lemma = 'payload-two'", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        0
    );
}

#[tokio::test]
async fn t08_policy_due_totals_and_partial_progress_persist_after_reopen() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("learning-reload.db");
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");
    seed_card(
        &conn,
        1,
        "persist-one",
        "learning",
        "meaning_recall",
        2,
        1,
        NOW,
        None,
    )
    .await;
    seed_card(
        &conn,
        2,
        "persist-two",
        "learning",
        "meaning_recall",
        2,
        1,
        NOW,
        None,
    )
    .await;

    let session = start_learning_session_on_conn(&conn, &start_input("t08", 7, 3, false))
        .await
        .unwrap();
    let first = first_item(&session);
    record_session_item_event_on_conn(
        &conn,
        &SessionItemEventInput {
            operation_id: "t08-skip".into(),
            input_fingerprint: "skip-one".into(),
            session_id: session.session_id.clone(),
            item_id: first["item_id"].as_str().unwrap().into(),
            event: "skip".into(),
            occurred_at: NOW + 100,
        },
    )
    .await
    .unwrap();
    drop(conn);

    let reopened = open(&db_path).await;
    let reloaded = load_session_on_conn(&reopened, &session.session_id)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(reloaded.policy_version, POLICY_VERSION);
    assert_eq!(reloaded.timezone, "America/Winnipeg");
    assert_eq!(reloaded.learning_day, "2027-01-15");
    assert_eq!(
        reloaded.session_minutes, 7,
        "session budget must be persisted, not reconstructed from defaults"
    );
    assert_eq!(
        reloaded.daily_new_limit, 3,
        "daily quota must be persisted with the session"
    );
    assert_eq!(reloaded.due_total, 2);
    assert_eq!(
        reloaded.due_remaining, 1,
        "skipped/completed progress must survive reload"
    );
    assert_eq!(reloaded.budget_task_count, session.budget_task_count);
}

/// A uniqueness failure after the card and review log writes must roll back
/// the complete operation, leaving the second item available for retry.
#[tokio::test]
async fn t04_attempt_write_failure_rolls_back_card_log_item_and_operation() {
    let (_dir, conn) = setup().await;
    for (id, lemma) in [(1, "resilient"), (2, "meticulous")] {
        seed_card(
            &conn,
            id,
            lemma,
            "learning",
            "meaning_recall",
            2,
            3,
            NOW - DAY,
            None,
        )
        .await;
    }
    let session =
        start_learning_session_on_conn(&conn, &start_input("atomic-session", 10, 5, false))
            .await
            .unwrap();
    let items = session.items.as_array().unwrap();
    let first = review_input(
        "atomic-first",
        "first",
        &session,
        &items[0],
        "good",
        NOW + DAY,
    );
    submit_review_on_conn(&conn, &first).await.unwrap();
    let second = review_input(
        "atomic-second",
        "second",
        &session,
        &items[1],
        "good",
        NOW + DAY,
    );
    // Force a storage failure at the attempt INSERT without making the
    // request itself invalid. The first answer already occupies this value.
    conn.execute(
        "CREATE UNIQUE INDEX acceptance_attempt_failure ON practice_attempts(outcome)",
        (),
    )
    .await
    .unwrap();
    let failure = submit_review_on_conn(&conn, &second).await;
    assert!(
        failure.is_err(),
        "attempt storage failure must fail rather than silently lose evidence"
    );

    let mut rows = conn
        .query(
            "SELECT revision, due, reps FROM srs_schedule WHERE word_id = ?1 AND card_kind = ?2",
            turso::params![second.word_id, second.card_kind.as_str()],
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), second.expected_revision);
    assert_eq!(row.get::<i64>(1).unwrap(), NOW - DAY);
    assert_eq!(row.get::<i64>(2).unwrap(), 3);
    drop(rows);
    for table in ["srs_review_log", "practice_attempts", "learning_operations"] {
        let query = format!("SELECT COUNT(*) FROM {table} WHERE operation_id = ?1");
        let mut rows = conn
            .query(&query, turso::params![second.operation_id.as_str()])
            .await
            .unwrap();
        assert_eq!(
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
            0,
            "{table}"
        );
    }
    let reloaded = load_session_on_conn(&conn, &session.session_id)
        .await
        .unwrap()
        .unwrap();
    let failed_item = reloaded
        .items
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["item_id"] == second.item_id)
        .unwrap();
    assert_eq!(failed_item["status"], "pending");

    conn.execute("DROP INDEX acceptance_attempt_failure", ())
        .await
        .unwrap();
    submit_review_on_conn(&conn, &second).await.unwrap();
    let mut rows = conn
        .query("SELECT COUNT(*) FROM srs_review_log", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
        2
    );
}
