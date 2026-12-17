//! A tab asked for while every tab is taken ([`super::tabs::MAX_TABS`]): the browser offers to close its oldest idle tab
//! ([`Tabs::oldest_idle`](super::tabs::Tabs::oldest_idle)) and then opens the new one. Declining opens nothing. With no
//! idle tab it says so and offers nothing.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Browser, action_button};
use crate::palette::Palette;

/// The new tab that waits for a free one: its address (empty for a blank tab) and the tab offered to close, by id.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Waiting {
    url: String,
    close: Option<String>,
}

/// What the browser says when every tab is taken and one of them can close.
pub fn offer(label: &str) -> String {
    format!(
        "At most {} tabs per session. Close {label} to open the new tab?",
        super::tabs::MAX_TABS
    )
}

/// What it says when every other tab is on screen, loading or the agent's.
pub const NONE_IDLE: &str = "Every tab is in use. Close one before opening another.";

impl Browser {
    /// Every tab is taken: ask to close the oldest idle one for a new tab at `url` (empty for a blank one).
    pub(super) fn ask_for_tab(&mut self, url: &str, cx: &mut Context<Self>) {
        let close = self
            .tabs
            .oldest_idle(self.agent_tab.as_deref())
            .map(|index| self.tabs.tabs[index].id.clone());
        self.problem = None;
        self.waiting = Some(Waiting {
            url: url.to_string(),
            close,
        });
        cx.notify();
    }

