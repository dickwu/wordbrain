//! Durable learning policy state stored in the existing `settings` table.
//!
//! This module deliberately does not create schema. Callers pass the frontend's
//! stored IANA timezone and frontend-computed canonical learning day
//! (`YYYY-MM-DD`). The backend validates that both are stable and monotonic, but
//! does not try to derive local dates from timezone rules.

use chrono::NaiveDate;
use turso::Connection;

pub type LearningPolicyResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub const MAX_DAILY_FIRST_REVIEWS: i64 = 5;
pub const TIMEZONE_SETTING_KEY: &str = "learning.policy.timezone";
pub const LATEST_OBSERVED_DAY_SETTING_KEY: &str = "learning.policy.latest_observed_day";
pub const LATEST_OBSERVED_MS_SETTING_KEY: &str = "learning.policy.latest_observed_ms";
const FIRST_REVIEW_COUNT_PREFIX: &str = "learning.policy.first_review_count.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningPolicyState {
    pub timezone: String,
    pub latest_observed_day: String,
    pub latest_observed_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyFirstReviewQuota {
    pub learning_day: String,
    pub used: i64,
    pub remaining: i64,
    pub max: i64,
}

/// Load or initialize the durable policy anchor, then record the latest
/// observed learning day/clock. Use this for session creation and other
/// non-consuming events. It never consumes first-review quota.
pub async fn load_or_initialize_policy_on_conn(
    conn: &Connection,
    timezone: &str,
    learning_day: &str,
    observed_at_ms: i64,
) -> LearningPolicyResult<LearningPolicyState> {
    let timezone = validate_timezone(timezone)?;
    let learning_day = validate_learning_day(learning_day)?;
    validate_observed_at_ms(observed_at_ms)?;

    let stored_timezone = string_setting_on_conn(conn, TIMEZONE_SETTING_KEY).await?;
    match stored_timezone {
        Some(stored) if stored != timezone => {
            return Err(format!(
                "learning policy timezone changed from `{stored}` to `{timezone}`; reset policy state explicitly before changing calendar"
            )
            .into());
        }
        Some(_) => {}
        None => {
            set_json_string_setting_on_conn(conn, TIMEZONE_SETTING_KEY, &timezone, observed_at_ms)
                .await?
        }
    }

    let latest_day = string_setting_on_conn(conn, LATEST_OBSERVED_DAY_SETTING_KEY).await?;
    if let Some(latest_day) = latest_day.as_deref() {
        validate_learning_day(latest_day)?;
        if learning_day.as_str() < latest_day {
            return Err(format!(
                "learning policy calendar moved backwards from `{latest_day}` to `{learning_day}`"
            )
            .into());
        }
    }

    let latest_ms = setting_on_conn(conn, LATEST_OBSERVED_MS_SETTING_KEY)
        .await?
        .map(|raw| parse_i64_setting(LATEST_OBSERVED_MS_SETTING_KEY, &raw))
        .transpose()?
        .unwrap_or(0);
    if observed_at_ms < latest_ms {
        return Err(format!(
            "learning policy clock moved backwards from `{latest_ms}` to `{observed_at_ms}`"
        )
        .into());
    }

    if latest_day.as_deref() != Some(learning_day.as_str()) {
        set_json_string_setting_on_conn(
            conn,
            LATEST_OBSERVED_DAY_SETTING_KEY,
            &learning_day,
            observed_at_ms,
        )
        .await?;
    }
    if observed_at_ms > latest_ms {
        set_setting_on_conn(
            conn,
            LATEST_OBSERVED_MS_SETTING_KEY,
            &observed_at_ms.to_string(),
            observed_at_ms,
        )
        .await?;
    }

    Ok(LearningPolicyState {
        timezone,
        latest_observed_day: learning_day,
        latest_observed_ms: observed_at_ms.max(latest_ms),
    })
}

/// Read the persisted first-actual-review quota for a canonical learning day.
pub async fn read_first_review_quota_on_conn(
    conn: &Connection,
    learning_day: &str,
) -> LearningPolicyResult<DailyFirstReviewQuota> {
    let learning_day = validate_learning_day(learning_day)?;
    let used = first_review_count_on_conn(conn, &learning_day).await?;
    Ok(quota(learning_day, used))
}

