//! Key-value settings helpers. Values are stored as raw JSON strings so the
//! frontend can round-trip arbitrary shapes.

use super::{get_connection, now_ms, DbResult};

pub async fn get(key: &str) -> DbResult<Option<String>> {
    let conn = get_connection()?.lock().await;
    let mut rows = conn
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            turso::params![key],
        )
        .await?;
    if let Some(row) = rows.next().await? {
        Ok(Some(row.get::<String>(0)?))
    } else {
        Ok(None)
    }
}

pub async fn set(key: &str, value: &str) -> DbResult<()> {
    let conn = get_connection()?.lock().await;
    let now = now_ms();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        turso::params![key, value, now],
    )
    .await?;
    Ok(())
}

/// Bind recoverable webview drafts to this database, including isolated dev profiles.
pub async fn storage_identity() -> DbResult<String> {
    let conn = get_connection()?.lock().await;
    storage_identity_on_conn(&conn).await
}

async fn storage_identity_on_conn(conn: &turso::Connection) -> DbResult<String> {
    let candidate = format!(
        "{:x}-{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos(),
        std::process::id()
    );
    conn.execute(
        "INSERT OR IGNORE INTO settings (key, value, updated_at) VALUES ('recovery_storage_identity', ?1, ?2)",
        turso::params![candidate, now_ms()],
    ).await?;
    let mut rows = conn
        .query(
            "SELECT value FROM settings WHERE key = 'recovery_storage_identity'",
            (),
        )
        .await?;
    let row = rows
        .next()
        .await?
        .ok_or("missing recovery storage identity")?;
    Ok(row.get::<String>(0)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn recovery_identity_is_stable_and_distinct_for_another_database() {
        let db = turso::Builder::new_local(":memory:").build().await.unwrap();
        let conn = db.connect().unwrap();
        crate::db::schema::apply(&conn).await.unwrap();
        let identity = storage_identity_on_conn(&conn).await.unwrap();
        assert_eq!(identity, storage_identity_on_conn(&conn).await.unwrap());
        let other = turso::Builder::new_local(":memory:").build().await.unwrap();
        let other_conn = other.connect().unwrap();
        crate::db::schema::apply(&other_conn).await.unwrap();
        assert_ne!(
            identity,
            storage_identity_on_conn(&other_conn).await.unwrap()
        );
    }
}
