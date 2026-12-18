//! Sign-in: the F5 mark over one column, with the browser sign-in or an
//! API key, the one-time code as tiles with its countdown while the browser approves, and "Get a new code" once it
//! expires. There is no card: the mark's field turns faintly behind the column, over a soft light well on dark.
//!
//! `SignIn` is the page's own view. It owns the form (browser or key, the Gateway and key fields, Copy's check, the
//! code's countdown) and the run of the sidebar's collapse onto it. It sends `SignInEvent` for what the window does
//! (`sign_in.rs`): sign in, cancel, get a new code, continue without an account. The window hands it what it shows each
//! time the window draws the page (`SignIn::show`): the sign-in's state, the Gateway, and whether it is a local
//! workspace's sign-in.
//!
//! Motion, after the cold start's (`startup.rs`): the sidebar collapses away while the welcome mark spins in, and the
//! text rises after it, 60 ms apart. The mark then turns slowly while the screen waits (`motion::SpinningMark`,
//! as onboarding's). Once a sign-in starts, the breathing mark takes over in the same place:
//! it breathes while the browser opens and the code waits, and eases to rest when that stops. A state change rises its
//! column in again. Less motion shows each state at once, still. On a first run, onboarding's progress sits at the top.
//!
//! The Gateway and the version sit in one quiet line at the foot. Development builds (`services/channel.rs`) change the Gateway
//! from there; an organization's managed Gateway locks it.

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Auth;
use super::sign_in_parts::{self as parts, Button};
use crate::external_link::Opened;
use crate::motion;
use crate::palette::Palette;

/// How long "Copied" stays.
const COPIED: Duration = Duration::from_millis(1600);
/// The mark over the column, in every state, so the breathing mark takes over from the welcome mark in place.
const MARK: f32 = super::onboarding::MARK;
/// How far apart the column's parts rise in.
const STAGGER: Duration = Duration::from_millis(60);
/// After the welcome mark starts to spin in, when the text starts to rise: as the sidebar's collapse (`motion::PANEL`)
/// ends.
const AFTER_MARK: Duration = Duration::from_millis(360);

/// What the sign-in page asks of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SignInEvent {
    /// Sign in the way the form shows: the primary button, or Enter in a field.
    Submit,
    /// Stop the sign-in that is waiting or being checked.
    Cancel,
    /// The code expired: ask for a new one.
    NewCode,
    /// The form switched between the browser and a key: an error on screen is about the other way.
    Switched,
    /// Continue without an account (a local workspace).
    ContinueWithoutAccount,
    /// A second passed while a code waits: the window checks whether it expired.
    Tick,
}

/// What the window shows on the page, handed to the view each time it draws it.
#[derive(Clone)]
pub(super) struct Screen {
    pub(super) auth: Auth,
    /// The Gateway this window signs in to.
    pub(super) gateway_url: SharedString,
    /// A local workspace's sign-in, which the person can cancel while it opens the browser.
    pub(super) signing_in: bool,
    /// Bring your own: the page also offers to continue without an account.
    pub(super) byo: bool,
    /// The welcome mark, onboarding's (`onboarding.rs`).
    pub(super) mark: Entity<motion::SpinningMark>,
}

/// What a sign-in asks for, read from the form as it starts.
pub(super) struct Attempt {
    pub(super) key_mode: bool,
    /// The Gateway field as typed, trimmed and without a trailing `/`.
    pub(super) gateway: String,
    pub(super) key: String,
}