/// Consume one first-actual-review quota slot. Call this only after operation
/// replay has been handled and only for a successful first real review/new
/// epoch. Planned, skipped, unanswered, and failed attempts must not call this.
pub async fn record_first_actual_review_on_conn(
    conn: &Connection,
    timezone: &str,
    learning_day: &str,
    reviewed_at_ms: i64,
) -> LearningPolicyResult<DailyFirstReviewQuota> {
    let state =
        load_or_initialize_policy_on_conn(conn, timezone, learning_day, reviewed_at_ms).await?;
    let used = first_review_count_on_conn(conn, &state.latest_observed_day).await?;
    if used >= MAX_DAILY_FIRST_REVIEWS {
        return Err(format!(
            "daily first-review quota exhausted for `{}` ({}/{})",
            state.latest_observed_day, used, MAX_DAILY_FIRST_REVIEWS
        )
        .into());
    }
    let next = used + 1;
    set_setting_on_conn(
        conn,
        &first_review_count_key(&state.latest_observed_day),
        &next.to_string(),
        reviewed_at_ms,
    )
    .await?;
    Ok(quota(state.latest_observed_day, next))
}

pub fn first_review_count_key(learning_day: &str) -> String {
    format!("{FIRST_REVIEW_COUNT_PREFIX}{learning_day}")
}

async fn first_review_count_on_conn(
    conn: &Connection,
    learning_day: &str,
) -> LearningPolicyResult<i64> {
    setting_on_conn(conn, &first_review_count_key(learning_day))
        .await?
        .map(|raw| parse_i64_setting("learning policy first-review count", &raw))
        .transpose()
        .map(|count| count.unwrap_or(0))
}

fn quota(learning_day: String, used: i64) -> DailyFirstReviewQuota {
    DailyFirstReviewQuota {
        learning_day,
        used,
        remaining: (MAX_DAILY_FIRST_REVIEWS - used).max(0),
        max: MAX_DAILY_FIRST_REVIEWS,
    }
}

async fn string_setting_on_conn(
    conn: &Connection,
    key: &str,
) -> LearningPolicyResult<Option<String>> {
    setting_on_conn(conn, key)
        .await?
        .map(|raw| decode_json_string_setting(&raw))
        .transpose()
}

async fn set_json_string_setting_on_conn(
    conn: &Connection,
    key: &str,
    value: &str,
    updated_at: i64,
) -> LearningPolicyResult<()> {
    set_setting_on_conn(conn, key, &serde_json::to_string(value)?, updated_at).await
}

fn decode_json_string_setting(raw: &str) -> LearningPolicyResult<String> {
    match serde_json::from_str::<String>(raw) {
        Ok(decoded) => Ok(decoded),
        Err(_) => Ok(raw.to_string()),
    }
}

async fn setting_on_conn(conn: &Connection, key: &str) -> LearningPolicyResult<Option<String>> {
    let mut rows = conn
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            turso::params![key],
        )
        .await?;
    Ok(rows
        .next()
        .await?
        .map(|row| row.get::<String>(0))
        .transpose()?)
}

async fn set_setting_on_conn(
    conn: &Connection,
    key: &str,
    value: &str,
    updated_at: i64,
) -> LearningPolicyResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        turso::params![key, value, updated_at],
    )
    .await?;
    Ok(())
}

fn validate_timezone(timezone: &str) -> LearningPolicyResult<String> {
    let timezone = timezone.trim();
    if timezone.is_empty() || timezone.len() > 128 {
        return Err("learning policy timezone must be a non-empty IANA identifier".into());
    }
    let valid_chars = timezone
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '_' | '-' | '+'));
    if !valid_chars
        || timezone.starts_with('/')
        || timezone.ends_with('/')
        || timezone.contains("//")
    {
        return Err(format!(
            "learning policy timezone `{timezone}` is not a stable IANA identifier"
        )
        .into());
    }
    Ok(timezone.to_string())
}

fn validate_learning_day(learning_day: &str) -> LearningPolicyResult<String> {
    let day = learning_day.trim();
    if day.len() != 10 {
        return Err(format!("learning policy day `{day}` must be YYYY-MM-DD").into());
    }
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map_err(|e| format!("learning policy day `{day}` is invalid: {e}"))?;
    Ok(day.to_string())
}

fn validate_observed_at_ms(observed_at_ms: i64) -> LearningPolicyResult<()> {
    if observed_at_ms <= 0 {
        return Err("learning policy observed clock must be positive unix milliseconds".into());
    }
    Ok(())
}

fn parse_i64_setting(key: &str, raw: &str) -> LearningPolicyResult<i64> {
    raw.parse::<i64>()
        .map_err(|e| format!("{key} setting `{raw}` is not an integer: {e}").into())
}
