//! Learning-plan selector helpers that are safe to wire into `db::learning`.
//!
//! This module is intentionally standalone for the Q03 handoff: root can
//! register it with `pub mod learning_selector;` and lane B can call the two
//! public helpers without changing the existing due-card builder first.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use turso::{Connection, Row};

pub type SelectorResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const DEFAULT_LOW_STABILITY: f64 = 2.0;
const DEFAULT_LONG_GAP_MS: i64 = 30 * 86_400_000;
const DEFAULT_MAX_CANDIDATES: usize = 16;
const DEFAULT_CADENCE_NON_NEW: usize = 5;
const DEFAULT_MAX_OLD_WEAK_PER_SESSION: usize = 2;
const DEFAULT_CONTEXT_CLOZE_MS: i64 = 60_000;
const DEFAULT_RECALL_MS: i64 = 30_000;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct OldWeakCandidateInput {
    pub now_ms: i64,
    #[serde(default = "default_max_candidates")]
    pub max_candidates: usize,
    #[serde(default = "default_low_stability")]
    pub low_stability_threshold: f64,
    #[serde(default = "default_long_gap_ms")]
    pub long_gap_ms: i64,
    #[serde(default)]
    pub selected_words: Vec<i64>,
    #[serde(default)]
    pub selected_cards: Vec<SelectedCardRef>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub struct SelectedCardRef {
    pub word_id: i64,
    pub card_kind: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct OldWeakMergeOptions {
    pub session_minutes: i64,
    #[serde(default = "default_max_old_weak_per_session")]
    pub max_old_weak_per_session: usize,
    #[serde(default = "default_cadence_non_new")]
    pub cadence_non_new: usize,
    #[serde(default = "default_context_cloze_ms")]
    pub old_weak_estimated_ms: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct OldWeakMergeResult {
    pub items: Value,
    pub inserted_old_weak: usize,
    pub skipped_duplicates: usize,
    pub budget_ms: i64,
    pub existing_estimated_ms: i64,
    pub final_estimated_ms: i64,
}

pub async fn select_old_weak_context_cloze_candidates_on_conn(
    conn: &Connection,
    input: &OldWeakCandidateInput,
) -> SelectorResult<Vec<Value>> {
    if input.max_candidates == 0 {
        return Ok(Vec::new());
    }

    let selected_words: HashSet<i64> = input.selected_words.iter().copied().collect();
    let selected_cards: HashSet<(i64, String)> = input
        .selected_cards
        .iter()
        .filter_map(|card| {
            card.card_kind
                .as_ref()
                .map(|kind| (card.word_id, kind.clone()))
        })
        .collect();
    let cutoff_ms = input.now_ms - input.long_gap_ms.max(0);
    let query_limit = ((input.max_candidates + selected_words.len() + selected_cards.len()) * 4)
        .max(input.max_candidates)
        .min(i64::MAX as usize) as i64;

    let mut rows = conn
        .query(
            "SELECT s.word_id, w.lemma, s.card_kind, s.state, s.learning_steps, s.stability, \
                    s.difficulty, s.elapsed_days, s.scheduled_days, s.reps, s.lapses, \
                    s.last_review, s.due, s.revision, s.schedule_epoch, s.scheduler_version, \
                    s.params_json, COALESCE(s.prompt_json, '{}'), s.enabled, s.legacy_status, \
                    s.created_at, s.updated_at, w.first_seen_at, w.created_at, \
                    EXISTS( \
                      SELECT 1 FROM practice_attempts pa \
                       WHERE pa.word_id = s.word_id \
                         AND lower(pa.outcome) IN ('incorrect','again','failed','failure') \
                    ) AS has_failed_attempt, \
                    (SELECT MAX(pa.occurred_at) FROM practice_attempts pa WHERE pa.word_id = s.word_id) AS last_attempt_at \
               FROM srs_schedule s \
               JOIN words w ON w.id = s.word_id \
              WHERE s.enabled = 1 \
                AND s.state <> 0 \
                AND COALESCE(s.legacy_status, '') <> 'needs_rebaseline' \
                AND NOT EXISTS ( \
                  SELECT 1 FROM known_names kn WHERE lower(kn.name) = lower(w.lemma) \
                ) \
                AND ( \
                  s.stability <= ?1 \
                  OR COALESCE((SELECT MAX(pa.occurred_at) FROM practice_attempts pa WHERE pa.word_id = s.word_id), s.last_review, s.created_at, w.first_seen_at, w.created_at, 0) <= ?2 \
                  OR EXISTS( \
                    SELECT 1 FROM practice_attempts pa \
                     WHERE pa.word_id = s.word_id \
                       AND lower(pa.outcome) IN ('incorrect','again','failed','failure') \
                  ) \
                ) \
              ORDER BY has_failed_attempt DESC, \
                       COALESCE(last_attempt_at, s.last_review, s.created_at, w.first_seen_at, w.created_at, 0) ASC, \
                       s.stability ASC, s.word_id ASC, s.card_kind ASC \
              LIMIT ?3",
            turso::params![input.low_stability_threshold, cutoff_ms, query_limit],
        )
        .await?;

    let mut candidates = Vec::new();
    while let Some(row) = rows.next().await? {
        let word_id: i64 = row.get(0)?;
        let card_kind: String = row.get(2)?;
        if selected_words.contains(&word_id)
            || selected_cards.contains(&(word_id, card_kind.clone()))
        {
            continue;
        }
        let item =
            build_candidate_item(conn, &row, cutoff_ms, input.low_stability_threshold).await?;
        candidates.push(item);
        if candidates.len() >= input.max_candidates {
            break;
        }
    }

    Ok(candidates)
}

pub fn merge_old_weak_context_cloze_items(
    existing_items: Vec<Value>,
    candidates: Vec<Value>,
    options: &OldWeakMergeOptions,
) -> SelectorResult<OldWeakMergeResult> {
    let budget_ms = options.session_minutes.max(1) * 60_000;
    let cadence = options.cadence_non_new.max(1);
    let per_item_ms = options.old_weak_estimated_ms.max(1);
    let existing_estimated_ms: i64 = existing_items.iter().map(estimated_ms).sum();
    let non_new_count = existing_items
        .iter()
        .filter(|item| item.get("reason").and_then(Value::as_str) != Some("new_target"))
        .count();
    let reserved_slots = non_new_count / cadence;
    let max_insertions = reserved_slots.min(options.max_old_weak_per_session);

    let mut selected_words = HashSet::new();
    let mut selected_cards = HashSet::new();
    collect_selected_refs(&existing_items, &mut selected_words, &mut selected_cards);

    let mut inserted = Vec::new();
    let mut skipped_duplicates = 0;
    let mut current_estimated_ms = existing_estimated_ms;
    for candidate in candidates {
        if inserted.len() >= max_insertions {
            break;
        }
        let word_id = candidate.get("word_id").and_then(Value::as_i64);
        let schedule_card_kind = candidate
            .get("card_snapshot")
            .and_then(|card| card.get("card_kind"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                candidate
                    .get("card_kind")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        let duplicate = word_id.is_some_and(|id| selected_words.contains(&id))
            || word_id
                .zip(schedule_card_kind.as_ref())
                .is_some_and(|(id, kind)| selected_cards.contains(&(id, kind.clone())));
        if duplicate {
            skipped_duplicates += 1;
            continue;
        }
        if current_estimated_ms + per_item_ms > budget_ms {
            break;
        }
        if let Some(id) = word_id {
            selected_words.insert(id);
            if let Some(kind) = schedule_card_kind {
                selected_cards.insert((id, kind));
            }
        }
        current_estimated_ms += per_item_ms;
        inserted.push(candidate);
    }

    let inserted_old_weak = inserted.len();
    let merged = interleave_after_cadence(existing_items, inserted, cadence);
    Ok(OldWeakMergeResult {
        items: Value::Array(merged),
        inserted_old_weak,
        skipped_duplicates,
        budget_ms,
        existing_estimated_ms,
        final_estimated_ms: current_estimated_ms,
    })
}

async fn build_candidate_item(
    conn: &Connection,
    row: &Row,
    long_gap_cutoff_ms: i64,
    low_stability_threshold: f64,
) -> SelectorResult<Value> {
    let word_id: i64 = row.get(0)?;
    let lemma: String = row.get(1)?;
    let card_kind: String = row.get(2)?;
    let state: i64 = row.get(3)?;
    let learning_steps: i64 = row.get(4)?;
    let stability: f64 = row.get(5)?;
    let difficulty: f64 = row.get(6)?;
    let elapsed_days: i64 = row.get(7)?;
    let scheduled_days: i64 = row.get(8)?;
    let reps: i64 = row.get(9)?;
    let lapses: i64 = row.get(10)?;
    let last_review = nullable_i64(row, 11)?;
    let due: i64 = row.get(12)?;
    let revision: i64 = row.get(13)?;
    let schedule_epoch: i64 = row.get(14)?;
    let scheduler_version: String = row.get(15)?;
    let params_json: String = row.get(16)?;
    let prompt_raw: String = row.get(17)?;
    let enabled: i64 = row.get(18)?;
    let legacy_status = nullable_string(row, 19)?;
    let created_at: i64 = row.get(20)?;
    let updated_at: i64 = row.get(21)?;
    let first_seen_at = nullable_i64(row, 22)?;
    let word_created_at: i64 = row.get(23)?;
    let has_failed_attempt: i64 = row.get(24)?;
    let last_attempt_at = nullable_i64(row, 25)?;

    let prompt_json: Value = serde_json::from_str(&prompt_raw).unwrap_or_else(|_| json!({}));
    let material_context = material_context_on_conn(conn, word_id).await?;
    let prompt = context_cloze_prompt(&prompt_json, material_context.as_ref(), &lemma);
    let weakness_reasons = weakness_reasons(
        stability,
        has_failed_attempt != 0,
        last_attempt_at.or(last_review).unwrap_or(created_at),
        long_gap_cutoff_ms,
        low_stability_threshold,
    );
    let card = json!({
        "word_id": word_id,
        "lemma": lemma,
        "card_kind": card_kind,
        "state": state,
        "learning_steps": learning_steps,
        "stability": stability,
        "difficulty": difficulty,
        "elapsed_days": elapsed_days,
        "scheduled_days": scheduled_days,
        "reps": reps,
        "lapses": lapses,
        "last_review": last_review,
        "due": due,
        "revision": revision,
        "schedule_epoch": schedule_epoch,
        "scheduler_version": scheduler_version,
        "params_json": params_json,
        "prompt_json": prompt_raw,
        "enabled": enabled != 0,
        "legacy_status": legacy_status,
        "created_at": created_at,
        "updated_at": updated_at,
        "first_seen_at": first_seen_at,
        "word_created_at": word_created_at,
    });
    let anchor = last_attempt_at.or(last_review).unwrap_or(due);
    Ok(json!({
        "item_id": format!("oldweak:{word_id}:{card_kind}:{revision}:{anchor}"),
        "attempt_id": format!("attempt:oldweak:{word_id}:{card_kind}:{revision}:{anchor}"),
        "word_id": word_id,
        "lemma": lemma,
        "card_kind": Value::Null,
        "activity": "context_cloze",
        "reason": "old_weak",
        "weakness_reasons": weakness_reasons,
        "expected_revision": Value::Null,
        "due": due,
        "estimated_ms": DEFAULT_CONTEXT_CLOZE_MS,
        "prompt": prompt,
        "prompt_snapshot": prompt,
        "status": "pending",
        "card_snapshot": card,
    }))
}

fn context_cloze_prompt(
    prompt_json: &Value,
    material: Option<&MaterialContext>,
    lemma: &str,
) -> Value {
    let accepted_forms = accepted_forms(prompt_json, lemma);
    if let Some((source, sentence)) = saved_context(prompt_json) {
        return json!({
            "kind": "context_cloze",
            "mode": "sentence_cloze",
            "source": source,
            "cloze_text": blank_targets(&sentence, &accepted_forms),
            "target_hidden": true,
            "answer_snapshot": answer_snapshot(prompt_json, &accepted_forms),
        });
    }
    if let Some(material) = material {
        return json!({
            "kind": "context_cloze",
            "mode": "sentence_cloze",
            "source": "material_sentence",
            "material_id": material.material_id,
            "material_title": material.material_title,
            "cloze_text": blank_targets(&material.sentence, &accepted_forms),
            "target_hidden": true,
            "answer_snapshot": answer_snapshot(prompt_json, &accepted_forms),
        });
    }
    json!({
        "kind": "context_cloze",
        "mode": "focus_gloss",
        "source": "focus_gloss",
        "cloze_text": "Use the meaning clue to recall the hidden word.",
        "focus_gloss": focus_gloss(prompt_json),
        "target_hidden": true,
        "answer_snapshot": answer_snapshot(prompt_json, &accepted_forms),
    })
}

async fn material_context_on_conn(
    conn: &Connection,
    word_id: i64,
) -> SelectorResult<Option<MaterialContext>> {
    let mut rows = conn
        .query(
            "SELECT wm.sentence_preview, wm.material_id, m.title \
               FROM word_materials wm \
               JOIN materials m ON m.id = wm.material_id \
              WHERE wm.word_id = ?1 \
                AND wm.sentence_preview IS NOT NULL \
                AND trim(wm.sentence_preview) <> '' \
              ORDER BY m.created_at DESC, wm.material_id DESC \
              LIMIT 1",
            turso::params![word_id],
        )
        .await?;
    Ok(if let Some(row) = rows.next().await? {
        Some(MaterialContext {
            sentence: row.get(0)?,
            material_id: row.get(1)?,
            material_title: row.get(2)?,
        })
    } else {
        None
    })
}

#[derive(Debug, Clone)]
struct MaterialContext {
    sentence: String,
    material_id: i64,
    material_title: String,
}

fn saved_context(prompt_json: &Value) -> Option<(&'static str, String)> {
    for key in ["saved_context", "context", "context_sentence", "sentence"] {
        if let Some(value) = prompt_json.get(key).and_then(Value::as_str) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some((key, trimmed.to_string()));
            }
        }
    }
    prompt_json
        .get("focus_sense")
        .and_then(|value| value.get("context"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| ("focus_sense.context", value.to_string()))
}

fn accepted_forms(prompt_json: &Value, lemma: &str) -> Vec<String> {
    let mut forms = Vec::new();
    forms.push(lemma.to_string());
    if let Some(values) = prompt_json.get("accepted_forms").and_then(Value::as_array) {
        for value in values {
            if let Some(form) = value.as_str() {
                let form = form.trim();
                if !form.is_empty()
                    && !forms
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(form))
                {
                    forms.push(form.to_string());
                }
            }
        }
    }
    forms.sort_by_key(|form| std::cmp::Reverse(form.len()));
    forms
}

fn answer_snapshot(prompt_json: &Value, accepted_forms: &[String]) -> Value {
    json!({
        "accepted_forms": accepted_forms,
        "gloss": prompt_json.get("gloss").cloned().or_else(|| prompt_json.get("focus_gloss").cloned()),
        "prompt_version": prompt_json.get("prompt_version").cloned(),
        "focus_sense": prompt_json.get("focus_sense").cloned(),
    })
}

fn focus_gloss(prompt_json: &Value) -> Value {
    prompt_json
        .get("focus_gloss")
        .cloned()
        .or_else(|| prompt_json.get("gloss").cloned())
        .or_else(|| {
            prompt_json
                .get("focus_sense")
                .and_then(|focus| focus.get("gloss"))
                .cloned()
        })
        .unwrap_or_else(|| json!("Meaning clue unavailable; recall from prior study context."))
}

fn blank_targets(sentence: &str, forms: &[String]) -> String {
    let mut output = sentence.to_string();
    for form in forms {
        output = blank_one_form(&output, form);
    }
    output
}

fn blank_one_form(sentence: &str, form: &str) -> String {
    if form.trim().is_empty() {
        return sentence.to_string();
    }
    let lower_sentence = sentence.to_ascii_lowercase();
    let lower_form = form.to_ascii_lowercase();
    let mut replacements = Vec::new();
    let mut offset = 0;
    while let Some(relative) = lower_sentence[offset..].find(&lower_form) {
        let start = offset + relative;
        let end = start + lower_form.len();
        if is_boundary(&lower_sentence, start, end) {
            replacements.push((start, end));
        }
        offset = end;
        if offset >= lower_sentence.len() {
            break;
        }
    }
    if replacements.is_empty() {
        return sentence.to_string();
    }
    let mut output = String::with_capacity(sentence.len());
    let mut cursor = 0;
    for (start, end) in replacements {
        if start >= cursor {
            output.push_str(&sentence[cursor..start]);
            output.push_str("_____");
            cursor = end;
        }
    }
    output.push_str(&sentence[cursor..]);
    output
}

fn is_boundary(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '\''
}

fn weakness_reasons(
    stability: f64,
    has_failed_attempt: bool,
    practiced_anchor_ms: i64,
    long_gap_cutoff_ms: i64,
    low_stability_threshold: f64,
) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    if has_failed_attempt {
        reasons.push("prior_attempt_failure");
    }
    if stability <= low_stability_threshold {
        reasons.push("low_stability");
    }
    if practiced_anchor_ms <= long_gap_cutoff_ms {
        reasons.push("long_gap");
    }
    reasons
}

fn collect_selected_refs(
    items: &[Value],
    words: &mut HashSet<i64>,
    cards: &mut HashSet<(i64, String)>,
) {
    for item in items {
        if let Some(word_id) = item.get("word_id").and_then(Value::as_i64) {
            words.insert(word_id);
            if let Some(card_kind) = item.get("card_kind").and_then(Value::as_str) {
                cards.insert((word_id, card_kind.to_string()));
            }
            if let Some(card_kind) = item
                .get("card_snapshot")
                .and_then(|card| card.get("card_kind"))
                .and_then(Value::as_str)
            {
                cards.insert((word_id, card_kind.to_string()));
            }
        }
    }
}

fn interleave_after_cadence(
    existing_items: Vec<Value>,
    mut inserted: Vec<Value>,
    cadence: usize,
) -> Vec<Value> {
    if inserted.is_empty() {
        return existing_items;
    }
    let mut merged = Vec::with_capacity(existing_items.len() + inserted.len());
    let mut non_new_seen = 0;
    let mut inserted_index = 0;
    for item in existing_items {
        let is_non_new = item.get("reason").and_then(Value::as_str) != Some("new_target");
        merged.push(item);
        if is_non_new {
            non_new_seen += 1;
            if non_new_seen % cadence == 0 && inserted_index < inserted.len() {
                merged.push(inserted[inserted_index].take());
                inserted_index += 1;
            }
        }
    }
    for item in inserted.into_iter().skip(inserted_index) {
        merged.push(item);
    }
    merged
}

fn estimated_ms(item: &Value) -> i64 {
    item.get("estimated_ms")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_RECALL_MS)
}

fn nullable_i64(row: &Row, index: usize) -> SelectorResult<Option<i64>> {
    row.get::<Option<i64>>(index).map_err(Into::into)
}

fn nullable_string(row: &Row, index: usize) -> SelectorResult<Option<String>> {
    row.get::<Option<String>>(index).map_err(Into::into)
}

fn default_max_candidates() -> usize {
    DEFAULT_MAX_CANDIDATES
}

fn default_low_stability() -> f64 {
    DEFAULT_LOW_STABILITY
}

fn default_long_gap_ms() -> i64 {
    DEFAULT_LONG_GAP_MS
}

fn default_cadence_non_new() -> usize {
    DEFAULT_CADENCE_NON_NEW
}

fn default_max_old_weak_per_session() -> usize {
    DEFAULT_MAX_OLD_WEAK_PER_SESSION
}

fn default_context_cloze_ms() -> i64 {
    DEFAULT_CONTEXT_CLOZE_MS
}
