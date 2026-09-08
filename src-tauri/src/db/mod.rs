//! Turso SQLite connection + schema bootstrap for WordBrain.
//!
//! Single globally-shared `turso::Connection` guarded by a tokio Mutex. The
//! connection is opened once on app start at
//! `<app_data_dir>/wordbrain.db`; schema creation is idempotent.
//!
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::Result;
use tauri::{AppHandle, Manager};
use tokio::sync::{Mutex, Notify};
use turso::{Builder, Connection};

pub mod learning;
pub mod learning_policy;
pub mod learning_selector;
pub mod lookup_history;
pub mod materials;
pub mod migrations;
pub mod names;
pub mod network;
pub mod profile;
pub mod schema;
pub mod settings;
pub mod srs;
pub mod stats;
pub mod story;
pub mod usage;
pub mod words;
pub mod writing;

pub type DbResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

static DB_CONNECTION: OnceLock<Mutex<Connection>> = OnceLock::new();
static DB_READY: OnceLock<Mutex<DbInitState>> = OnceLock::new();
static DB_READY_NOTIFY: OnceLock<Notify> = OnceLock::new();

#[derive(Debug, Clone)]
enum DbInitState {
    Pending,
    Complete(Result<(), String>),
}

/// Return the shared connection, or an error if `init` has not run yet.
pub fn get_connection() -> DbResult<&'static Mutex<Connection>> {
    if let Some(status) = DB_READY.get() {
        if let Ok(status) = status.try_lock() {
            if let DbInitState::Complete(Err(message)) = &*status {
                return Err(format!("wordbrain db init failed: {message}").into());
            }
        }
    }
    DB_CONNECTION
        .get()
        .ok_or_else(|| "wordbrain db not initialised".into())
}

pub fn prepare_init() {
    DB_READY.get_or_init(|| Mutex::new(DbInitState::Pending));
    DB_READY_NOTIFY.get_or_init(Notify::new);
}

pub async fn wait_ready() -> Result<(), String> {
    prepare_init();
    loop {
        let notified = DB_READY_NOTIFY
            .get()
            .expect("db ready notify initialized")
            .notified();
        let status = DB_READY
            .get()
            .expect("db ready state initialized")
            .lock()
            .await
            .clone();
        match status {
            DbInitState::Pending => notified.await,
            DbInitState::Complete(result) => return result,
        }
    }
}

/// Ensure `<app_data_dir>/` exists, open the SQLite file, apply schema.
pub async fn init(app: &AppHandle) -> Result<()> {
    let app_dir = data_dir(app)?;
    init_at_dir(&app_dir).await
}

pub async fn init_at_dir(app_dir: &Path) -> Result<()> {
    prepare_init();
    let ready = DB_READY.get().expect("db ready state initialized");
    {
        let mut status = ready.lock().await;
        *status = DbInitState::Pending;
    }

    let result = init_at_dir_inner(app_dir).await;
    let mut status = ready.lock().await;
    *status = DbInitState::Complete(result.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    DB_READY_NOTIFY
        .get()
        .expect("db ready notify initialized")
        .notify_waiters();
    result
}

async fn init_at_dir_inner(app_dir: &Path) -> Result<()> {
    tokio::fs::create_dir_all(app_dir).await?;
    let report = migrations::ensure_versioned_database(app_dir)
        .await
        .map_err(|e| anyhow::anyhow!("prepare db: {e}"))?;
    log::info!("WordBrain db: {}", report.path.display());
    if report.migrated_from_legacy {
        log::info!("Migrated legacy WordBrain db to {}", report.path.display());
    }

    let db = Builder::new_local(report.path.to_str().expect("utf-8 db path"))
        .build()
        .await
        .map_err(|e| anyhow::anyhow!("open db: {e}"))?;
    let conn = db
        .connect()
        .map_err(|e| anyhow::anyhow!("connect db: {e}"))?;

    // Baseline pragmas — ignore errors (some return result rows which `execute`
    // does not like, but that is not fatal).
    let _ = conn.execute("PRAGMA foreign_keys = ON;", ()).await;
    let _ = conn.execute("PRAGMA journal_mode = WAL;", ()).await;
    let _ = conn.execute("PRAGMA synchronous = NORMAL;", ()).await;
    let _ = conn.execute("PRAGMA cache_size = -64000;", ()).await;
    let _ = conn.execute("PRAGMA temp_store = MEMORY;", ()).await;

    schema::apply(&conn)
        .await
        .map_err(|e| anyhow::anyhow!("apply schema: {e}"))?;

    DB_CONNECTION
        .set(Mutex::new(conn))
        .map_err(|_| anyhow::anyhow!("wordbrain db already initialised"))?;

    Ok(())
}

fn data_dir(app: &AppHandle) -> Result<PathBuf> {
    #[cfg(debug_assertions)]
    if let Ok(path) = std::env::var("WORDBRAIN_DATA_DIR") {
        if !path.trim().is_empty() {
            return Ok(PathBuf::from(path));
        }
    }

    app.path()
        .app_data_dir()
        .map_err(|e| anyhow::anyhow!("resolving app data dir: {e}"))
}

/// Milliseconds since the unix epoch, the canonical WordBrain timestamp unit.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
