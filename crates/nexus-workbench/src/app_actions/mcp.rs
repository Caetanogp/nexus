tokio::task_local! {
    static DESKTOP_INPUT: Option<String>;
}

/// Scope an in-process interaction from the Desktop Code composer. Wire handlers
/// and service routes never enter this scope.
pub async fn with_desktop_input<T>(authority: Option<String>, input: impl Future<Output = T>) -> T {
    DESKTOP_INPUT.scope(authority, input).await
}

pub(crate) fn direct_input() -> Option<String> {
    DESKTOP_INPUT.try_with(Clone::clone).ok().flatten()
}
