//! Tauri IPC for the Writing Train surface.
//!
//! `submit_writing(target_word_id, raw_text, tiptap_json)` grades the learner's
//! sentence with `ai::ai_call` (claude-p → codex), persists the submission as a
//! `materials` row with `source_kind = 'writing_submission'`, upserts edges
//! into `word_materials` for the target plus any other recent-list lemmas the
//! learner used, and fires `register_word_use(_, 'writing_train')` once for
//! the target plus once per OTHER recent-list lemma found in `raw_text`
//! (deduped per submission).
//!
//! `source_kind` validation lives here because SQLite cannot ALTER a CHECK
//! constraint without rebuilding the table.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::ai;
use crate::db;
use crate::db::writing::{
    DiffSpan, SynonymSpan, WritingFeedback, WritingSubmissionStartInput,
    SOURCE_KIND_WRITING_SUBMISSION,
};

/// Cap on the known-list size injected into the writing-grade prompt so the
/// prompt budget stays under ~6 KB. Top-N by `freq_rank` ascending so the
/// learner's most-common known words anchor the explanation vocabulary.
const KNOWN_LIST_CAP: u32 = 2_000;

/// Trim raw text to a polite preview length when we use it as the material
/// title, matching the convention of `material-builder.ts::deriveTitle`.
const TITLE_MAX_CHARS: usize = 80;

#[derive(Debug, Deserialize)]
pub struct SubmitWritingInput {
    pub target_word_id: i64,
    pub raw_text: String,
    pub tiptap_json: String,
    #[serde(default)]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub attempt_id: Option<String>,
}

/// Internal mirror of the `writing_grade.v1` JSON schema.
#[derive(Debug, Deserialize)]
struct AiWritingResponse {
    corrected_text: String,
    #[serde(default)]
    diff_spans: Vec<DiffSpan>,
    usage_verdict: String,
    #[serde(default)]
    usage_explanation: String,
    #[serde(default)]
    synonym_spans: Vec<SynonymSpan>,
}

/// Same shape as the IPC return value but with the new usage counter on the
/// target word; serialized as the front-end's `WritingFeedbackIpc`.
#[derive(Debug, Serialize)]
struct WritingFeedbackOut {
    material_id: i64,
    corrected_text: String,
    diff_spans: Vec<DiffSpan>,
    usage_verdict: String,
    usage_explanation: String,
    synonym_spans: Vec<SynonymSpan>,
    new_usage_count: i64,
}

