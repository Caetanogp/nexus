//! How saving the person's colour theme went (`PUT /v1/theme`).

use serde_json::Value;

/// The answer to a colour theme save.
#[derive(Debug, Clone, PartialEq)]
pub enum ThemeSaved {
    /// Kept: the account's record after the save, `{ selected, imported, version }`.
    Saved(Value),
    /// Another device changed the theme since the app read it (412). The app reads the account's copy again.
    Stale,
    /// Not kept, and why.
    Failed(String),
}

/// The save's outcome from the client's answer.
pub(crate) fn theme_saved(answer: nexus_client::Result<Value>) -> ThemeSaved {
    match answer {
        Ok(record) => ThemeSaved::Saved(record),
        Err(error) if error.is_version_mismatch() => ThemeSaved::Stale,
        Err(error) => ThemeSaved::Failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use nexus_client::{CoreError, Error};
    use serde_json::json;

    use super::*;

    fn refused(status: u16, message: &str) -> nexus_client::Result<Value> {
        Err(Error::from(CoreError {
            status,
            message: message.into(),
            code: None,
            interval: None,
            details: None,
        }))
    }

    #[test]
    fn a_changed_version_reads_again_and_anything_else_says_why() {
        let record = json!({ "selected": "harbor", "imported": [], "version": 5 });
        assert_eq!(theme_saved(Ok(record.clone())), ThemeSaved::Saved(record));
        assert_eq!(theme_saved(refused(412, "version_mismatch")), ThemeSaved::Stale);
        assert_eq!(
            theme_saved(refused(400, "a theme sets colours only")),
            ThemeSaved::Failed("a theme sets colours only".into())
        );
    }
}
