use thiserror::Error;

/// Top-level application error type.
///
/// Every public function that can fail returns `Result<T, AppError>`.
/// No `unwrap()` / `expect()` in server code paths.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("database error: {0}")]
    Database(String),

    #[error("internal error: {0}")]
    Internal(String),

    #[error("driver error: {0}")]
    Driver(String),

    #[error("not implemented: {0}")]
    NotImplemented(String),

    /// The caller may not do this (permission or people rules, doc 22).
    #[error("{0}")]
    Forbidden(String),

    /// The request clashes with the current state (e.g. last admin, used link).
    #[error("{0}")]
    Conflict(String),
}
