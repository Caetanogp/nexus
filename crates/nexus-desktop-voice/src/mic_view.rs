//! The dictation control's look, shared by the session composer and the side chat's composer: the mic button with
//! its microphone chevron and menu, and the listening pill. The state is [`crate::mic`], run by the app's workspace (`mic.rs`); each
//! composer draws a snapshot of it ([`MicLook`]) and hands its presses back through [`MicActions`] (`mic_actions.rs`).

use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::mic::{BARS, Field, Mic, MicState};
use nexus_desktop_services::microphones::{Choice, Kind, Microphones};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::composer_parts::TOOL_SIZE;
use nexus_desktop_ui::menu::{menu_box, menu_item_hover, menu_layer};
use nexus_desktop_ui::motion::{self, TweenExt as _};
use nexus_desktop_ui::palette::Palette;

/// The pill's width while listening, and how long it takes to grow from the button.
const PILL: f32 = 188.;
const GROW: Duration = Duration::from_millis(600);
/// The menu's width: the longest names (PipeWire's descriptions) truncate, not the menu.
const MENU_WIDTH: f32 = 264.;
/// The microphone chevron's width, and how far it tucks over the mic's right padding: about 5px between the glyphs.
const CHEVRON_WIDTH: f32 = 16.;
const CHEVRON_TUCK: f32 = 4.;
// The mic's 16px glyph and the chevron's 12px glyph stay 6px apart at most.
const _: () = assert!((TOOL_SIZE - 16.) / 2. - CHEVRON_TUCK + (CHEVRON_WIDTH - 12.) / 2. <= 6.);

/// A press the control hands back to the workspace.
pub type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the control's presses do, for the composer that draws it.
#[derive(Clone)]
pub struct MicActions {
    /// Start dictating here, or stop when this composer listens.
    pub toggle: Act,
    pub stop: Act,
    pub open_menu: Act,
    /// Closes the menu on a press outside it. None where the window's backdrop does it (the session composer's).
    pub close_menu: Option<Act>,
    #[allow(clippy::type_complexity)]
    pub choose: Rc<dyn Fn(Option<Choice>, &mut Window, &mut App)>,
    pub sound_settings: Act,
}

/// The dictation as one composer shows it.
pub struct MicLook {
    /// The field that draws it: a view with a composer and an editor keeps each one's pill and menu motion apart.
    pub field: Field,
    /// The dictation is this composer's, and listens or starts: the pill shows here.
    pub listening: bool,
    /// This composer's last try was refused: the button turns red until the next one.
    pub refused: bool,
    pub starting: bool,
    pub menu_open: bool,
    pub id: u64,
    pub levels: VecDeque<f32>,
    pub started: Option<Instant>,
    pub choice: Option<Choice>,
    pub microphones: Option<Microphones>,
}

impl<S: 'static> MicState<S> {
    /// The dictation as `field` shows it, in the side chat `chat` or, with None, in the session. `menu_open` says
    /// whether that view's microphone menu is open; it shows at the field that opened it.
    pub fn look(&self, chat: Option<EntityId>, field: Field, menu_open: bool) -> MicLook {
        let mine = self.owns(chat, field);
        MicLook {
            field,
            listening: mine && self.busy(),
            refused: mine && self.mic == Mic::Refused,
            starting: self.mic == Mic::Starting,
            menu_open: menu_open && self.menu_field == field,
            id: self.id,
            levels: self.levels.clone(),
            started: self.started,
            choice: self.choice.clone(),
            microphones: self.microphones.clone(),
        }
    }
}

/// The key of the motion `name` as `field` draws it, so the composer's and the editor's never share one.
fn motion_key(field: Field, name: &'static str) -> SharedString {
    match field {
        Field::Composer => name.into(),
        Field::Editor => format!("edit-{name}").into(),
    }
}

