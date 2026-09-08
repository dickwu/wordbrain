use tempfile::TempDir;
use turso::{Builder, Connection};
use wordbrain_lib::db::schema;

#[path = "../src/db/learning_selector.rs"]
mod learning_selector;

use learning_selector::{
    merge_old_weak_context_cloze_items, select_old_weak_context_cloze_candidates_on_conn,
    OldWeakCandidateInput, OldWeakMergeOptions, SelectedCardRef,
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
    let conn = open(&dir.path().join("learning-selector.db")).await;
    schema::apply(&conn).await.expect("apply schema");
    (dir, conn)
}

async fn seed_word(conn: &Connection, id: i64, lemma: &str) {
    conn.execute(
        "INSERT INTO words (id, lemma, state, state_source, created_at, updated_at, first_seen_at) \
         VALUES (?1, ?2, 'learning', 'test', ?3, ?3, ?3)",
        turso::params![id, lemma, NOW - 120 * DAY],
    )
    .await
    .unwrap();
}

struct CardSeed<'a> {
    id: i64,
    lemma: &'a str,
    card_kind: &'a str,
    stability: f64,
    reps: i64,
    last_review: Option<i64>,
    enabled: bool,
    prompt: serde_json::Value,
}

async fn seed_card(conn: &Connection, seed: CardSeed<'_>) {
    seed_word(conn, seed.id, seed.lemma).await;
    conn.execute(
        "INSERT INTO srs_schedule \
           (word_id, card_kind, state, learning_steps, stability, difficulty, elapsed_days, scheduled_days, \
            reps, lapses, last_review, due, revision, schedule_epoch, scheduler_version, params_json, \
            prompt_json, enabled, legacy_status, created_at, updated_at) \
         VALUES (?1, ?2, 2, 0, ?3, 5.0, 0, 10, ?4, 0, ?5, ?6, 7, 0, \
            'ts-fsrs@5.4.2', '{}', ?7, ?8, NULL, ?9, ?9)",
        turso::params![
            seed.id,
            seed.card_kind,
            seed.stability,
            seed.reps,
            seed.last_review,
            NOW + 10 * DAY,
            seed.prompt.to_string(),
            if seed.enabled { 1_i64 } else { 0_i64 },
            NOW - 120 * DAY,
        ],
    )
    .await
    .unwrap();
}

async fn seed_material_sentence(conn: &Connection, word_id: i64, sentence: &str) {
    conn.execute(
        "INSERT INTO materials (id, title, source_kind, tiptap_json, raw_text, total_tokens, unique_tokens, unknown_count_at_import, created_at) \
         VALUES (?1, ?2, 'paste', '{}', ?3, 4, 4, 0, ?4)",
        turso::params![word_id + 100, format!("material-{word_id}"), sentence, NOW - DAY],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO word_materials (word_id, material_id, occurrence_count, first_position, sentence_preview) \
         VALUES (?1, ?2, 1, 0, ?3)",
        turso::params![word_id, word_id + 100, sentence],
    )
    .await
    .unwrap();
}

async fn seed_attempt(conn: &Connection, attempt_id: &str, word_id: i64, outcome: &str) {
    conn.execute(
        "INSERT INTO learning_operations (operation_id, kind, input_fingerprint, status, created_at, updated_at) \
         VALUES (?1, 'test', ?1, 'completed', ?2, ?2)",
        turso::params![format!("op-{attempt_id}"), NOW - 2 * DAY],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO practice_attempts \
           (attempt_id, operation_id, word_id, card_kind, activity, outcome, assisted, revealed_before_answer, answer_json, occurred_at) \
         VALUES (?1, ?2, ?3, 'meaning_recall', 'meaning_recall', ?4, 0, 0, '{}', ?5)",
        turso::params![attempt_id, format!("op-{attempt_id}"), word_id, outcome, NOW - 2 * DAY],
    )
    .await
    .unwrap();
}

