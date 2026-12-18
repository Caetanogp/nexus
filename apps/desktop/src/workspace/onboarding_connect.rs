//! Connect: the tools a new person can connect now, one card. The list is Settings › Integrations' own page in its
//! short form (`crate::pages::connect_step`): the same catalogue, the same Connect, and a row that reads Connected when
//! the browser step is done. Nothing here is required: Continue always works, and Skip puts the step on the checklist.

use super::*;

pub(super) const HEADING: &str = "Connect your tools";

pub(super) const LEDE: &str = "Your agents can read and act in the tools you connect, as you. Connect only what you \
                               want. You can add more later in Settings.";

/// What the step says while there is no signed-in account to list tools for.
pub(super) const WAITING: &str = "Your account is not ready yet. Your tools show here when it is, or add them later in \
                                  Settings.";

/// The line under the list: where the rest are.
pub(super) fn more_line() -> String {
    format!("More tools are in Settings › {}.", crate::pages::CONNECTORS_PLACE)
}

/// Connect: one question, the list, and where the rest are. `page` is the list, once the account has arrived.
pub(super) fn render(
    page: Option<AnyView>,
    again: Option<Stateful<Div>>,
    rise: &dyn Fn(AnyElement, &'static str, u32) -> AnyElement,
    palette: Palette,
) -> AnyElement {
    let list = match page {
        Some(page) => div().id("onboarding-connect").w_full().child(page).into_any_element(),
        None => v_flex()
            .id("onboarding-connect-waiting")
            .items_start()
            .gap(px(12.))
            .child(div().text_size(px(13.5)).text_color(palette.muted).child(WAITING))
            .children(again)
            .into_any_element(),
    };
    v_flex()
        .w_full()
        .gap(px(18.))
        .child(rise(
            v_flex()
                .gap(px(8.))
                .child(heading(HEADING, palette))
                .child(lede(LEDE, palette))
                .into_any_element(),
            "head",
            0,
        ))
        .child(rise(list, "list", 1))
        .child(rise(
            div()
                .text_size(px(12.5))
                .text_color(palette.faint)
                .child(more_line())
                .into_any_element(),
            "foot",
            2,
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_words_are_plain_and_the_settings_row_is_named_as_the_sidebar_names_it() {
        for text in [HEADING, LEDE, WAITING] {
            assert!(!text.contains("MCP"), "{text}");
        }
        assert_eq!(more_line(), "More tools are in Settings › Integrations.");
        // The line names the Settings row that holds these accounts, by that row's title.
        assert_eq!(
            crate::pages::CONNECTORS_PLACE,
            crate::workspace::settings_registry::Dest::Integrations.title()
        );
    }
}