    /// The person took the offer: the offered tab closes and the new one opens. When that tab is gone or busy by now,
    /// the offer moves to the oldest idle tab instead; when a tab closed meanwhile, the new one just opens.
    fn take_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(waiting) = self.waiting.take() else {
            return;
        };
        if self.tabs.full() {
            let idle = self.tabs.oldest_idle(self.agent_tab.as_deref());
            let offered = idle.filter(|index| waiting.close.as_deref() == Some(self.tabs.tabs[*index].id.as_str()));
            let Some(index) = offered else {
                self.ask_for_tab(&waiting.url, cx);
                return;
            };
            self.close_tab(index, window, cx);
        }
        if let Err(full) = self.tabs.add("") {
            self.problem = Some(full.into());
            cx.notify();
            return;
        }
        if waiting.url.is_empty() {
            self.show_current(window, cx);
            self.address.update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.visit(&waiting.url, window, cx);
        }
    }

    /// The person declined: nothing opens.
    fn decline_offer(&mut self, cx: &mut Context<Self>) {
        if self.waiting.take().is_some() {
            cx.notify();
        }
    }

    /// The offer under the tabs, while a new tab waits: why, and Close and open (when a tab is idle) or Cancel.
    pub(super) fn render_offer(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waiting = self.waiting.as_ref()?;
        let label = waiting
            .close
            .as_deref()
            .and_then(|id| self.tabs.find(id))
            .map(|tab| tab.label());
        let text = label.as_deref().map_or_else(|| NONE_IDLE.to_string(), offer);
        Some(
            v_flex()
                .id("browser-full-offer")
                .debug_selector(|| "browser-full-offer".into())
                .flex_none()
                .px(px(12.))
                .py(px(6.))
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(text)
                .child(
                    h_flex()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .when(label.is_some(), |row| {
                            row.child(
                                action_button("browser-full-close", "Close and open", palette)
                                    .on_click(cx.listener(|this, _, window, cx| this.take_offer(window, cx))),
                            )
                        })
                        .child(
                            action_button("browser-full-cancel", "Cancel", palette)
                                .on_click(cx.listener(|this, _, _, cx| this.decline_offer(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    /// A full browser of blank tabs, with the last one on screen.
    fn full_browser(cx: &mut TestAppContext) -> (Entity<Browser>, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
                crate::palette::ThemeChoice::Dark,
                WindowAppearance::Dark,
            )));
        });
        let (browser, cx) = cx.add_window_view(|window, cx| {
            Browser::new(
                "full".into(),
                None,
                nexus_browser::profile::Profile::new("full-test", "full", false),
                None,
                window,
                cx,
            )
        });
        browser.update(cx, |browser, _| while browser.tabs.add("").is_ok() {});
        (browser, cx)
    }

    #[gpui_kit::test]
    fn a_new_tab_at_the_limit_closes_the_oldest_idle_one_once_the_person_agrees(cx: &mut TestAppContext) {
        let (browser, cx) = full_browser(cx);
        browser.update_in(cx, |browser, window, cx| {
            let oldest = browser.tabs.tabs[0].id.clone();
            browser.new_tab(window, cx);
            assert_eq!(
                browser.tabs.tabs.len(),
                super::super::tabs::MAX_TABS,
                "nothing opens yet"
            );
            assert_eq!(
                browser.waiting.as_ref().and_then(|waiting| waiting.close.clone()),
                Some(oldest.clone())
            );
            browser.take_offer(window, cx);
            assert!(browser.waiting.is_none());
            assert_eq!(browser.tabs.tabs.len(), super::super::tabs::MAX_TABS);
            assert!(browser.tabs.find(&oldest).is_none(), "the oldest idle tab closed");
            assert_eq!(
                browser.tabs.current,
                browser.tabs.tabs.len() - 1,
                "the new tab is on screen"
            );
        });
    }

    #[gpui_kit::test]
    fn declining_the_offer_opens_nothing(cx: &mut TestAppContext) {
        let (browser, cx) = full_browser(cx);
        browser.update_in(cx, |browser, window, cx| {
            let before: Vec<String> = browser.tabs.tabs.iter().map(|tab| tab.id.clone()).collect();
            browser.new_tab(window, cx);
            browser.decline_offer(cx);
            assert!(browser.waiting.is_none());
            let after: Vec<String> = browser.tabs.tabs.iter().map(|tab| tab.id.clone()).collect();
            assert_eq!(before, after);
        });
    }

    #[gpui_kit::test]
    fn with_no_idle_tab_it_says_so_and_offers_nothing(cx: &mut TestAppContext) {
        let (browser, cx) = full_browser(cx);
        browser.update_in(cx, |browser, window, cx| {
            for tab in &mut browser.tabs.tabs {
                tab.activity = Some("browser_read".into());
            }
            browser.new_tab(window, cx);
            assert_eq!(
                browser.waiting.as_ref().map(|waiting| waiting.close.clone()),
                Some(None)
            );
            browser.take_offer(window, cx);
            assert_eq!(browser.tabs.tabs.len(), super::super::tabs::MAX_TABS);
            assert!(browser.waiting.is_some(), "the note stays until the person cancels");
        });
    }

    #[gpui_kit::test]
    fn the_agent_closes_its_own_oldest_idle_tab_and_never_the_persons(cx: &mut TestAppContext) {
        let (browser, cx) = full_browser(cx);
        browser.update_in(cx, |browser, _, cx| {
            assert!(
                browser.make_room_for_agent(cx).is_err(),
                "every tab is the person's: nothing closes"
            );
            assert_eq!(browser.tabs.tabs.len(), super::super::tabs::MAX_TABS);
            for index in [2, 4] {
                browser.tabs.tabs[index].agent_created = true;
            }
            let (person, agent) = (browser.tabs.tabs[0].id.clone(), browser.tabs.tabs[2].id.clone());
            browser.agent_tab = Some(agent.clone());
            browser.make_room_for_agent(cx).expect("room");
            assert_eq!(browser.tabs.tabs.len(), super::super::tabs::MAX_TABS - 1);
            assert!(
                browser.tabs.find(&agent).is_none(),
                "the agent's oldest idle tab closed"
            );
            assert!(browser.tabs.find(&person).is_some(), "the person's oldest tab stays");
            assert_eq!(browser.agent_tab, None);
            assert_eq!(
                browser.tabs.current,
                browser.tabs.tabs.len() - 1,
                "the tab on screen stays"
            );
        });
    }

    #[test]
    fn the_offer_names_the_limit_and_the_tab() {
        assert_eq!(
            offer("localhost:3000"),
            "At most 20 tabs per session. Close localhost:3000 to open the new tab?"
        );
    }
}