#[tauri::command]
pub async fn submit_writing(input: SubmitWritingInput) -> Result<WritingFeedback, String> {
    let raw_text = input.raw_text.trim().to_string();
    if raw_text.is_empty() {
        return Err("raw_text must not be empty".to_string());
    }
    if raw_text.len() > 4_000 {
        return Err("raw_text too long (cap 4000 UTF-8 bytes)".to_string());
    }

    // 1. Resolve the target word.
    let resolved = db::story::lookup_words(&[input.target_word_id])
        .await
        .map_err(|e| format!("lookup target word: {e}"))?;
    let target = resolved
        .first()
        .ok_or_else(|| format!("word_id {} not found", input.target_word_id))?;
    let target_lemma = target.1.clone();

    // 2. Detect OTHER recent-list lemmas the learner used. We pull a wide
    //    window so the +1 fires for any practice-queue lemma in the text, not
    //    only the active sidebar slice.
    let recent = db::usage::recent_practice_words(90, 200)
        .await
        .map_err(|e| format!("recent_practice_words: {e}"))?;
    let autonomous_text = autonomous_submission_text(&raw_text, &target_lemma);
    let autonomous_lower = autonomous_text.to_ascii_lowercase();
    let mut other_word_ids: Vec<i64> = Vec::new();
    let mut seen_ids: HashSet<i64> = HashSet::new();
    seen_ids.insert(target.0);
    for row in &recent {
        if row.id == target.0 {
            continue;
        }
        if seen_ids.contains(&row.id) {
            continue;
        }
        if !contains_word(&autonomous_lower, &row.lemma) {
            continue;
        }
        other_word_ids.push(row.id);
        seen_ids.insert(row.id);
    }

    // 3. Persist the original sentence, deduped usage, an unassessed attempt,
    //    and a pending operation before calling the AI. If the model fails,
    //    the user's work is still recoverable and retrying the same operation
    //    does not duplicate material or usage.
    debug_assert_eq!(SOURCE_KIND_WRITING_SUBMISSION, "writing_submission");
    let title = derive_title(&target_lemma, &raw_text);
    let total_tokens = raw_text.split_whitespace().count() as i64;
    let unique_tokens: i64 = {
        let set: HashSet<String> = raw_text
            .split_whitespace()
            .map(|w| {
                w.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_ascii_lowercase()
            })
            .filter(|s| !s.is_empty())
            .collect();
        set.len() as i64
    };

    let mut all_word_ids = vec![target.0];
    all_word_ids.extend(other_word_ids.iter().copied());
    all_word_ids.sort_unstable();
    all_word_ids.dedup();
    let mut usage_word_ids = Vec::new();
    if contains_word(&autonomous_lower, &target_lemma) {
        usage_word_ids.push(target.0);
    }
    usage_word_ids.extend(other_word_ids.iter().copied());
    usage_word_ids.sort_unstable();
    usage_word_ids.dedup();

    let operation_id = input
        .operation_id
        .unwrap_or_else(|| generated_id("writing-op"));
    let attempt_id = input
        .attempt_id
        .unwrap_or_else(|| generated_id("writing-attempt"));
    let input_fingerprint = fingerprint_parts(&[
        "writing_feedback",
        &operation_id,
        &target.0.to_string(),
        &raw_text,
        &input.tiptap_json,
    ]);

    let started = db::writing::start_writing_submission(&WritingSubmissionStartInput {
        operation_id: &operation_id,
        attempt_id: &attempt_id,
        input_fingerprint: &input_fingerprint,
        title: &title,
        raw_text: &raw_text,
        tiptap_json: &input.tiptap_json,
        target_word_id: target.0,
        word_ids: &all_word_ids,
        usage_word_ids: &usage_word_ids,
        total_tokens,
        unique_tokens,
    })
    .await
    .map_err(|e| format!("start_writing_submission: {e}"))?;

    if let Some(feedback) = started.completed_feedback {
        return Ok(feedback);
    }

    // Only a committed submission can be reported as awaiting feedback.
    // Preserve its IDs so a retry reuses the original attempt and usage.
    match grade_submission(&started, &target_lemma, &raw_text, &input_fingerprint).await {
        Ok(feedback) => Ok(feedback),
        Err(error) => Ok(WritingFeedback {
            material_id: started.material_id,
            operation_id: started.operation_id,
            attempt_id: started.attempt_id,
            new_usage_count: started.new_usage_count,
            status: "pending_feedback".into(),
            corrected_text: raw_text,
            usage_verdict: "ambiguous".into(),
            usage_explanation: error,
            diff_spans: vec![],
            synonym_spans: vec![],
        }),
    }
}

async fn grade_submission(
    started: &db::writing::WritingSubmissionStart,
    target_lemma: &str,
    raw_text: &str,
    input_fingerprint: &str,
) -> Result<WritingFeedback, String> {
    // 4. Compose + invoke the AI chain outside the DB transaction.
    let known_owned = db::writing::top_known_by_freq(KNOWN_LIST_CAP)
        .await
        .map_err(|e| format!("top_known_by_freq: {e}"))?;
    let known_refs: Vec<&str> = known_owned.iter().map(|s| s.as_str()).collect();
    let prompt = ai::prompts::writing_grade::build(target_lemma, raw_text, &known_refs);
    let schema = ai::prompts::writing_grade::schema();
    let outcome = ai::ai_call(&prompt, Some(&schema))
        .await
        .map_err(|e| format!("ai_call(writing): {e}"))?;
    let parsed = outcome
        .parsed
        .ok_or_else(|| "writing AI returned no JSON object".to_string())?;
    let resp: AiWritingResponse =
        serde_json::from_value(parsed).map_err(|e| format!("writing parse: {e}"))?;
    if !matches!(
        resp.usage_verdict.as_str(),
        "correct" | "incorrect" | "ambiguous"
    ) {
        return Err(format!(
            "writing AI returned invalid usage_verdict: {}",
            resp.usage_verdict
        ));
    }

    let feedback_payload = serde_json::json!({
        "status": "assessed",
        "original_text": &raw_text,
        "corrected_text": &resp.corrected_text,
        "diff_spans": &resp.diff_spans,
        "usage_verdict": &resp.usage_verdict,
        "usage_explanation": &resp.usage_explanation,
        "synonym_spans": &resp.synonym_spans,
        "prompt_version": ai::prompts::writing_grade::VERSION,
    });

    let feedback = WritingFeedback {
        material_id: started.material_id,
        corrected_text: resp.corrected_text,
        diff_spans: resp.diff_spans,
        usage_verdict: resp.usage_verdict,
        usage_explanation: resp.usage_explanation,
        synonym_spans: resp.synonym_spans,
        new_usage_count: started.new_usage_count,
        operation_id: started.operation_id.clone(),
        attempt_id: started.attempt_id.clone(),
        status: "completed".to_string(),
    };

    db::writing::complete_writing_feedback(
        &started.operation_id,
        input_fingerprint,
        started.material_id,
        &started.attempt_id,
        &feedback,
        &feedback_payload,
    )
    .await
    .map_err(|e| format!("complete_writing_feedback: {e}"))
}