fn selector_input() -> OldWeakCandidateInput {
    OldWeakCandidateInput {
        now_ms: NOW,
        max_candidates: 10,
        low_stability_threshold: 2.0,
        long_gap_ms: 30 * DAY,
        selected_words: vec![],
        selected_cards: vec![],
    }
}

#[tokio::test]
async fn old_weak_query_selects_enrolled_enabled_weak_without_recent_window_and_blanks_context() {
    let (_dir, conn) = setup().await;
    seed_card(
        &conn,
        CardSeed {
            id: 1,
            lemma: "resilient",
            card_kind: "meaning_recall",
            stability: 1.0,
            reps: 4,
            last_review: Some(NOW - 90 * DAY),
            enabled: true,
            prompt: serde_json::json!({
                "context": "A resilient learner recovered after the failed quiz.",
                "gloss": "able to recover quickly",
                "accepted_forms": ["resilient"]
            }),
        },
    )
    .await;
    seed_card(
        &conn,
        CardSeed {
            id: 2,
            lemma: "Mia",
            card_kind: "meaning_recall",
            stability: 1.0,
            reps: 4,
            last_review: Some(NOW - 90 * DAY),
            enabled: true,
            prompt: serde_json::json!({"context":"Mia solved it."}),
        },
    )
    .await;
    conn.execute(
        "INSERT INTO known_names (name, source, created_at, updated_at) VALUES ('Mia', 'test', ?1, ?1)",
        turso::params![NOW],
    )
    .await
    .unwrap();
    seed_card(
        &conn,
        CardSeed {
            id: 3,
            lemma: "disabled",
            card_kind: "meaning_recall",
            stability: 1.0,
            reps: 4,
            last_review: Some(NOW - 90 * DAY),
            enabled: false,
            prompt: serde_json::json!({"context":"A disabled candidate is ignored."}),
        },
    )
    .await;
    seed_word(&conn, 4, "unscheduled").await;
    seed_card(
        &conn,
        CardSeed {
            id: 5,
            lemma: "steady",
            card_kind: "meaning_recall",
            stability: 5.0,
            reps: 4,
            last_review: Some(NOW - DAY),
            enabled: true,
            prompt: serde_json::json!({"context":"A steady result."}),
        },
    )
    .await;
    seed_card(
        &conn,
        CardSeed {
            id: 6,
            lemma: "tenacious",
            card_kind: "form_recall",
            stability: 5.0,
            reps: 5,
            last_review: Some(NOW - 80 * DAY),
            enabled: true,
            prompt: serde_json::json!({"gloss":"persistent", "accepted_forms":["tenacious"]}),
        },
    )
    .await;
    seed_material_sentence(&conn, 6, "The tenacious climber kept moving upward.").await;

    let candidates = select_old_weak_context_cloze_candidates_on_conn(&conn, &selector_input())
        .await
        .unwrap();
    let lemmas: Vec<_> = candidates
        .iter()
        .map(|item| item["lemma"].as_str().unwrap())
        .collect();
    assert!(lemmas.contains(&"resilient"));
    assert!(lemmas.contains(&"tenacious"));
    assert!(!lemmas.contains(&"Mia"));
    assert!(!lemmas.contains(&"disabled"));
    assert!(!lemmas.contains(&"unscheduled"));
    assert!(!lemmas.contains(&"steady"));

    let resilient = candidates
        .iter()
        .find(|item| item["lemma"] == "resilient")
        .unwrap();
    assert_eq!(resilient["activity"], "context_cloze");
    assert!(resilient["card_kind"].is_null());
    assert!(resilient["expected_revision"].is_null());
    assert_eq!(resilient["prompt"]["source"], "context");
    let cloze = resilient["prompt"]["cloze_text"].as_str().unwrap();
    assert!(cloze.contains("_____"));
    assert!(!cloze.to_lowercase().contains("resilient"));

    let tenacious = candidates
        .iter()
        .find(|item| item["lemma"] == "tenacious")
        .unwrap();
    assert_eq!(tenacious["prompt"]["source"], "material_sentence");
    assert_eq!(tenacious["card_snapshot"]["card_kind"], "form_recall");
    let cloze = tenacious["prompt"]["cloze_text"].as_str().unwrap();
    assert!(cloze.contains("_____"));
    assert!(!cloze.to_lowercase().contains("tenacious"));
}

