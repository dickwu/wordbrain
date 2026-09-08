#[path = "../src/db/learning_policy.rs"]
mod learning_policy;

use tempfile::TempDir;
use turso::{Builder, Connection};

use learning_policy::{
    first_review_count_key, load_or_initialize_policy_on_conn, read_first_review_quota_on_conn,
    record_first_actual_review_on_conn, LATEST_OBSERVED_DAY_SETTING_KEY, MAX_DAILY_FIRST_REVIEWS,
    TIMEZONE_SETTING_KEY,
};

const NOW: i64 = 1_800_000_000_000;

async fn open(path: &std::path::Path) -> Connection {
    let db = Builder::new_local(path.to_str().expect("utf8 db path"))
        .build()
        .await
        .expect("build turso db");
    let conn = db.connect().expect("connect turso db");
    wordbrain_lib::db::schema::apply(&conn)
        .await
        .expect("apply schema");
    conn
}

async fn setting(conn: &Connection, key: &str) -> Option<String> {
    let mut rows = conn
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            turso::params![key],
        )
        .await
        .unwrap();
    rows.next()
        .await
        .unwrap()
        .map(|row| row.get::<String>(0).unwrap())
}

#[tokio::test]
async fn initializes_timezone_once_and_persists_quota_across_db_sessions() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("learning-policy.db");
    let conn = open(&path).await;

    let state = load_or_initialize_policy_on_conn(&conn, "America/Winnipeg", "2027-01-15", NOW)
        .await
        .unwrap();
    assert_eq!(state.timezone, "America/Winnipeg");
    assert_eq!(state.latest_observed_day, "2027-01-15");
    let timezone_raw = setting(&conn, TIMEZONE_SETTING_KEY).await.unwrap();
    let latest_day_raw = setting(&conn, LATEST_OBSERVED_DAY_SETTING_KEY)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<String>(&timezone_raw).unwrap(),
        "America/Winnipeg"
    );
    assert_eq!(
        serde_json::from_str::<String>(&latest_day_raw).unwrap(),
        "2027-01-15"
    );

    for i in 1..=MAX_DAILY_FIRST_REVIEWS {
        let quota =
            record_first_actual_review_on_conn(&conn, "America/Winnipeg", "2027-01-15", NOW + i)
                .await
                .unwrap();
        assert_eq!(quota.used, i);
        assert_eq!(quota.remaining, MAX_DAILY_FIRST_REVIEWS - i);
    }
    assert!(
        record_first_actual_review_on_conn(&conn, "America/Winnipeg", "2027-01-15", NOW + 10,)
            .await
            .unwrap_err()
            .to_string()
            .contains("quota exhausted")
    );
    drop(conn);

    let reopened = open(&path).await;
    let quota = read_first_review_quota_on_conn(&reopened, "2027-01-15")
        .await
        .unwrap();
    assert_eq!(quota.used, MAX_DAILY_FIRST_REVIEWS);
    assert!(load_or_initialize_policy_on_conn(
        &reopened,
        "America/Chicago",
        "2027-01-15",
        NOW + 20,
    )
    .await
    .unwrap_err()
    .to_string()
    .contains("timezone changed"));
}

#[tokio::test]
async fn accepts_legacy_raw_policy_strings_while_rewriting_new_strings_as_json() {
    let dir = TempDir::new().unwrap();
    let conn = open(&dir.path().join("learning-policy-legacy-strings.db")).await;

    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3), (?4, ?5, ?3)",
        turso::params![
            TIMEZONE_SETTING_KEY,
            "America/Winnipeg",
            NOW,
            LATEST_OBSERVED_DAY_SETTING_KEY,
            "2027-01-15",
        ],
    )
    .await
    .unwrap();

    load_or_initialize_policy_on_conn(&conn, "America/Winnipeg", "2027-01-16", NOW + 1)
        .await
        .unwrap();

    assert_eq!(
        serde_json::from_str::<String>(
            &setting(&conn, LATEST_OBSERVED_DAY_SETTING_KEY)
                .await
                .unwrap()
        )
        .unwrap(),
        "2027-01-16"
    );
}

#[tokio::test]
async fn rejects_calendar_anomalies_and_backdated_review_clock() {
    let dir = TempDir::new().unwrap();
    let conn = open(&dir.path().join("learning-policy-clock.db")).await;

    load_or_initialize_policy_on_conn(&conn, "America/Winnipeg", "2027-01-15", NOW)
        .await
        .unwrap();
    load_or_initialize_policy_on_conn(&conn, "America/Winnipeg", "2027-01-16", NOW + 1000)
        .await
        .unwrap();

    assert!(
        load_or_initialize_policy_on_conn(&conn, "America/Winnipeg", "2027-01-15", NOW + 2000,)
            .await
            .unwrap_err()
            .to_string()
            .contains("calendar moved backwards")
    );

    assert!(
        record_first_actual_review_on_conn(&conn, "America/Winnipeg", "2027-01-16", NOW + 999,)
            .await
            .unwrap_err()
            .to_string()
            .contains("clock moved backwards")
    );

    assert!(
        load_or_initialize_policy_on_conn(&conn, "America/Winnipeg", "2027-02-30", NOW + 3000)
            .await
            .unwrap_err()
            .to_string()
            .contains("invalid")
    );
}

#[tokio::test]
async fn rollback_removes_quota_consumption_and_skip_observation_does_not_count() {
    let dir = TempDir::new().unwrap();
    let conn = open(&dir.path().join("learning-policy-rollback.db")).await;

    load_or_initialize_policy_on_conn(&conn, "America/Winnipeg", "2027-01-15", NOW)
        .await
        .unwrap();
    assert_eq!(
        read_first_review_quota_on_conn(&conn, "2027-01-15")
            .await
            .unwrap()
            .used,
        0,
        "planned/skipped observations must not consume quota"
    );

    conn.execute("BEGIN IMMEDIATE;", ()).await.unwrap();
    record_first_actual_review_on_conn(&conn, "America/Winnipeg", "2027-01-15", NOW + 1)
        .await
        .unwrap();
    assert_eq!(
        read_first_review_quota_on_conn(&conn, "2027-01-15")
            .await
            .unwrap()
            .used,
        1
    );
    conn.execute("ROLLBACK;", ()).await.unwrap();

    assert_eq!(
        read_first_review_quota_on_conn(&conn, "2027-01-15")
            .await
            .unwrap()
            .used,
        0,
        "failed outer transactions must roll back quota count"
    );
    assert_eq!(
        setting(&conn, &first_review_count_key("2027-01-15")).await,
        None
    );
}
