//! Settings › Appearance › "Show replies": how an agent's reply appears while it writes it, paragraph by paragraph
//! (the default), when the reply is done, or word by word. Kept in `settings.json` (`replyStreaming`); the session
//! core applies it from the next piece of text on (`nexus_workbench::reply_stream`). The Appearance page draws it with
//! [`render`] and saves a pick with [`save`] (`settings_view.rs`).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::settings::Settings;
use nexus_workbench::reply_stream::ReplyStreaming;

use crate::i18n::tr;
use crate::pages::ui;
use crate::palette::Palette;

/// The anchor of the row's "Saved" tag and its failure line.
pub(super) const ANCHOR: &str = "show-replies";

/// The choice as last saved or read, so a frame never reads the file.
struct Picked(ReplyStreaming);

impl Global for Picked {}

/// Reads the saved choice once, at start, before the first window draws.
pub(crate) fn start(cx: &mut App) {
    cx.set_global(Picked(crate::desktop_settings::load().reply_streaming()));
}

fn picked(cx: &App) -> ReplyStreaming {
    cx.try_global::<Picked>().map(|picked| picked.0).unwrap_or_default()
}

/// Saves `mode` and keeps it as the choice shown: the settings as saved, or why nothing changed.
pub(super) fn save(mode: ReplyStreaming, cx: &mut App) -> Result<Settings, String> {
    let (settings, ()) = crate::desktop_settings::update(|settings| {
        settings.reply_streaming = Some(mode);
        Ok(())
    })?;
    cx.set_global(Picked(mode));
    Ok(settings)
}

/// The setting: its name and line, then each choice with its one-line description. `pick` runs for a choice not
/// already picked; `status` is the row's "Saved" tag and `failure` why the last change was not kept.
pub(super) fn render<F: Fn(ReplyStreaming, &mut Window, &mut App) + 'static>(
    status: Option<Div>,
    failure: Option<SharedString>,
    palette: Palette,
    pick: F,
    cx: &App,
) -> impl IntoElement + use<F> {
    let current = picked(cx);
    let writable = crate::desktop_settings::writable();
    let pick = std::rc::Rc::new(pick);
    let choices = ReplyStreaming::ALL.into_iter().map(|mode| {
        let on = mode == current;
        let pick = pick.clone();
        h_flex()
            .id(SharedString::from(format!("show-replies-{mode:?}")))
            .items_start()
            .gap(px(10.))
            .py(px(4.))
            .child(super::project_memory_menu::radio(on, palette).mt(px(2.)))
            .child(
                v_flex()
                    .min_w(px(0.))
                    .gap(px(1.))
                    .child(div().text_size(px(13.)).child(tr(mode.label())))
                    .child(ui::note(tr(mode.detail()), palette)),
            )
            .when(writable && !on, |row| {
                row.cursor_pointer()
                    .on_click(move |_, window, cx| pick(mode, window, cx))
            })
    });
    v_flex()
        .pt(px(14.))
        .gap(px(6.))
        .child(
            h_flex()
                .gap(px(16.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(2.))
                        .child(div().text_size(px(13.)).child(tr("Show replies")))
                        .child(ui::note(
                            tr("How an agent's reply appears while it writes it."),
                            palette,
                        )),
                )
                .children(status),
        )
        .child(v_flex().children(choices))
        .when(!writable, |column| {
            column.child(ui::note(crate::desktop_settings::READ_ONLY, palette))
        })
        .children(failure.map(|why| ui::error_line(why, palette).mt(px(6.))))
}
