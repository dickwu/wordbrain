//! Deterministic mixed-rating trajectory tests for the memory redesign.
//!
//! Expected card updates were generated from the checked-in TypeScript wrapper
//! around `ts-fsrs@5.4.2` with fuzz disabled:
//!
//! `bun /tmp/wordbrain-generate-trajectory.ts`
//!
//! These tests then persist those exact full-card updates through the Rust SRS
//! API and re-read the real Turso file to prove backend round-trip behavior.

use tempfile::TempDir;
use turso::{Builder, Connection};
use wordbrain_lib::db::{
    schema,
    srs::{
        add_to_srs_on_conn, apply_rating_with_operation_on_conn, CardKind, DueCard,
        SchedulingUpdate,
    },
};

const MIXED_T0: i64 = 1_800_000_000_000;
const GOOD_T0: i64 = 1_800_100_000_000;
const SCHEDULER_VERSION: &str = "ts-fsrs@5.4.2";
const PARAMS_JSON: &str = "{}";
const PROMPT_JSON: &str = "{\"fixture\":\"learning_trajectory_test\"}";

#[derive(Debug, Clone, Copy)]
struct ExpectedStep {
    rating_name: &'static str,
    rating_code: i64,
    reviewed_at: i64,
    state: i64,
    stability: f64,
    difficulty: f64,
    elapsed_days: i64,
    scheduled_days: i64,
    learning_steps: i64,
    reps: i64,
    lapses: i64,
    last_review: i64,
    due: i64,
}

#[derive(Debug)]
struct ReviewLogRow {
    rating: i64,
    reviewed_at: i64,
    before_json: String,
    after_json: String,
}

const MIXED_STEPS: &[ExpectedStep] = &[
    ExpectedStep {
        rating_name: "good",
        rating_code: 3,
        reviewed_at: MIXED_T0,
        state: 1,
        stability: 2.3065,
        difficulty: 2.11810397,
        elapsed_days: 0,
        scheduled_days: 0,
        learning_steps: 1,
        reps: 1,
        lapses: 0,
        last_review: MIXED_T0,
        due: 1_800_000_600_000,
    },
    ExpectedStep {
        rating_name: "hard",
        rating_code: 2,
        reviewed_at: 1_800_000_600_000,
        state: 1,
        stability: 2.3065,
        difficulty: 4.75285849,
        elapsed_days: 0,
        scheduled_days: 0,
        learning_steps: 1,
        reps: 2,
        lapses: 0,
        last_review: 1_800_000_600_000,
        due: 1_800_000_960_000,
    },
    ExpectedStep {
        rating_name: "again",
        rating_code: 1,
        reviewed_at: 1_800_000_960_000,
        state: 1,
        stability: 0.77508398,
        difficulty: 8.26052864,
        elapsed_days: 0,
        scheduled_days: 0,
        learning_steps: 0,
        reps: 3,
        lapses: 0,
        last_review: 1_800_000_960_000,
        due: 1_800_001_020_000,
    },
    ExpectedStep {
        rating_name: "easy",
        rating_code: 4,
        reviewed_at: 1_800_001_020_000,
        state: 2,
        stability: 1.42469376,
        difficulty: 7.66450674,
        elapsed_days: 0,
        scheduled_days: 1,
        learning_steps: 0,
        reps: 4,
        lapses: 0,
        last_review: 1_800_001_020_000,
        due: 1_800_087_420_000,
    },
];

