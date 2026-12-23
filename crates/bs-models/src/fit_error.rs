//! Why a vendor model got no network, fit or run: one plain message. A small type (not a bare `String`), as
//! `ImportError` in bs-import: a caller sees which errors are for a person to read, and it still prints and reads as text.

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
pub struct FitError(String);

impl std::fmt::Display for FitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FitError {}

impl std::ops::Deref for FitError {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<String> for FitError {
    fn from(message: String) -> FitError {
        FitError(message)
    }
}

impl From<&str> for FitError {
    fn from(message: &str) -> FitError {
        FitError(message.to_string())
    }
}

impl From<FitError> for String {
    fn from(e: FitError) -> String {
        e.0
    }
}