pub(super) struct SignIn {
    /// The API key form instead of the browser's.
    key_mode: bool,
    gateway: Entity<InputState>,
    /// Development builds: the Gateway field is open (Change, in the foot).
    gateway_open: bool,
    key: Entity<InputState>,
    copied: Option<Instant>,
    /// How long the code on screen lasts, for its countdown bar.
    life: Duration,
    /// A sign-in started since the screen arrived: the breathing mark has taken over from the unfurl.
    started: bool,
    /// The sidebar collapsing onto the page, by its run (`startup.rs`); None once signed in.
    collapse: Option<usize>,
    collapses: usize,
    /// The countdown's tick runs while a code waits.
    counting: bool,
    _tick: Option<Task<()>>,
    /// The approval page last sent to the browser, and how that went (None while it opens).
    browser: Option<(SharedString, Option<Opened>)>,
    /// That open. A new one drops it, so a late answer from an earlier link never shows.
    _opening: Option<Task<()>>,
    screen: Option<Screen>,
    _subscriptions: Vec<Subscription>,
}

/// What the waiting screen says about the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Browser {
    Opening,
    Opened,
    Failed,
}

impl EventEmitter<SignInEvent> for SignIn {}

/// The managed Gateway, when the organization locked it.
pub(super) fn locked_url() -> Option<String> {
    crate::managed::locked_gateway(crate::managed::policy())
}

impl SignIn {
    pub(super) fn new(url: &str, window: &mut Window, cx: &mut Context<Self>) -> SignIn {
        let gateway = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("https://api.nexus.inc");
            state.set_value(url.to_string(), window, cx);
            state
        });
        let key = cx.new(|cx| InputState::new(window, cx).placeholder("nx_…").masked(true));
        let submit = |_: &mut SignIn, _: Entity<InputState>, event: &InputEvent, cx: &mut Context<SignIn>| {
            if let InputEvent::PressEnter { .. } = event {
                cx.emit(SignInEvent::Submit);
            }
        };
        SignIn {
            key_mode: std::env::args().any(|arg| arg == "--sign-in-key"),
            _subscriptions: vec![cx.subscribe(&gateway, submit), cx.subscribe(&key, submit)],
            gateway,
            gateway_open: false,
            key,
            copied: None,
            life: Duration::from_secs(600),
            started: false,
            collapse: None,
            collapses: 0,
            counting: false,
            _tick: None,
            browser: None,
            _opening: None,
            screen: None,
        }
    }

    /// Open the approval page in the browser. The waiting screen says how that went, and shows the link either way.
    pub(super) fn open_page(&mut self, link: SharedString, cx: &mut Context<Self>) {
        self.browser = Some((link.clone(), None));
        let opening = crate::external_link::open_in_browser(&link, cx);
        self._opening = Some(cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |this, cx| {
                if this.browser.as_ref().is_some_and(|(shown, _)| *shown == link) {
                    this.browser = Some((link, Some(opened)));
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// How opening `link` went: still opening until the opener answers.
    pub(super) fn browser(&self, link: &SharedString) -> Browser {
        match &self.browser {
            Some((shown, Some(Opened::Failed(_)))) if shown == link => Browser::Failed,
            Some((shown, Some(Opened::Yes))) if shown == link => Browser::Opened,
            _ => Browser::Opening,
        }
    }

    /// The screen arrives again (a sign-out, a cold start signed out): the sidebar collapses onto it once more, and
    /// the mark unfurls again.
    pub(super) fn arrive(&mut self) {
        self.started = false;
        self.collapses += 1;
        self.collapse = Some(self.collapses);
    }

    /// Signed in, or a local workspace: no collapse is running.
    pub(super) fn settle(&mut self) {
        self.collapse = None;
    }

    /// The run of the sidebar's collapse onto the page, while it runs.
    pub(super) fn collapse(&self) -> Option<usize> {
        self.collapse
    }

    /// What the window shows on the page from now on.
    pub(super) fn show(&mut self, screen: Screen) {
        self.screen = Some(screen);
    }

    /// The next sign-in uses the browser.
    pub(super) fn use_browser(&mut self) {
        self.key_mode = false;
    }

    /// Opens the Gateway field (a Gateway typed wrong).
    pub(super) fn open_gateway(&mut self) {
        self.gateway_open = true;
    }

    /// A sign-in starts: the breathing mark takes over, and the form says what it asks for.
    pub(super) fn attempt(&mut self, cx: &App) -> Attempt {
        self.started = true;
        Attempt {
            key_mode: self.key_mode,
            gateway: self.gateway.read(cx).value().trim().trim_end_matches('/').to_string(),
            key: self.key.read(cx).value().to_string(),
        }
    }

    /// A code arrived that lasts `life`: Copy's check goes, and the countdown ticks every second until the window
    /// says the code stopped waiting (`stop_countdown`).
    pub(super) fn count_down(&mut self, life: Duration, cx: &mut Context<Self>) {
        self.copied = None;
        self.life = life;
        self.counting = true;
        self._tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let counting = this
                    .update(cx, |this, cx| {
                        if this.counting {
                            cx.emit(SignInEvent::Tick);
                            cx.notify();
                        }
                        this.counting
                    })
                    .unwrap_or(false);
                if !counting {
                    break;
                }
            }
        }));
    }

    /// The code no longer waits: the countdown stops at its next tick.
    pub(super) fn stop_countdown(&mut self) {
        self.counting = false;
    }

    fn switch_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.key_mode = !self.key_mode;
        if self.key_mode {
            self.key.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.emit(SignInEvent::Switched);
        cx.notify();
    }

    fn change_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gateway_open = true;
        self.gateway.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }
}