const THREE_GOOD_STEPS: &[ExpectedStep] = &[
    ExpectedStep {
        rating_name: "good",
        rating_code: 3,
        reviewed_at: GOOD_T0,
        state: 1,
        stability: 2.3065,
        difficulty: 2.11810397,
        elapsed_days: 0,
        scheduled_days: 0,
        learning_steps: 1,
        reps: 1,
        lapses: 0,
        last_review: GOOD_T0,
        due: 1_800_100_600_000,
    },
    ExpectedStep {
        rating_name: "good",
        rating_code: 3,
        reviewed_at: 1_800_100_600_000,
        state: 2,
        stability: 2.3065,
        difficulty: 2.11121424,
        elapsed_days: 0,
        scheduled_days: 2,
        learning_steps: 0,
        reps: 2,
        lapses: 0,
        last_review: 1_800_100_600_000,
        due: 1_800_273_400_000,
    },
    ExpectedStep {
        rating_name: "good",
        rating_code: 3,
        reviewed_at: 1_800_273_400_000,
        state: 2,
        stability: 10.97104786,
        difficulty: 2.1043314,
        elapsed_days: 2,
        scheduled_days: 11,
        learning_steps: 0,
        reps: 3,
        lapses: 0,
        last_review: 1_800_273_400_000,
        due: 1_801_223_800_000,
    },
];

async fn open(path: &std::path::Path) -> Connection {
    let db = Builder::new_local(path.to_str().expect("utf8 db path"))
        .build()
        .await
        .expect("build turso db");
    let conn = db.connect().expect("connect turso db");
    conn.execute("PRAGMA foreign_keys = ON;", ()).await.unwrap();
    conn
}

async fn setup(db_name: &str) -> (TempDir, std::path::PathBuf, Connection) {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(db_name);
    let conn = open(&db_path).await;
    schema::apply(&conn).await.expect("apply schema");
    (dir, db_path, conn)
}

fn update(step: ExpectedStep) -> SchedulingUpdate {
    SchedulingUpdate {
        state: step.state,
        learning_steps: step.learning_steps,
        stability: step.stability,
        difficulty: step.difficulty,
        elapsed_days: step.elapsed_days,
        scheduled_days: step.scheduled_days,
        reps: step.reps,
        lapses: step.lapses,
        last_review: Some(step.last_review),
        due: step.due,
        scheduler_version: SCHEDULER_VERSION.into(),
        params_json: PARAMS_JSON.into(),
        prompt_json: PROMPT_JSON.into(),
    }
}

async fn read_card(conn: &Connection, word_id: i64) -> DueCard {
    let cards = wordbrain_lib::db::srs::list_due_on_conn(conn, i64::MAX)
        .await
        .unwrap();
    cards
        .into_iter()
        .find(|card| card.word_id == word_id && card.card_kind == CardKind::MeaningRecall)
        .expect("persisted due card")
}

async fn read_review_log(conn: &Connection, word_id: i64) -> Vec<ReviewLogRow> {
    let mut rows = conn
        .query(
            "SELECT rating, reviewed_at, before_json, after_json
               FROM srs_review_log
              WHERE word_id = ?1 AND card_kind = 'meaning_recall'
              ORDER BY id",
            turso::params![word_id],
        )
        .await
        .unwrap();
    let mut logs = Vec::new();
    while let Some(row) = rows.next().await.unwrap() {
        logs.push(ReviewLogRow {
            rating: row.get(0).unwrap(),
            reviewed_at: row.get(1).unwrap(),
            before_json: row.get(2).unwrap(),
            after_json: row.get(3).unwrap(),
        });
    }
    logs
}

fn assert_card_matches(card: &DueCard, expected: ExpectedStep, revision: i64) {
    assert_eq!(
        card.state, expected.state,
        "state after {}",
        expected.rating_name
    );
    assert_eq!(
        card.learning_steps, expected.learning_steps,
        "learning_steps after {}",
        expected.rating_name
    );
    assert_float(card.stability, expected.stability, "stability");
    assert_float(card.difficulty, expected.difficulty, "difficulty");
    assert_eq!(card.elapsed_days, expected.elapsed_days);
    assert_eq!(card.scheduled_days, expected.scheduled_days);
    assert_eq!(card.reps, expected.reps);
    assert_eq!(card.lapses, expected.lapses);
    assert_eq!(card.last_review, Some(expected.last_review));
    assert_eq!(card.due, expected.due);
    assert_eq!(card.revision, revision);
    assert_eq!(card.schedule_epoch, 0, "non-legacy epoch must stay stable");
    assert_eq!(card.scheduler_version, SCHEDULER_VERSION);
    assert_eq!(card.params_json, PARAMS_JSON);
    assert_eq!(card.prompt_json, PROMPT_JSON);
    assert!(card.enabled);
    assert_eq!(card.legacy_status, None);
}

