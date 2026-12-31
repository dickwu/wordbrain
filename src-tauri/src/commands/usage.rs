//! Learning words for Story and Writing, ordered by least practice first.
//! Submission transactions own all usage writes.

use crate::db;

/// Legacy IPC for older clients only. Story and Writing submissions already
/// record usage atomically, so calling this too would count the attempt twice.
#[tauri::command]
pub async fn register_word_use(word_id: i64, surface: String) -> Result<u32, String> {
    db::usage::register_word_use(word_id, &surface)
        .await
        .map_err(|e| format!("register word use: {e}"))
}

#[tauri::command]
pub async fn recent_practice_words(
    limit: Option<u32>,
) -> Result<Vec<db::usage::RecentWord>, String> {
    let cap = limit.filter(|n| *n > 0).unwrap_or(50);
    db::usage::recent_practice_words(cap)
        .await
        .map_err(|e| format!("recent practice words: {e}"))
}