/// What the column shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Browser,
    Key,
    Waiting,
    Expired,
    Approved,
}

impl Step {
    fn key(self) -> &'static str {
        match self {
            Step::Browser => "browser",
            Step::Key => "key",
            Step::Waiting => "waiting",
            Step::Expired => "expired",
            Step::Approved => "approved",
        }
    }
}

/// The line under "Approve in your browser": what happened to the browser, and what to do.
pub(super) fn waiting_lede(expired: bool, browser: Browser) -> &'static str {
    match (expired, browser) {
        (true, _) => "Codes last ten minutes. Get a new one and approve it in your browser.",
        (false, Browser::Failed) => {
            "Your browser didn't open. Copy the link below into a browser, then approve this code."
        }
        (false, Browser::Opening) => "Opening your browser. Check that it shows this code, then approve.",
        (false, Browser::Opened) => "We opened your browser. Check that it shows this code, then approve.",
    }
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(screen) = self.screen.clone() else {
            return div().size_full().into_any_element();
        };
        let palette = crate::pages::palette(cx);
        let auth = &screen.auth;
        let expired = matches!(auth, Auth::Waiting { deadline, .. } if deadline.saturating_duration_since(Instant::now()).is_zero());
        let step = match auth {
            Auth::Waiting { .. } if expired => Step::Expired,
            Auth::Waiting { .. } => Step::Waiting,
            Auth::SignedIn => Step::Approved,
            _ if self.key_mode => Step::Key,
            _ => Step::Browser,
        };
        let busy = matches!(auth, Auth::Checking | Auth::Restoring);
        // The first arrival unfurls the mark, and the text waits for it; later steps rise in at once.
        let unfurl = !self.started && matches!(step, Step::Browser | Step::Key);
        let start = if unfurl { AFTER_MARK } else { Duration::ZERO };
        let run = self.collapses;
        let rise = move |element: AnyElement, part: &'static str, order: u32| {
            motion::rise(
                div().w_full().flex().flex_col().items_center().child(element),
                ElementId::Name(format!("sign-in-{}-{part}-{run}", step.key()).into()),
                start + STAGGER * order,
            )
            .into_any_element()
        };
        let mark = if unfurl {
            // The welcome mark spins in, then turns slowly while the screen waits (`motion::SpinningMark`, its own
            // small view).
            screen.mark.clone().into_any_element()
        } else {
            let breathing = busy || step == Step::Waiting;
            let ink = if step == Step::Expired {
                palette.faint
            } else {
                palette.foreground
            };
            motion::breathing_mark("sign-in-mark", MARK, ink)
                .breathing(breathing)
                .into_any_element()
        };
        // The field centers on the mark: a square far larger than the window, its middle on the mark's.
        const FIELD: f32 = 2400.;
        let field_strength = match step {
            Step::Expired => 0.03,
            _ if matches!(auth, Auth::SignedOut { error: Some(_) }) => 0.03,
            _ => 0.07,
        };
        let mark = div()
            .relative()
            .size(px(MARK))
            .mb(px(28.))
            .child(
                div()
                    .absolute()
                    .left(px((MARK - FIELD) / 2.))
                    .top(px((MARK - FIELD) / 2.))
                    .size(px(FIELD))
                    .child(motion::field("sign-in-field", MARK, palette.foreground, field_strength)),
            )
            .child(mark);
        let body = match auth {
            Auth::Waiting {
                user_code,
                link,
                deadline,
            } => self.render_waiting(user_code.clone(), link.clone(), *deadline, &rise, palette, cx),
            Auth::SignedIn => vec![rise(parts::heading("You're signed in", palette), "heading", 0)],
            // With no error of its own, the screen says why a saved sign-in was not used (a denied keychain dialog).
            Auth::SignedOut { error } => {
                let error = error
                    .clone()
                    .or_else(|| crate::keychain::sign_in_notice(&screen.gateway_url).map(Into::into));
                self.render_rest(&screen, error, false, &rise, palette, cx)
            }
            Auth::Checking | Auth::Restoring | Auth::Local => self.render_rest(&screen, None, true, &rise, palette, cx),
        };
        div()
            .id("sign-in")
            .relative()
            .size_full()
            .overflow_hidden()
            .when(palette.dark, |stage| stage.child(parts::light_well()))
            .child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(v_flex().w(px(360.)).items_center().child(mark).children(body)),
            )
            .child(div().absolute().bottom(px(22.)).left_0().right_0().child(rise(
                self.render_foot(&screen, palette, cx),
                "foot",
                6,
            )))
            .into_any_element()
    }
}

