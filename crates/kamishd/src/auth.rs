use crate::error::{AppError, AppResult};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{Request, State},
    http::header,
    middleware::Next,
    response::Response,
};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::Mutex;
use uuid::Uuid;

pub const SESSION_COOKIE_NAME: &str = "kamish_session";
const SESSION_TTL_DAYS: i64 = 1;
pub const SESSION_TTL_SECS: i64 = SESSION_TTL_DAYS * 86_400;
const MAX_FREE_LOGIN_ATTEMPTS: u32 = 4;
const MAX_LOCKOUT_MINUTES: u32 = 10;

#[derive(Debug, Default)]
struct LoginAttemptState {
    failures: u32,
    locked_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Default)]
pub struct LoginRateLimiter {
    state: Mutex<LoginAttemptState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginFailureOutcome {
    Remaining(u32),
    Locked(u64),
}

impl LoginRateLimiter {
    pub async fn check(&self) -> AppResult<()> {
        self.check_at(Utc::now()).await
    }

    pub async fn check_at(&self, now: DateTime<Utc>) -> AppResult<()> {
        let guard = self.state.lock().await;
        if let Some(until) = guard.locked_until {
            if now < until {
                let remaining = (until - now).num_seconds().max(1) as u64;
                return Err(AppError::TooManyRequests {
                    message: "Превышено максимальное количество попыток".into(),
                    retry_after_secs: remaining,
                });
            }
        }
        Ok(())
    }

    pub async fn record_failure(&self) -> LoginFailureOutcome {
        self.record_failure_at(Utc::now()).await
    }

    pub async fn record_failure_at(&self, now: DateTime<Utc>) -> LoginFailureOutcome {
        let mut guard = self.state.lock().await;
        guard.failures = guard.failures.saturating_add(1);
        if guard.failures > MAX_FREE_LOGIN_ATTEMPTS {
            let penalty_mins = (guard.failures - MAX_FREE_LOGIN_ATTEMPTS).min(MAX_LOCKOUT_MINUTES);
            let secs = u64::from(penalty_mins) * 60;
            guard.locked_until = Some(now + Duration::minutes(i64::from(penalty_mins)));
            LoginFailureOutcome::Locked(secs)
        } else {
            LoginFailureOutcome::Remaining((MAX_FREE_LOGIN_ATTEMPTS + 1) - guard.failures)
        }
    }

    pub async fn record_success(&self) {
        let mut guard = self.state.lock().await;
        guard.failures = 0;
        guard.locked_until = None;
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub must_change_password: bool,
}

#[derive(sqlx::FromRow)]
struct UserRow {
    id: String,
    username: String,
    password_hash: String,
    must_change_password: i64,
}

pub fn hash_password(password: &str) -> AppResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(format!("Argon2 hash error: {e}")))
}

pub fn generate_session_token() -> String {
    use argon2::password_hash::rand_core::RngCore;
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub async fn hash_password_async(password: String) -> AppResult<String> {
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|e| AppError::Internal(format!("Hash task error: {e}")))?
}

pub async fn verify_password_async(password: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || verify_password(&password, &hash))
        .await
        .unwrap_or(false)
}

pub async fn cleanup_expired_sessions(pool: &SqlitePool) {
    let now = Utc::now().to_rfc3339();
    let _ = sqlx::query("DELETE FROM sessions WHERE expires_at < ?")
        .bind(&now)
        .execute(pool)
        .await;
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub async fn ensure_default_admin(pool: &SqlitePool) -> AppResult<()> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?;
    if count == 0 {
        let id = Uuid::new_v4().to_string();
        let hash = hash_password("admin")?;
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, must_change_password) VALUES (?, 'admin', ?, 1)",
        )
        .bind(&id)
        .bind(&hash)
        .execute(pool)
        .await?;
    }
    Ok(())
}

pub async fn login(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> AppResult<(String, AuthUser)> {
    let row = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, password_hash, must_change_password FROM users WHERE username = ?",
    )
    .bind(username.trim())
    .fetch_optional(pool)
    .await?
    .ok_or(AppError::InvalidCredentials {
        remaining_attempts: None,
    })?;

    if !verify_password_async(password.to_string(), row.password_hash.clone()).await {
        return Err(AppError::InvalidCredentials {
            remaining_attempts: None,
        });
    }

    cleanup_expired_sessions(pool).await;
    let token = generate_session_token();
    let expires_at = (Utc::now() + Duration::days(SESSION_TTL_DAYS)).to_rfc3339();
    sqlx::query("INSERT INTO sessions (token, user_id, expires_at) VALUES (?, ?, ?)")
        .bind(&token)
        .bind(&row.id)
        .bind(&expires_at)
        .execute(pool)
        .await?;

    Ok((
        token,
        AuthUser {
            id: row.id,
            username: row.username,
            must_change_password: row.must_change_password != 0,
        },
    ))
}

