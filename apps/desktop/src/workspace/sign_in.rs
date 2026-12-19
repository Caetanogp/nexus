//! The window's side of sign-in. The page is its own view (`SignIn`, `sign_in_view.rs`); the window holds it with its
//! subscription and answers its `SignInEvent`s: it starts the browser or key sign-in on the Gateway, cancels it,
//! asks for a new code, and checks each second whether a local workspace's code expired.

use std::time::Duration;

use gpui_kit::*;

use super::sign_in_view::{Screen, SignIn, SignInEvent, locked_url};
use super::{Auth, Workspace};

/// The sign-in page's view, and the window's subscription to its events.
pub(super) struct SignInSlot {
    pub(super) view: Entity<SignIn>,
    _events: Subscription,
}

impl SignInSlot {
    pub(super) fn new(url: &str, window: &mut Window, cx: &mut Context<Workspace>) -> SignInSlot {
        let view = cx.new(|cx| SignIn::new(url, window, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event: &SignInEvent, window, cx| {
            this.on_sign_in_event(*event, window, cx)
        });
        SignInSlot { view, _events: events }
    }
}

impl Workspace {
    fn on_sign_in_event(&mut self, event: SignInEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SignInEvent::Submit => self.submit_sign_in(window, cx),
            SignInEvent::Cancel => self.cancel_sign_in_attempt(window, cx),
            SignInEvent::NewCode => {
                self.gateway.cancel_device_sign_in();
                self.auth = Auth::Checking;
                self.gateway.begin_device_sign_in();
                cx.notify();
            }
            SignInEvent::Switched => {
                if matches!(self.auth, Auth::SignedOut { .. }) {
                    self.auth = Auth::SignedOut { error: None };
                }
                cx.notify();
            }
            SignInEvent::ContinueWithoutAccount => self.continue_without_account(window, cx),
            SignInEvent::Tick => {
                if self.local_mode.signing_in
                    && matches!(self.auth, Auth::Waiting { deadline, .. } if deadline <= cx.background_executor().now())
                {
                    self.gateway.cancel_device_sign_in();
                    self.finish_sign_in_attempt(Some("The sign-in code expired.".into()), window, cx);
                }
                if !matches!(self.auth, Auth::Waiting { .. }) {
                    self.sign_in.view.update(cx, |view, _| view.stop_countdown());
                }
            }
        }
    }

    /// A code arrived: show it with its link at once, open the browser, and wait for approval with a countdown that
    /// ticks every second. The screen says whether the browser opened (`SignIn::open_page`).
    pub(super) fn sign_in_code(
        &mut self,
        user_code: String,
        link: String,
        expires_in: f64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seconds = if expires_in.is_finite() && expires_in > 0. {
            expires_in
        } else {
            600.
        };
        let link = SharedString::from(link);
        self.auth = Auth::Waiting {
            user_code: user_code.into(),
            link: link.clone(),
            deadline: cx.background_executor().now() + Duration::from_secs_f64(seconds),
        };
        self.sign_in.view.update(cx, |view, cx| {
            view.count_down(Duration::from_secs_f64(seconds), cx);
            view.open_page(link, cx);
        });
    }

    /// The browser approved this window's code: the window comes back in front of the browser.
    pub(super) fn return_from_browser(&self, window: &mut Window, cx: &mut App) {
        cx.activate(true);
        window.activate_window();
    }

    pub(super) fn submit_browser_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in.view.update(cx, |view, _| view.use_browser());
        self.submit_sign_in(window, cx);
    }

    pub(super) fn cancel_sign_in_attempt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gateway.cancel_device_sign_in();
        self.finish_sign_in_attempt(None, window, cx);
    }

    /// Sign in the way the form shows: the browser, or the API key. On a development build, a changed Gateway is saved
    /// first and the app starts again on it, then signs in there.
    pub(super) fn submit_sign_in(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.auth, Auth::Restoring | Auth::Checking | Auth::Waiting { .. }) {
            return;
        }
        let attempt = self.sign_in.view.update(cx, |view, cx| view.attempt(cx));
        if crate::channel::gateway_editable() && locked_url().is_none() {
            let typed = attempt.gateway;
            if !typed.is_empty() && typed != self.gateway.url().trim_end_matches('/') {
                if !(typed.starts_with("https://") || typed.starts_with("http://")) {
                    self.sign_in.view.update(cx, |view, _| view.open_gateway());
                    self.auth = Auth::SignedOut {
                        error: Some("The Gateway address starts with https://.".into()),
                    };
                    cx.notify();
                    return;
                }
                crate::paths::save_app_gateway_url(&typed);
                restart(if attempt.key_mode { "--sign-in-key" } else { "--sign-in" }, cx);
                return;
            }
        }
        self.auth = Auth::Checking;
        if attempt.key_mode {
            self.gateway.begin_key_sign_in(attempt.key);
        } else {
            self.gateway.begin_device_sign_in();
        }
        cx.notify();
    }

    /// The sign-in page as the window shows it now: the view, handed the sign-in's state and the Gateway.
    pub(super) fn render_sign_in(&self, cx: &mut Context<Self>) -> AnyElement {
        let screen = Screen {
            auth: self.auth.clone(),
            gateway_url: self.gateway.url().to_string().into(),
            signing_in: self.local_mode.signing_in,
            byo: self.byo_entry(),
            mark: self.onboarding.mark.clone(),
        };
        self.sign_in.view.update(cx, |view, _| view.show(screen));
        self.sign_in.view.clone().into_any_element()
    }
}

/// Start this app again with `arg`, on the Gateway just saved, and quit this copy.
fn restart(arg: &str, cx: &mut App) {
    if let Ok(exe) = std::env::current_exe() {
        let started = std::process::Command::new(exe)
            .arg(arg)
            .env("NEXUS_RESTARTED", "1")
            .env_remove("NEXUS_URL")
            .spawn();
        if started.is_ok() {
            cx.quit();
        }
    }
}
