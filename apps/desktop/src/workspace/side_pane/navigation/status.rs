//! Whether the Workbench follows the agent, in the words its head shows. It follows by default, and a click inside it
//! pauses it. While it follows, the head shows nothing. While it is paused, the head shows a "Resume following" pill,
//! with the count of updates the person missed, and a click on it follows the agent again.
/// The pill's words while paused: "Resume following", with "· 2 new" once updates were missed. None while following.
pub(in crate::workspace) fn resume_label(manual: bool, unread: usize) -> Option<String> {
    if !manual {
        return None;
    }
    Some(match unread {
        0 => crate::i18n::tr("Resume following").to_string(),
        count => crate::i18n::tr("Resume following · {count} new").replace("{count}", &count.to_string()),
    })
}

/// The pill's tooltip: why the Workbench stopped, the newest update it skipped (`Target::label`), and what a click does.
pub(in crate::workspace) fn resume_tip(newest: Option<&str>) -> String {
    let newest = newest.map(|label| format!(" Newest: {label}.")).unwrap_or_default();
    format!("Paused: you clicked in the Workbench.{newest} Click to follow the agent again.")
}

/// About how wide the pill draws its `label`: its padding, its border and 7 px a letter, as the head's tabs are
/// counted (`side_pane.rs`). The head uses it to decide when its tabs go compact.
pub(in crate::workspace) fn pill_width(label: &str) -> f32 {
    2. * 10. + 2. + 7. * label.chars().count() as f32
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