/// The mic while the account cannot dictate: crossed out, and the hover says why.
pub fn disabled_mic(reason: &'static str, palette: Palette) -> AnyElement {
    div()
        .id("mic")
        .debug_selector(|| "mic-button".into())
        .size(px(TOOL_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .text_color(palette.faint)
        .tooltip(move |window, cx| Tooltip::new(reason).build(window, cx))
        .child(Icon::new(Lucide::MicOff).size(px(16.)))
        .into_any_element()
}

/// The mic button, or the pill while this composer listens. A dictation that ends folds its pill back into the button
/// and fades out, as a menu leaves, instead of vanishing; the button then fades back in.
pub fn render_mic<V: 'static>(
    look: &MicLook,
    actions: &MicActions,
    palette: Palette,
    cx: &mut Context<V>,
) -> AnyElement {
    let phase = motion::presence(motion_key(look.field, "mic-pill"), look.listening, cx);
    let leaving = matches!(phase, Some(motion::Phase::Leaving { .. }));
    if look.listening || leaving {
        return render_pill(look, actions, leaving, palette);
    }
    let tip: SharedString = match &look.choice {
        Some(choice) => format!("Dictate · {}", choice.name).into(),
        None => "Dictate".into(),
    };
    let toggle = actions.toggle.clone();
    let button = div()
        .id("mic")
        .debug_selector(|| "mic-button".into())
        .size(px(TOOL_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .text_color(if look.refused {
            palette.destructive
        } else {
            palette.muted
        })
        .cursor_pointer()
        .hover(|style| style.bg(palette.control_fill(false)).text_color(palette.strong))
        .active(|style| style.bg(palette.control_fill(true)))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, window, cx| toggle(window, cx))
        .child(Icon::new(if look.refused { Lucide::MicOff } else { Lucide::Mic }).size(px(16.)));
    let button = render_split(button, look, actions, palette, cx);
    if look.id == 0 {
        // No dictation yet: the button loads with the composer and does not move.
        button
    } else {
        // Back after a dictation: it fades in once, where the pill folded away.
        motion::fade_in(div().child(button), ("mic-back", look.id as usize)).into_any_element()
    }
}

/// The mic and, at its right, the chevron that opens the microphone menu (above them, right-aligned).
fn render_split<V: 'static>(
    button: Stateful<Div>,
    look: &MicLook,
    actions: &MicActions,
    palette: Palette,
    cx: &mut Context<V>,
) -> AnyElement {
    let open = look.menu_open;
    let open_menu = actions.open_menu.clone();
    let close_menu = actions.close_menu.clone();
    let chevron = div()
        .id("mic-choose")
        .debug_selector(|| "mic-chevron".into())
        // Narrow, and over the mic's right padding, so the chevron sits right by the mic's glyph.
        .w(px(CHEVRON_WIDTH))
        .ml(px(-CHEVRON_TUCK))
        .h(px(TOOL_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_color(if open { palette.foreground } else { palette.faint })
        .cursor_pointer()
        .hover(|style| style.text_color(palette.strong))
        .when(!open, |chevron| {
            chevron.tooltip(|window, cx| Tooltip::new("Choose a microphone").build(window, cx))
        })
        // In the session composer the window's backdrop covers this while the menu is open, so a press only opens it.
        // Elsewhere a second press closes it.
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            match (&close_menu, open) {
                (Some(close), true) => close(window, cx),
                _ => open_menu(window, cx),
            }
        })
        .child(Icon::new(Lucide::ChevronDown).size(px(12.)).with_tween(
            "mic-chevron",
            if open { 1. } else { 0. },
            motion::Tween::new(motion::COLLAPSE, motion::ease_out),
            |icon, turn| icon.rotate(radians(std::f32::consts::PI * turn)),
        ));
    let split = h_flex()
        .id("mic-split")
        .flex_none()
        .rounded(px(8.))
        .when(open, |split| split.bg(palette.control_fill(true)))
        .child(button)
        .child(chevron);
    div()
        .relative()
        .flex_none()
        .child(split)
        .when_some(
            motion::presence(motion_key(look.field, "mic-menu"), open, cx),
            |frame, phase| {
                let menu = phase.menu("mic-menu", 4., render_menu(look, actions, palette));
                frame.child(menu_layer(menu, Anchor::BottomRight))
            },
        )
        .into_any_element()
}

fn kind_icon(kind: Kind) -> Lucide {
    match kind {
        Kind::BuiltIn => Lucide::Laptop,
        Kind::Headset => Lucide::Headphones,
        Kind::Usb => Lucide::Usb,
        Kind::Other => Lucide::Mic,
    }
}

/// The microphone menu: the system default, each microphone, and the system's sound settings.
fn render_menu(look: &MicLook, actions: &MicActions, palette: Palette) -> impl IntoElement {
    let chosen = look.choice.as_ref().map(|choice| choice.id.as_str());
    let row = |id: ElementId, icon: Lucide, name: SharedString, sub: Option<SharedString>, checked: bool| {
        h_flex()
            .id(id)
            .min_h(px(30.))
            .py(px(4.))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|style| menu_item_hover(style, palette))
            .child(
                div()
                    .w(px(15.))
                    .flex_none()
                    .children(checked.then(|| glyph(Lucide::Check, palette.foreground).size(px(15.)))),
            )
            .child(glyph(icon, palette.icon).size(px(15.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(name))
                    .children(sub.map(|sub| div().text_size(px(11.)).text_color(palette.faint).truncate().child(sub))),
            )
    };
    let quiet = |text: &'static str| {
        div()
            .px(px(8.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(palette.faint)
            .child(text)
    };
    let pick = |choice: Option<Choice>| {
        let choose = actions.choose.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| choose(choice.clone(), window, cx)
    };
    let default_name = look
        .microphones
        .as_ref()
        .and_then(|microphones| microphones.default.clone())
        .map(SharedString::from);
    let mut menu = menu_box("mic-menu", MENU_WIDTH, palette)
        .text_size(px(13.))
        .when_some(actions.close_menu.clone(), |menu, close| {
            menu.on_mouse_down_out(move |_, window, cx| close(window, cx))
        })
        .child(
            div()
                .px(px(8.))
                .pt(px(6.))
                .pb(px(2.))
                .text_size(px(11.))
                .text_color(palette.faint)
                .child("Microphone"),
        )
        .child(
            row(
                "mic-default".into(),
                Lucide::Mic,
                "System default".into(),
                default_name,
                chosen.is_none(),
            )
            .on_click(pick(None)),
        );
    match &look.microphones {
        None => menu = menu.child(quiet("Looking for microphones…")),
        Some(microphones) => {
            for (ix, microphone) in microphones.list.iter().enumerate() {
                let choice = Choice {
                    id: microphone.id.clone(),
                    name: microphone.name.clone(),
                };
                menu = menu.child(
                    row(
                        ("mic-device", ix).into(),
                        kind_icon(microphone.kind),
                        microphone.name.clone().into(),
                        None,
                        chosen == Some(microphone.id.as_str()),
                    )
                    .on_click(pick(Some(choice))),
                );
            }
            // The chosen one is unplugged: it stays chosen, and says so.
            if let Some(choice) = look
                .choice
                .as_ref()
                .filter(|choice| microphones.find(&choice.id).is_none())
            {
                menu = menu.child(
                    row(
                        "mic-missing".into(),
                        Lucide::MicOff,
                        choice.name.clone().into(),
                        Some("Not connected".into()),
                        true,
                    )
                    .on_click(pick(Some(choice.clone()))),
                );
            }
            if microphones.list.is_empty() {
                menu = menu.child(quiet("No other microphones found."));
            }
        }
    }
    let settings = actions.sound_settings.clone();
    menu.child(div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(palette.border))
        .child(
            row(
                "mic-sound-settings".into(),
                Lucide::SlidersHorizontal,
                "Sound settings…".into(),
                None,
                false,
            )
            .on_click(move |_, window, cx| settings(window, cx)),
        )
}

/// The listening pill: it grows out of the mic button, and when `leaving`, folds back into it and fades out. A
/// leaving pill takes no clicks.
fn render_pill(look: &MicLook, actions: &MicActions, leaving: bool, palette: Palette) -> AnyElement {
    let seconds = look.started.map_or(0, |at| at.elapsed().as_secs());
    let timer = format!("{}:{:02}", seconds / 60, seconds % 60);
    let starting = look.starting && !leaving;
    let bars = h_flex()
        .gap(px(2.))
        .h(px(16.))
        .items_center()
        .children(look.levels.iter().enumerate().map(|(ix, level)| {
            let height = 3. + (level * 1.8).min(1.) * 13.;
            let bar = div().w(px(2.)).h(px(height)).rounded_full().bg(palette.muted);
            if starting {
                // Before the first sound, the bars breathe in a wave.
                bar.with_animation(
                    ("mic-breathe", ix),
                    Animation::new(Duration::from_millis(1200))
                        .repeat()
                        .with_max_fps(motion::LOOP_FPS),
                    move |bar, delta| {
                        let phase = (delta + ix as f32 / BARS as f32) * std::f32::consts::TAU;
                        bar.h(px(3. + (phase.sin() + 1.) * 2.5))
                    },
                )
                .into_any_element()
            } else {
                bar.into_any_element()
            }
        }));
    let dot = div()
        .size(px(7.))
        .flex_none()
        .rounded_full()
        .bg(palette.destructive)
        .with_animation(
            "mic-dot",
            Animation::new(Duration::from_millis(1600))
                .repeat()
                .with_max_fps(motion::LOOP_FPS),
            |dot, delta| dot.opacity(if delta < 0.5 { 1. } else { 0.35 }),
        );
    let stop = actions.stop.clone();
    let stop = div()
        .id("mic-stop")
        .size(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(palette.strong)
        .when(!leaving, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.opacity(0.85))
                .on_click(move |_, window, cx| stop(window, cx))
        })
        .child(
            div()
                .size(px(8.))
                .rounded(px(2.))
                .border(px(1.5))
                .border_color(palette.background),
        );
    // Grows out of the mic button over `GROW`; leaving, folds back over `MENU_OUT`, from wherever it is.
    let (target, tween) = if leaving {
        (0., motion::Tween::new(motion::MENU_OUT, motion::ease_out))
    } else {
        (1., motion::Tween::new(GROW, motion::ease_out).from(0.))
    };
    h_flex()
        .id("mic-pill")
        .relative()
        .h(px(TOOL_SIZE))
        .flex_none()
        .overflow_hidden()
        .pl(px(12.))
        .pr(px(3.))
        .gap(px(8.))
        .rounded_full()
        .bg(palette.selected)
        .child(dot)
        .child(div().flex_1().min_w(px(0.)).overflow_hidden().child(bars))
        .child(
            div()
                .flex_none()
                .font_family("Geist Mono")
                .text_size(px(11.))
                .text_color(palette.muted)
                .child(timer),
        )
        .child(stop)
        .when(leaving, |pill| {
            pill.child(div().id("mic-leaving").absolute().inset_0().occlude())
        })
        .when_some(look.choice.as_ref().filter(|_| !leaving), |pill, choice| {
            let tip: SharedString = format!("Listening on {}", choice.name).into();
            pill.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .with_tween(("mic-width", look.id as usize), target, tween, move |pill, grown| {
            let pill = pill.w(px(TOOL_SIZE + (PILL - TOOL_SIZE) * grown));
            if leaving { pill.opacity(grown) } else { pill }
        })
        .into_any_element()
}
