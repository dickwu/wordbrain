//! Tauri IPC entry points. Keep each handler thin; push SQL and I/O into
//! `crate::db::*` helpers.

pub mod dict;
pub mod keys;
pub mod learning;
pub mod materials;
pub mod network;
pub mod profile;
pub mod settings;
pub mod srs;
pub mod stats;
pub mod story;
pub mod usage;
pub mod words;
pub mod writing;

#[tauri::command]
pub fn ping() -> &'static str {
    "pong"
}

#[tauri::command]
pub async fn wait_for_database() -> Result<String, String> {
    crate::db::wait_ready().await?;
    crate::db::settings::storage_identity()
        .await
        .map_err(|e| format!("database identity: {e}"))
}
