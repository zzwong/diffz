use diffz_core::{provider::ServiceError, review_details::ReviewNotice};

pub(crate) fn sentence_end(text: &str) -> &'static str {
    if text.ends_with(['.', '?', '!', '…']) {
        ""
    } else {
        "."
    }
}

/// Format new diagnostics only. Saved notices keep their original text.
pub(crate) fn read_failure(resource: &str, error: AdapterError) -> ReviewNotice {
    // A type error can quote the entire unexpected value. Notices are saved with the review.
    if matches!(error, AdapterError::Json(_)) {
        return ReviewNotice::Error(format!("{resource} could not be read."));
    }
    let mut text = format!("{resource} unavailable: {error}");
    text.truncate(text.trim_end().len());
    text.push_str(sentence_end(&text));
    ReviewNotice::Error(text)
}

#[test]
fn read_failure_preserves_existing_sentence_endings() {
    for message in ["Try again.", "Signed in?", "Stopped!", "Waiting…"] {
        let notice = read_failure("Checks", format!("{message}\n").into());
        assert_eq!(notice.text(), format!("Checks unavailable: {message}"));
    }
}

/// Rounds up, so a retry at the stated time is never early.
fn wait(seconds: u64) -> String {
    if seconds <= 90 {
        diffz_core::plural::count(seconds as usize, "second", "seconds")
    } else {
        diffz_core::plural::count(seconds.div_ceil(60) as usize, "minute", "minutes")
    }
}

#[test]
fn a_long_rate_limit_is_told_in_minutes() {
    for (seconds, text) in [(1, "1 second"), (90, "90 seconds"), (91, "2 minutes")] {
        assert_eq!(
            AdapterError::GithubLimited(seconds).to_string(),
            format!("GitHub rate limit reached. Try again in {text}.")
        );
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("GitHub rate limit reached. Try again in {}.", wait(*.0))]
    GithubLimited(u64),
    #[error("{0}")]
    Message(String),
    #[error("{message}")]
    Choices {
        message: String,
        choices: std::sync::Arc<dyn diffz_core::provider::SourceChoices>,
    },
    #[error("I/O operation failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("draft store operation failed: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("unexpected JSON document: {0}")]
    Json(#[from] serde_json::Error),
    #[error("patch cannot be loaded: {0}")]
    Patch(#[from] diffz_core::patch::PatchError),
}
pub type Result<T> = std::result::Result<T, AdapterError>;
impl From<String> for AdapterError {
    fn from(s: String) -> Self {
        Self::Message(s)
    }
}
impl From<&str> for AdapterError {
    fn from(s: &str) -> Self {
        s.to_string().into()
    }
}
impl From<AdapterError> for ServiceError {
    fn from(e: AdapterError) -> Self {
        match e {
            AdapterError::Choices { message, choices } => Self {
                message,
                choices: Some(choices),
            },
            other => other.to_string().into(),
        }
    }
}