#[tokio::test]
async fn old_weak_query_uses_focus_gloss_without_target_when_context_missing() {
    let (_dir, conn) = setup().await;
    seed_card(
        &conn,
        CardSeed {
            id: 10,
            lemma: "nimble",
            card_kind: "meaning_recall",
            stability: 1.5,
            reps: 3,
            last_review: Some(NOW - 45 * DAY),
            enabled: true,
            prompt: serde_json::json!({
                "focus_gloss": "quick and light in movement",
                "accepted_forms": ["nimble"]
            }),
        },
    )
    .await;

    let candidates = select_old_weak_context_cloze_candidates_on_conn(&conn, &selector_input())
        .await
        .unwrap();
    let nimble = candidates
        .iter()
        .find(|item| item["lemma"] == "nimble")
        .unwrap();
    assert_eq!(nimble["prompt"]["mode"], "focus_gloss");
    assert_eq!(nimble["prompt"]["target_hidden"], true);
    assert_eq!(
        nimble["prompt"]["focus_gloss"],
        "quick and light in movement"
    );
    assert!(!nimble["prompt"]["cloze_text"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .contains("nimble"));
}

#[tokio::test]
async fn old_weak_query_accepts_prior_failure_even_without_prior_fsrs_reps() {
    let (_dir, conn) = setup().await;
    seed_card(
        &conn,
        CardSeed {
            id: 11,
            lemma: "precise",
            card_kind: "meaning_recall",
            stability: 8.0,
            reps: 0,
            last_review: Some(NOW - DAY),
            enabled: true,
            prompt: serde_json::json!({"context":"A precise answer solved the issue."}),
        },
    )
    .await;
    conn.execute(
        "UPDATE srs_schedule SET state = 1 WHERE word_id = 11 AND card_kind = 'meaning_recall'",
        (),
    )
    .await
    .unwrap();
    seed_attempt(&conn, "a-precise", 11, "incorrect").await;

    let candidates = select_old_weak_context_cloze_candidates_on_conn(&conn, &selector_input())
        .await
        .unwrap();
    let precise = candidates
        .iter()
        .find(|item| item["lemma"] == "precise")
        .unwrap();
    assert!(precise["weakness_reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason == "prior_attempt_failure"));
}

#[tokio::test]
async fn merge_reserves_one_weak_per_five_non_new_caps_two_and_respects_budget() {
    let existing: Vec<_> = (1..=10)
        .map(|id| due_item(id, "overdue_review", 30_000))
        .collect();
    let candidates = vec![weak_item(101), weak_item(102), weak_item(103)];
    let result = merge_old_weak_context_cloze_items(
        existing.clone(),
        candidates.clone(),
        &OldWeakMergeOptions {
            session_minutes: 7,
            max_old_weak_per_session: 2,
            cadence_non_new: 5,
            old_weak_estimated_ms: 60_000,
        },
    )
    .unwrap();
    let merged = result.items.as_array().unwrap();
    assert_eq!(result.inserted_old_weak, 2);
    assert_eq!(result.final_estimated_ms, 420_000);
    assert_eq!(merged.len(), 12);
    assert_eq!(merged[5]["activity"], "context_cloze");
    assert_eq!(merged[11]["activity"], "context_cloze");

    let result = merge_old_weak_context_cloze_items(
        existing,
        candidates,
        &OldWeakMergeOptions {
            session_minutes: 6,
            max_old_weak_per_session: 2,
            cadence_non_new: 5,
            old_weak_estimated_ms: 60_000,
        },
    )
    .unwrap();
    assert_eq!(result.inserted_old_weak, 1);
    assert_eq!(result.final_estimated_ms, 360_000);
    assert_eq!(result.items.as_array().unwrap().len(), 11);

    let short_existing: Vec<_> = (1..=4)
        .map(|id| due_item(id, "overdue_review", 30_000))
        .collect();
    let result = merge_old_weak_context_cloze_items(
        short_existing,
        vec![weak_item(201)],
        &OldWeakMergeOptions {
            session_minutes: 10,
            max_old_weak_per_session: 2,
            cadence_non_new: 5,
            old_weak_estimated_ms: 60_000,
        },
    )
    .unwrap();
    assert_eq!(result.inserted_old_weak, 0);
    assert_eq!(result.items.as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn merge_excludes_already_selected_word_or_card_duplicates() {
    let existing: Vec<_> = (1..=5)
        .map(|id| due_item(id, "overdue_review", 30_000))
        .collect();
    let result = merge_old_weak_context_cloze_items(
        existing,
        vec![weak_item(1), weak_item(50)],
        &OldWeakMergeOptions {
            session_minutes: 5,
            max_old_weak_per_session: 2,
            cadence_non_new: 5,
            old_weak_estimated_ms: 60_000,
        },
    )
    .unwrap();
    let merged = result.items.as_array().unwrap();
    assert_eq!(result.inserted_old_weak, 1);
    assert_eq!(result.skipped_duplicates, 1);
    assert_eq!(merged.last().unwrap()["word_id"], 50);
}

#[tokio::test]
async fn candidate_query_excludes_selected_words_and_cards() {
    let (_dir, conn) = setup().await;
    for (id, lemma) in [(20, "selectword"), (21, "selectcard"), (22, "available")] {
        seed_card(
            &conn,
            CardSeed {
                id,
                lemma,
                card_kind: "meaning_recall",
                stability: 1.0,
                reps: 4,
                last_review: Some(NOW - 60 * DAY),
                enabled: true,
                prompt: serde_json::json!({"context": format!("A {lemma} example remains.")}),
            },
        )
        .await;
    }
    let mut input = selector_input();
    input.selected_words = vec![20];
    input.selected_cards = vec![SelectedCardRef {
        word_id: 21,
        card_kind: Some("meaning_recall".into()),
    }];

    let candidates = select_old_weak_context_cloze_candidates_on_conn(&conn, &input)
        .await
        .unwrap();
    let lemmas: Vec<_> = candidates
        .iter()
        .map(|item| item["lemma"].as_str().unwrap())
        .collect();
    assert_eq!(lemmas, vec!["available"]);
}

fn due_item(word_id: i64, reason: &str, estimated_ms: i64) -> serde_json::Value {
    serde_json::json!({
        "item_id": format!("due-{word_id}"),
        "attempt_id": format!("attempt-due-{word_id}"),
        "word_id": word_id,
        "lemma": format!("word-{word_id}"),
        "card_kind": "meaning_recall",
        "activity": "meaning_recall",
        "reason": reason,
        "expected_revision": 1,
        "estimated_ms": estimated_ms,
        "status": "pending",
        "card_snapshot": {"word_id": word_id, "card_kind": "meaning_recall"}
    })
}

fn weak_item(word_id: i64) -> serde_json::Value {
    serde_json::json!({
        "item_id": format!("weak-{word_id}"),
        "attempt_id": format!("attempt-weak-{word_id}"),
        "word_id": word_id,
        "lemma": format!("weak-{word_id}"),
        "card_kind": serde_json::Value::Null,
        "activity": "context_cloze",
        "reason": "old_weak",
        "expected_revision": serde_json::Value::Null,
        "estimated_ms": 60_000,
        "status": "pending",
        "card_snapshot": {"word_id": word_id, "card_kind": "meaning_recall"},
        "prompt": {"kind":"context_cloze", "cloze_text":"_____"}
    })
}