fn assert_float(actual: f64, expected: f64, label: &str) {
    let delta = (actual - expected).abs();
    assert!(
        delta < 0.000_000_01,
        "{label}: expected {expected}, got {actual}, delta {delta}"
    );
}

#[tokio::test]
async fn mixed_good_hard_again_easy_ts_fsrs_fixture_persists_full_card_state() {
    let (_dir, db_path, conn) = setup("mixed-trajectory.db").await;
    let added = add_to_srs_on_conn(&conn, "trajectory", MIXED_T0)
        .await
        .unwrap();
    assert_eq!(added.revision, 0);

    for (index, step) in MIXED_STEPS.iter().copied().enumerate() {
        let revision_before = index as i64;
        let outcome = apply_rating_with_operation_on_conn(
            &conn,
            "trajectory",
            CardKind::MeaningRecall,
            step.rating_code,
            &update(step),
            step.reviewed_at,
            Some(revision_before),
            &format!("mixed-{index}-{}", step.rating_name),
            &format!("mixed-fp-{index}-{}", step.rating_name),
        )
        .await
        .unwrap();
        assert_eq!(outcome.revision, revision_before + 1);
        assert_eq!(outcome.schedule_epoch, 0);
        assert!(!outcome.graduated_to_known);
        assert!(!outcome.replayed);

        let reopened = open(&db_path).await;
        let persisted = read_card(&reopened, added.word_id).await;
        assert_card_matches(&persisted, step, revision_before + 1);
    }

    let reopened = open(&db_path).await;
    let logs = read_review_log(&reopened, added.word_id).await;
    assert_eq!(logs.len(), MIXED_STEPS.len());
    for (index, step) in MIXED_STEPS.iter().copied().enumerate() {
        let log = &logs[index];
        assert_eq!(log.rating, step.rating_code);
        assert_eq!(log.reviewed_at, step.reviewed_at);
        let before: serde_json::Value = serde_json::from_str(&log.before_json).unwrap();
        let after: serde_json::Value = serde_json::from_str(&log.after_json).unwrap();
        assert_eq!(before["revision"].as_i64(), Some(index as i64));
        assert_eq!(after["revision"].as_i64(), Some(index as i64 + 1));
        assert_eq!(after["schedule_epoch"].as_i64(), Some(0));
        assert_eq!(after["learning_steps"].as_i64(), Some(step.learning_steps));
    }
}

#[tokio::test]
async fn repeated_good_ts_fsrs_fixture_does_not_persist_three_ten_minute_steps() {
    let (_dir, db_path, conn) = setup("three-good-trajectory.db").await;
    let added = add_to_srs_on_conn(&conn, "goodrun", GOOD_T0).await.unwrap();

    let mut intervals = Vec::new();
    for (index, step) in THREE_GOOD_STEPS.iter().copied().enumerate() {
        apply_rating_with_operation_on_conn(
            &conn,
            "goodrun",
            CardKind::MeaningRecall,
            step.rating_code,
            &update(step),
            step.reviewed_at,
            Some(index as i64),
            &format!("good-{index}"),
            &format!("good-fp-{index}"),
        )
        .await
        .unwrap();

        let reopened = open(&db_path).await;
        let persisted = read_card(&reopened, added.word_id).await;
        assert_card_matches(&persisted, step, index as i64 + 1);
        intervals.push(persisted.due - step.reviewed_at);
    }

    assert_eq!(intervals, vec![600_000, 172_800_000, 950_400_000]);
    assert_ne!(intervals, vec![600_000, 600_000, 600_000]);
}
