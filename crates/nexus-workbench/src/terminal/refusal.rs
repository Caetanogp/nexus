//! A terminal error is text: a code, or `code: message`. It reads the same on every route: this app's own Workbench,
//! a cloud machine over `nexus-remote`, and the MCP tools. [`Refusal`] names the codes a caller acts on, so the
//! caller matches a kind, never the words.

/// A terminal error's code that a caller acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The command did not take the write: its input is full. Send the write again.
    InputBusy,
}

impl Refusal {
    const ALL: [Refusal; 1] = [Refusal::InputBusy];

    /// The code on the wire.
    pub fn code(self) -> &'static str {
        match self {
            Refusal::InputBusy => "terminal_input_busy",
        }
    }

    /// The refusal `error`, a terminal error's text, names. None for any other code, and for text with no code.
    pub fn of(error: &str) -> Option<Refusal> {
        let (code, _) = split(error);
        Self::ALL.into_iter().find(|refusal| refusal.code() == code)
    }
}

/// A terminal error's code and message. A bare code is both.
pub(crate) fn split(error: &str) -> (&str, &str) {
    match error.split_once(':') {
        Some((code, message)) => (code, message.trim()),
        None => (error, error),
    }
}

#[cfg(test)]
mod tests {
    use super::Refusal;

    #[test]
    fn only_a_leading_code_names_a_refusal() {
        assert_eq!(Refusal::of("terminal_input_busy"), Some(Refusal::InputBusy));
        assert_eq!(Refusal::of("terminal_input_busy: try again"), Some(Refusal::InputBusy));
        assert_eq!(Refusal::of("terminal_not_running"), None);
        assert_eq!(Refusal::of("Lost the connection: terminal_input_busy"), None);
    }
}