/// The line under the heading. The browser step is also how a new person makes an account: nexus.inc's sign-in page
/// says "New to Nexus? Signing in creates your personal organization."
fn lede(key_mode: bool) -> &'static str {
    if key_mode {
        "Paste a personal API key. It stays in this computer's keychain."
    } else {
        "Sign in with your browser. New to Nexus? Signing in there creates your account. Your token stays in this \
         computer's keychain."
    }
}

/// The primary button's words. After a failure the same button says "Try again", so a person who sees an error
/// knows pressing it starts the sign-in over.
fn primary_label(key_mode: bool, busy: bool, byo: bool, failed: bool) -> &'static str {
    match (key_mode, busy) {
        (true, true) => "Checking the key…",
        // Nexus gives the code and its page first; the browser opens once they arrive.
        (false, true) => "Getting a sign-in code…",
        _ if failed => "Try again",
        (true, false) => "Sign in",
        (false, false) if byo => "Sign in",
        (false, false) => "Continue with your browser",
    }
}

#[cfg(test)]
mod lede_tests {
    use super::lede;

    #[test]
    fn the_browser_step_says_it_also_creates_an_account_and_the_key_step_does_not() {
        assert!(lede(false).contains("creates your account"));
        assert!(!lede(true).contains("account"));
    }
}

#[cfg(test)]
mod label_tests {
    use super::primary_label;

    #[test]
    fn a_failed_sign_in_offers_try_again_and_a_busy_one_keeps_its_progress_words() {
        assert_eq!(primary_label(false, false, false, false), "Continue with your browser");
        assert_eq!(primary_label(false, false, false, true), "Try again");
        assert_eq!(primary_label(true, false, false, true), "Try again");
        assert_eq!(primary_label(false, true, false, true), "Getting a sign-in code…");
    }
}