pub async fn validate_session(pool: &SqlitePool, token: &str) -> AppResult<Option<AuthUser>> {
    let row = sqlx::query_as::<_, (String, String, i64, String)>(
        "SELECT u.id, u.username, u.must_change_password, s.expires_at
         FROM sessions s JOIN users u ON s.user_id = u.id
         WHERE s.token = ?",
    )
    .bind(token)
    .fetch_optional(pool)
    .await?;

    let Some((id, username, must_change, expires_at)) = row else {
        return Ok(None);
    };

    if let Ok(exp) = chrono::DateTime::parse_from_rfc3339(&expires_at) {
        if exp < Utc::now() {
            let _ = sqlx::query("DELETE FROM sessions WHERE token = ?")
                .bind(token)
                .execute(pool)
                .await;
            return Ok(None);
        }
    }

    Ok(Some(AuthUser {
        id,
        username,
        must_change_password: must_change != 0,
    }))
}

pub async fn change_password(
    pool: &SqlitePool,
    user_id: &str,
    old_password: &str,
    new_password: &str,
    keep_token: Option<&str>,
) -> AppResult<()> {
    if new_password.len() < 6 {
        return Err(AppError::BadRequest(
            "Пароль должен быть не короче 6 символов".into(),
        ));
    }

    let (hash, must_change): (String, i64) =
        sqlx::query_as("SELECT password_hash, must_change_password FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_optional(pool)
            .await?
            .ok_or(AppError::Unauthorized)?;

    if !(must_change != 0 && old_password.is_empty())
        && !verify_password_async(old_password.to_string(), hash.clone()).await
    {
        return Err(AppError::BadRequest("Текущий пароль неверен".into()));
    }

    let new_hash = hash_password_async(new_password.to_string()).await?;
    sqlx::query(
        "UPDATE users SET password_hash = ?, must_change_password = 0, updated_at = datetime('now') WHERE id = ?",
    )
    .bind(&new_hash)
    .bind(user_id)
    .execute(pool)
    .await?;

    // Revoke other sessions on password change
    if let Some(tok) = keep_token {
        sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token != ?")
            .bind(user_id)
            .bind(tok)
            .execute(pool)
            .await?;
    } else {
        sqlx::query("DELETE FROM sessions WHERE user_id = ?")
            .bind(user_id)
            .execute(pool)
            .await?;
    }

    Ok(())
}

pub async fn logout(pool: &SqlitePool, token: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM sessions WHERE token = ?")
        .bind(token)
        .execute(pool)
        .await?;
    Ok(())
}

pub fn extract_token(req: &Request) -> Option<String> {
    if let Some(auth) = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(t) = auth.strip_prefix("Bearer ") {
            if !t.trim().is_empty() {
                return Some(t.trim().to_string());
            }
        }
    }

    if let Some(cookie_hdr) = req
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
    {
        for part in cookie_hdr.split(';') {
            let trimmed = part.trim();
            if let Some(val) = trimmed.strip_prefix(&format!("{SESSION_COOKIE_NAME}=")) {
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }

    None
}

pub async fn auth_middleware(
    State(state): State<crate::AppState>,
    mut req: Request,
    next: Next,
) -> Result<Response, AppError> {
    if !state.config.auth_enabled {
        req.extensions_mut().insert(AuthUser {
            id: "dev".into(),
            username: "admin".into(),
            must_change_password: false,
        });
        return Ok(next.run(req).await);
    }

    let path = req.uri().path();
    if path == "/health"
        || path == "/auth/login"
        || path == "/sst/out"
        || path == "/stt/out"
        || path == "/api/health"
        || path == "/api/auth/login"
        || path == "/api/sst/out"
        || path == "/api/stt/out"
    {
        return Ok(next.run(req).await);
    }

    let token = extract_token(&req).ok_or(AppError::Unauthorized)?;
    let user = validate_session(&state.db, &token)
        .await?
        .ok_or(AppError::Unauthorized)?;

    req.extensions_mut().insert(user);
    req.extensions_mut().insert(token);
    Ok(next.run(req).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn session_ttl_is_one_day() {
        assert_eq!(SESSION_TTL_DAYS, 1);
        assert_eq!(SESSION_TTL_SECS, 86_400);
    }

    #[tokio::test]
    async fn login_rate_limiter_progressive_lockout_up_to_10_minutes() {
        let limiter = LoginRateLimiter::default();
        let mut now = Utc::now();

        for attempt in 0..4u32 {
            assert!(limiter.check_at(now).await.is_ok());
            assert_eq!(
                limiter.record_failure_at(now).await,
                LoginFailureOutcome::Remaining(4 - attempt)
            );
        }

        // 5th failure -> 1 minute lockout, escalating 1..10 minutes
        for expected_mins in 1..=12u64 {
            let expected_secs = expected_mins.min(10) * 60;
            assert_eq!(
                limiter.record_failure_at(now).await,
                LoginFailureOutcome::Locked(expected_secs)
            );
            let err = limiter
                .check_at(now + Duration::seconds(10))
                .await
                .unwrap_err();
            match err {
                AppError::TooManyRequests {
                    retry_after_secs, ..
                } => {
                    assert_eq!(retry_after_secs, expected_secs - 10);
                }
                other => panic!("unexpected error: {other:?}"),
            }
            now += Duration::seconds(expected_secs as i64);
            assert!(limiter.check_at(now).await.is_ok());
        }

        limiter.record_success().await;
        assert_eq!(
            limiter.record_failure_at(now).await,
            LoginFailureOutcome::Remaining(4)
        );
    }
}
