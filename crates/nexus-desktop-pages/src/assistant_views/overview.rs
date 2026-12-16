//! Settings › Assistant: what the Assistant knows and does, one row per view. A row opens its view inside Settings;
//! "Open Nexus" opens its chat. The pause is Privacy's own: the same read, dialog, words and paused bar
//! (`privacy.rs`), drawn here as a settings row.

use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::{Ctx, palette, ui};
use super::privacy::{self, Asking, PrivacyPage};
use super::{Moves, Part, problem};
use nexus_desktop_core::agent_privacy as words;

/// The page's line under its title.
pub const LEDE: &str = "Your Nexus: what it knows and what it does without asking.";
const PAUSE_TITLE: &str = "Pause Nexus";
const PAUSE_DETAIL: &str = "Every task, watch, brief and message stops at once. Nothing is deleted.";

/// Open one of the parts inside Settings.
pub type OpenPart = Rc<dyn Fn(Part, &mut Window, &mut App)>;
/// Open the Assistant's chat.
pub type OpenChat = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct OverviewPage {
    /// Whose Assistant it is: "Kept by Acme's Assistant…".
    scope: Option<String>,
    privacy: Entity<PrivacyPage>,
    open_part: OpenPart,
    open_chat: OpenChat,
    _privacy: Subscription,
}

pub fn build(
    ctx: Ctx,
    moves: Moves,
    open_part: OpenPart,
    open_chat: OpenChat,
    window: &mut Window,
    cx: &mut App,
) -> Entity<OverviewPage> {
    let scope = nexus_desktop_core::agent_memory::memory_scope(moves.personal, &ctx.org_name).map(|scope| scope.1);
    let privacy = privacy::build(ctx, moves, window, cx);
    cx.new(|cx| OverviewPage {
        scope,
        _privacy: cx.observe(&privacy, |_, _, cx| cx.notify()),
        privacy,
        open_part,
        open_chat,
    })
}

impl OverviewPage {
    /// The Privacy page whose pause this page draws: Esc closes its dialog.
    pub fn privacy(&self) -> Entity<PrivacyPage> {
        self.privacy.clone()
    }
}

impl Render for OverviewPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let open_chat = self.open_chat.clone();
        // The pause: the paused bar with Resume, else its row with Pause…; the dialog over the page.
        let (pause, said, dialog) = self.privacy.update(cx, |page, cx| {
            let pause = match page.paused_line() {
                Some(line) => privacy::paused_bar(line, page.resume_pill(palette, cx), palette).into_any_element(),
                None => {
                    let button = if page.read_pause() && !page.working() {
                        ui::button("assistant-settings-pause", "Pause…", palette)
                            .on_click(cx.listener(|page, _, window, cx| page.ask(Asking::Pause, window, cx)))
                            .into_any_element()
                    } else {
                        ui::disabled_button("assistant-settings-pause", "Pause…", palette).into_any_element()
                    };
                    ui::group(
                        [Some(
                            ui::setting_row(PAUSE_TITLE, PAUSE_DETAIL, button, palette).into_any_element(),
                        )],
                        palette,
                    )
                    .into_any_element()
                }
            };
            let (status, refused) = page.said();
            let said = refused
                .map(|refused| problem(refused, palette).into_any_element())
                .or_else(|| status.map(|status| ui::footnote(status.to_string(), palette).into_any_element()));
            (pause, said, page.dialog(palette, cx))
        });
        let rows = Part::ALL.into_iter().enumerate().map(|(ix, part)| {
            let open = self.open_part.clone();
            Some(
                ui::nav_row(
                    SharedString::from(format!("assistant-settings-{}", part.anchor())),
                    part.icon(),
                    part.title(),
                    part.description(),
                    false,
                    ui::CardEdge::of(ix, Part::ALL.len()),
                    palette,
                )
                .on_click(move |_, window, cx| open(part, window, cx))
                .into_any_element(),
            )
        });
        v_flex()
            .id("assistant-settings")
            .relative()
            .w_full()
            .child(ui::lead(LEDE, palette))
            .child(
                h_flex().child(
                    ui::button("assistant-settings-open", "Open Nexus →", palette)
                        .on_click(move |_, window, cx| open_chat(window, cx)),
                ),
            )
            .children(
                self.scope
                    .clone()
                    .map(|scope| ui::setting_detail(scope, palette).mt(px(8.))),
            )
            .child(div().mt(px(24.)).child(pause))
            .children(said.map(|said| div().mt(px(8.)).child(said)))
            .child(ui::group_head("What it knows and does", palette))
            .child(ui::group(rows, palette))
            .child(ui::footnote(words::NEVER_TRAINS, palette))
            .children(dialog)
    }
}
