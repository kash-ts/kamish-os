use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Ошибка базы данных: {0}")]
    Db(#[from] sqlx::Error),

    #[error("Некорректный запрос: {0}")]
    BadRequest(String),

    #[error("Не найдено: {0}")]
    NotFound(String),

    #[error("Требуется авторизация")]
    Unauthorized,

    #[error("Неверный логин / пароль")]
    InvalidCredentials { remaining_attempts: Option<u32> },

    #[error("{message}")]
    TooManyRequests {
        message: String,
        retry_after_secs: u64,
    },

    #[error("{message}")]
    Forbidden { code: &'static str, message: String },

    #[error("Внутренняя ошибка: {0}")]
    Internal(String),

    #[error("Сервис недоступен: {0}")]
    Unavailable(String),
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Db(_) => "DB_ERROR",
            Self::BadRequest(_) => "BAD_REQUEST",
            Self::NotFound(_) => "NOT_FOUND",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::InvalidCredentials { .. } => "INVALID_CREDENTIALS",
            Self::TooManyRequests { .. } => "TOO_MANY_REQUESTS",
            Self::Forbidden { code, .. } => code,
            Self::Internal(_) => "INTERNAL_ERROR",
            Self::Unavailable(_) => "SERVICE_UNAVAILABLE",
        }
    }

    pub fn status(&self) -> StatusCode {
        match self {
            Self::Db(_) | Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Unauthorized | Self::InvalidCredentials { .. } => StatusCode::UNAUTHORIZED,
            Self::TooManyRequests { .. } => StatusCode::TOO_MANY_REQUESTS,
            Self::Forbidden { .. } => StatusCode::FORBIDDEN,
            Self::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        let code = self.code();
        let internal_msg = self.to_string();
        if status.is_server_error() {
            tracing::error!(status = %status.as_u16(), code, "API error: {internal_msg}");
        } else if status != StatusCode::UNAUTHORIZED {
            tracing::warn!(status = %status.as_u16(), code, "API request rejected: {internal_msg}");
        }
        let client_msg = match &self {
            Self::Db(_) => "Внутренняя ошибка базы данных".to_string(),
            _ => internal_msg,
        };
        let mut body = json!({
            "error": client_msg,
            "code": code,
        });
        if let Self::TooManyRequests {
            retry_after_secs, ..
        } = &self
        {
            body["retry_after_secs"] = json!(retry_after_secs);
        }
        if let Self::InvalidCredentials {
            remaining_attempts: Some(rem),
        } = &self
        {
            body["remaining_attempts"] = json!(rem);
        }
        (status, Json(body)).into_response()
    }
}