impl SignIn {
    /// At rest: the heading and its line or error, the Gateway field when open, the key or the browser button.
    fn render_rest(
        &self,
        screen: &Screen,
        error: Option<SharedString>,
        busy: bool,
        rise: &dyn Fn(AnyElement, &'static str, u32) -> AnyElement,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let key_mode = self.key_mode;
        let error_shown = error.is_some();
        let mut column = vec![rise(
            parts::heading(
                if key_mode {
                    "Sign in with a key"
                } else {
                    "Sign in to Nexus"
                },
                palette,
            ),
            "heading",
            0,
        )];
        let lede = lede(key_mode);
        column.push(match error {
            Some(error) => parts::error_line(error, palette),
            None => rise(parts::lede(lede, palette), "lede", 1),
        });
        let editable_gateway = crate::channel::gateway_editable() && locked_url().is_none();
        if editable_gateway && self.gateway_open {
            column.push(rise(
                parts::field("Nexus Gateway", &self.gateway, palette),
                "gateway",
                2,
            ));
        }
        if key_mode {
            column.push(rise(parts::field("API key", &self.key, palette), "key", 2));
        }
        let byo = screen.byo;
        let label = primary_label(key_mode, busy, byo, error_shown);
        let primary = parts::button(
            "sign-in",
            Button::Primary,
            label,
            (!key_mode).then_some(Lucide::Globe),
            palette,
        )
        .when(busy, |button| button.opacity(0.6))
        .when(!busy, |button| {
            button
                .when(byo, |button| {
                    super::first_connection::focusable_connection_control(button, palette.primary_foreground)
                })
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SignInEvent::Submit)))
        });
        let switch = parts::button(
            "sign-in-switch",
            Button::Ghost,
            if key_mode {
                "Use your browser instead"
            } else {
                "Use an API key instead"
            },
            None,
            palette,
        )
        .on_click(cx.listener(|this, _, window, cx| this.switch_mode(window, cx)));
        column.push(rise(
            v_flex()
                .w_full()
                .mt(px(32.))
                .gap(px(10.))
                .items_center()
                .child(primary)
                // A slow or silent Nexus never holds the page: the browser sign-in can stop while its code is on the way.
                .when(busy && (screen.signing_in || !key_mode), |actions| {
                    actions.child(
                        parts::button("sign-in-cancel", Button::Ghost, "Cancel", None, palette)
                            .debug_selector(|| "sign-in-cancel".into())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SignInEvent::Cancel))),
                    )
                })
                .when(!byo, |actions| actions.child(switch))
                .when(byo && !busy, |actions| {
                    actions
                        .child(
                            super::first_connection::focusable_connection_control(
                                parts::button(
                                    "continue-without-account",
                                    Button::Secondary,
                                    "Continue without an account",
                                    None,
                                    palette,
                                ),
                                palette.strong,
                            )
                            .debug_selector(|| "continue-without-account".into())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SignInEvent::ContinueWithoutAccount))),
                        )
                        .child(parts::lede(
                            "Use your own Claude Code or Codex sign-in, an API key, or your own model server.",
                            palette,
                        ))
                })
                .into_any_element(),
            "actions",
            3,
        ));
        column
    }

    /// Waiting for the browser: the code as tiles, its countdown and Copy, open the page again, the link.
    fn render_waiting(
        &self,
        user_code: SharedString,
        link: SharedString,
        deadline: Instant,
        rise: &dyn Fn(AnyElement, &'static str, u32) -> AnyElement,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let left = deadline.saturating_duration_since(Instant::now());
        let expired = left.is_zero();
        let seconds = left.as_secs_f64().ceil() as u64;
        let browser = self.browser(&link);
        let mut column = vec![
            rise(
                parts::heading(
                    if expired {
                        "This code expired"
                    } else {
                        "Approve in your browser"
                    },
                    palette,
                ),
                "heading",
                0,
            ),
            rise(parts::lede(waiting_lede(expired, browser), palette), "lede", 1),
            parts::code_tiles(&user_code, expired, palette),
        ];
        if !expired {
            let copied = self.copied.is_some_and(|at| at.elapsed() < COPIED);
            let copy_code = user_code.clone();
            let copy = h_flex()
                .id("sign-in-copy")
                .h(px(26.))
                .px(px(10.))
                .gap(px(6.))
                .rounded_full()
                .border_1()
                .border_color(palette.border)
                .text_size(px(12.))
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
                .child(Icon::new(if copied { Lucide::Check } else { Lucide::Copy }).size(px(12.)))
                .child(if copied { "Copied" } else { "Copy" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_code.to_string()));
                    this.copied = Some(Instant::now());
                    cx.notify();
                }));
            let share = (left.as_secs_f32() / self.life.as_secs_f32().max(1.)).clamp(0., 1.);
            column.push(rise(
                h_flex()
                    .w_full()
                    .mt(px(16.))
                    .gap(px(12.))
                    .child(parts::countdown_bar(share, palette))
                    .child(
                        div()
                            .font_family(crate::pages::ui::MONO)
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(format!("{}:{:02}", seconds / 60, seconds % 60)),
                    )
                    .child(copy)
                    .into_any_element(),
                "timer",
                4,
            ));
        }
        let cancel = parts::button("sign-in-cancel", Button::Ghost, "Cancel", None, palette)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SignInEvent::Cancel)));
        let main = if expired {
            parts::button(
                "sign-in-again",
                Button::Primary,
                "Get a new code",
                Some(Lucide::RotateCcw),
                palette,
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SignInEvent::NewCode)))
        } else {
            let reopen = link.clone();
            parts::button(
                "sign-in-reopen",
                Button::Secondary,
                "Open the page again",
                Some(Lucide::ExternalLink),
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_page(reopen.clone(), cx)))
        };
        column.push(rise(
            v_flex()
                .w_full()
                .mt(px(28.))
                .gap(px(10.))
                .items_center()
                .child(main)
                .child(cancel)
                .into_any_element(),
            "actions",
            5,
        ));
        if !expired {
            column.push(rise(
                parts::approval_link(link, browser == Browser::Failed, palette),
                "link",
                6,
            ));
        }
        column
    }

    /// The foot: the Gateway and the version. Development builds change the Gateway here; a managed one is locked.
    fn render_foot(&self, screen: &Screen, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let locked = locked_url();
        let url = locked.clone().unwrap_or_else(|| screen.gateway_url.to_string());
        let host = url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string();
        let dot = || div().size(px(3.)).rounded_full().bg(palette.border);
        let change = (crate::channel::gateway_editable() && locked.is_none() && !self.gateway_open).then(|| {
            div()
                .id("sign-in-gateway-change")
                // 24 px tall to hit, though the line's text is shorter.
                .h(px(24.))
                .flex()
                .items_center()
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(|style| style.text_color(palette.foreground))
                .child("Change")
                .when(screen.byo && matches!(screen.auth, Auth::SignedOut { .. }), |button| {
                    super::first_connection::focusable_connection_control(button, palette.strong)
                        .aria_label("Change Nexus Gateway")
                        .px(px(2.))
                        .rounded_sm()
                })
                .on_click(cx.listener(|this, _, window, cx| this.change_gateway(window, cx)))
        });
        h_flex()
            .justify_center()
            .gap(px(10.))
            .font_family(crate::pages::ui::MONO)
            .text_size(px(12.))
            .text_color(palette.faint)
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        Icon::new(if locked.is_some() { Lucide::Lock } else { Lucide::Server })
                            .size(px(12.))
                            .text_color(palette.icon),
                    )
                    .child(host),
            )
            .when(locked.is_some(), |foot| {
                foot.child(dot()).child(div().child("Set by your organization"))
            })
            .when_some(change, |foot, change| foot.child(dot()).child(change))
            .child(dot())
            .child(crate::channel::VERSION)
            .into_any_element()
    }
}
