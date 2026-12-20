use thiserror::Error;

/// Errors returned by `reader-core` operations.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Invalid path: {0}")]
    InvalidPath(String),

    #[error("Target not found: {0}")]
    NotFound(String),

    #[error("Access outside the opened workspace is not allowed: {0}")]
    OutOfScope(String),

    #[error("File exceeds size limit ({size_bytes} bytes > {limit_bytes} bytes): {path}")]
    FileTooLarge {
        path: String,
        size_bytes: u64,
        limit_bytes: u64,
    },

    #[error("File is not valid UTF-8: {0}")]
    NotUtf8(String),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("Markdown render error: {0}")]
    Render(String),

    #[error("Requested byte range is out of bounds for file of {total_size} bytes")]
    InvalidRange { total_size: u64 },

    #[error("Operation cancelled")]
    Cancelled,
}
