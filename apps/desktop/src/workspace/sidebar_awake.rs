//! Keep awake outside Settings: a session's own choice in its menu (Follow settings, For any of its work, Never), and
//! a card above the person row while agents' work keeps this computer awake. The card names each hold in its tooltip
//! and opens Settings › Keep awake, where Let it sleep is.

use gpui_kit::component::{h_flex, tooltip::Tooltip};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::keep_awake::SessionAwake;

use super::Workspace;
use super::overlay::OverlaySlot;
use super::settings_registry::Dest;
use crate::palette::Palette;

/// The session menu's choices: its key, the choice saved, its name and what it does.
pub(super) const CHOICES: [(&str, Option<SessionAwake>, &str, &str); 3] = [
    (
        "awake-follow",
        None,
        "Follow settings",
        "The activities on in Settings › Keep awake.",
    ),
    (
        "awake-always",
        Some(SessionAwake::Always),
        "For any of its work",
        "Every activity of this session, even ones off in the scope. General rules and limits still apply.",
    ),
    (
        "awake-never",
        Some(SessionAwake::Never),
        "Never",
        "This session never keeps the computer awake.",
    ),
];

/// Session `id`'s own choice; None: it follows the settings.
pub(super) fn choice(id: &str) -> Option<SessionAwake> {
    crate::keep_awake::status().sessions.get(id).copied()
}

/// The session menu's short word for the choice, beside "Keep awake".
pub(super) fn choice_label(id: &str) -> &'static str {
    match choice(id) {
        None => "Follow settings",
        Some(SessionAwake::Always) => "Always",
        Some(SessionAwake::Never) => "Never",
    }
}

/// What of session `id` keeps the computer awake now, for its menu. None while nothing of it does.
pub(super) fn holding_now(id: &str) -> Option<String> {
    let now = nexus_workbench::now_ms();
    let lines: Vec<String> = crate::keep_awake::status()
        .kept
        .into_iter()
        .filter(|kept| kept.hold.thread == id)
        .map(|mut kept| {
            // The menu is the session's: its name would repeat it.
            kept.hold.session.clear();
            crate::keep_awake::describe(&kept, now)
        })
        .collect();
    (!lines.is_empty()).then(|| format!("Holding now: {}", lines.join("; ")))
}

/// The card's words: "Awake · 1 hold", "Awake · 3 holds".
fn card_label(holds: usize) -> String {
    match holds {
        1 => "Awake · 1 hold".into(),
        n => format!("Awake · {n} holds"),
    }
}

impl Workspace {
    /// Save session `id`'s own choice off the UI thread, then apply it at once.
    pub(super) fn set_session_awake(&mut self, id: String, choice: Option<SessionAwake>, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        let task = cx.background_executor().spawn(async move {
            crate::desktop_settings::update(move |settings| {
                match choice {
                    Some(choice) => {
                        settings.keep_awake_sessions.insert(id, choice);
                    }
                    None => {
                        settings.keep_awake_sessions.remove(&id);
                    }
                }
                Ok(())
            })
        });
        cx.spawn(async move |this, cx| {
            let saved = task.await;
            this.update(cx, |this, cx| match saved {
                Ok((settings, ())) => {
                    this.settings_saved(&settings);
                    crate::desktop_settings::Changed::publish(&settings, cx);
                    cx.notify();
                }
                Err(error) => eprintln!("nexus-desktop-gpui: could not save the session's Keep awake: {error}"),
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The card above the person row while agents' work keeps the computer awake; nothing otherwise.
    pub(super) fn render_sidebar_awake(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = crate::keep_awake::status();
        if !status.on || status.kept.is_empty() {
            return None;
        }
        let now = nexus_workbench::now_ms();
        let lines = status
            .kept
            .iter()
            .map(|kept| crate::keep_awake::describe(kept, now))
            .collect::<Vec<_>>()
            .join("\n");
        Some(
            div()
                .px(px(8.))
                .pb(px(4.))
                .child(
                    h_flex()
                        .id("sidebar-awake")
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.hover))
                        .tooltip(move |window, cx| Tooltip::new(lines.clone()).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.open_dest(Dest::KeepAwake, window, cx)))
                        .child(div().flex_none().size(px(7.)).rounded(px(4.)).bg(Palette::success()))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(palette.muted)
                                .child(card_label(status.kept.len())),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_card_counts_its_holds() {
        assert_eq!(card_label(1), "Awake · 1 hold");
        assert_eq!(card_label(3), "Awake · 3 holds");
    }

    #[test]
    fn the_menu_offers_follow_always_and_never_in_that_order() {
        assert_eq!(
            CHOICES.map(|(_, choice, ..)| choice),
            [None, Some(SessionAwake::Always), Some(SessionAwake::Never)]
        );
        // The same words as the choice it names.
        assert_eq!(choice_label("a session with no choice"), CHOICES[0].2);
    }
}