/// True when `lemma` appears as a whole-word match in the lower-cased text.
/// Tolerant of leading/trailing punctuation but does not split inside words.
fn contains_word(lower_text: &str, lemma: &str) -> bool {
    let needle = lemma.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    for token in lower_text.split(|c: char| !c.is_alphanumeric()) {
        if token == needle {
            return true;
        }
    }
    false
}

fn autonomous_submission_text<'a>(raw_text: &'a str, target_lemma: &str) -> &'a str {
    let trimmed = raw_text.trim_start();
    let Some((prefix, rest)) = trimmed.split_once(':') else {
        return trimmed;
    };
    if prefix.trim().eq_ignore_ascii_case(target_lemma.trim()) {
        rest.trim_start()
    } else {
        trimmed
    }
}

fn derive_title(target_lemma: &str, raw_text: &str) -> String {
    let snippet = raw_text.split('\n').next().unwrap_or(raw_text).trim();
    let clipped: String = snippet.chars().take(TITLE_MAX_CHARS).collect();
    if clipped.is_empty() {
        format!("Writing · {target_lemma}")
    } else {
        format!("Writing · {target_lemma} — {clipped}")
    }
}

fn generated_id(prefix: &str) -> String {
    format!(
        "{prefix}-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    )
}

fn fingerprint_parts(parts: &[&str]) -> String {
    let mut hasher = Sha1::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

// `WritingFeedbackOut` is currently unused but kept for callers that prefer the
// flatter shape. Guard against dead-code warnings in tests.
#[allow(dead_code)]
fn _assert_writing_feedback_out_serializes(_: WritingFeedbackOut) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_word_matches_whole_words_only() {
        let text = "she felt great trepidation about the result.";
        assert!(contains_word(text, "trepidation"));
        assert!(!contains_word(text, "trepid"));
        assert!(!contains_word(text, "tion"));
    }

    #[test]
    fn contains_word_handles_punctuation_borders() {
        let text = "trepidation, she said. brilliant!";
        assert!(contains_word(text, "trepidation"));
        assert!(contains_word(text, "brilliant"));
        assert!(contains_word(text, "she"));
    }

    #[test]
    fn contains_word_rejects_empty_needle() {
        assert!(!contains_word("anything", ""));
        assert!(!contains_word("anything", "   "));
    }

    #[test]
    fn autonomous_submission_text_removes_seeded_target_prefix() {
        let text = autonomous_submission_text("trepidation: I felt nervous.", "trepidation");
        assert_eq!(text, "I felt nervous.");
        assert!(!contains_word(&text.to_ascii_lowercase(), "trepidation"));
    }

    #[test]
    fn autonomous_submission_text_keeps_real_target_later_in_sentence() {
        let text = autonomous_submission_text(
            "trepidation: I felt trepidation before the test.",
            "trepidation",
        );
        assert!(contains_word(&text.to_ascii_lowercase(), "trepidation"));
    }

    #[test]
    fn derive_title_clips_long_snippets() {
        let lemma = "trepidation";
        let raw =
            "trepidation: the night before the test she could not sleep at all and rolled around";
        let t = derive_title(lemma, raw);
        assert!(t.starts_with("Writing · trepidation — "));
        assert!(t.len() < 200);
    }

    #[test]
    fn derive_title_handles_blank_text() {
        let t = derive_title("alpha", "");
        assert_eq!(t, "Writing · alpha");
    }
}
