//! Settings › Cloud, as the Nexus app's `cloud-settings.tsx`: the two sign-ins every new cloud session's machine gets
//! from this computer, as a checklist (Claude: a setup token pasted, and more accounts a session can move to; GitHub: the person's GitHub connector, this
//! computer's own `gh` sign-in, or GitHub's device code on a running machine), and one line counting the person's cloud
//! sessions, running and asleep.
//! Nexus holds the provider account, so there is no provider key and no machine to make here: a machine starts with
//! its session. Once both steps are done, a line says so with a way to start a session. When this Nexus offers no
//! cloud machines to the person, one line says why instead.
//!
//! Every step goes through the cloud machines (`nexus_desktop_sessions::cloud`, `nexus_cloud::desktop`), so a token is kept for the
//! sign-in that saved it and reaches the connected machines at once. They run only while this build owns the store;
//! while the Nexus app runs, the page shows the setup as it saved it, read-only. Below, this build lists each cloud
//! session's machine and its state.

use futures::StreamExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_credentials::person_github::KEYCHAIN_ACCOUNT as GITHUB_ACCOUNT;
use nexus_credentials::plan_sign_in::{ANTHROPIC_ACCOUNT as CLAUDE_ACCOUNT, looks_like_setup_token};
use nexus_desktop_core::settings::Settings;

use super::desktop_app::{off_thread, read_only_note};
use super::{Ctx, palette, ui};
use crate::machines::{CloudView, NOT_HERE, Room};
use crate::palette::Palette;
use nexus_desktop_sessions::cloud::CloudAccount;
use nexus_desktop_sessions::cloud::setup_line::{self, Blocker};
use nexus_desktop_sessions::cloud::words;

/// Whether the settings nav opens this page here (true) or in the browser.
pub const NATIVE: bool = true;

/// The cloud sign-ins as Settings › Cloud last read or changed them: the account the cloud machines answered, for the
/// views that show what a new cloud session still needs (`Workspace::cloud_ui.account`). Publishing it is what drops a
/// finished step from the new session's card without a restart.
pub struct CloudAccountSaved {
    pub account: CloudAccount,
}

impl CloudAccountSaved {
    pub fn publish(account: CloudAccount, cx: &mut App) {
        cx.set_global(Self { account });
    }
}

impl Global for CloudAccountSaved {}

/// The GitHub step's Settings anchor, for a setup line that opens it (`Fix::open_at`).
pub const GITHUB_ANCHOR: &str = "cloud-github";

pub fn build(ctx: Ctx, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let view = cx.new(|cx| {
        let token = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("sk-ant-oat01-…"));
        let subscription = cx.subscribe_in(
            &token,
            window,
            |this: &mut CloudPage, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save_claude(window, cx),
                InputEvent::Change => {
                    this.typed = input.read(cx).value().to_string();
                    cx.notify();
                }
                _ => {}
            },
        );
        let extra_label = cx.new(|cx| InputState::new(window, cx).placeholder("Name, such as Work"));
        let extra_token = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("sk-ant-oat01-…"));
        let extra_typed = [&extra_label, &extra_token].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this: &mut CloudPage, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.add_account(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            )
        });
        // The cloud machines as they change, and a GitHub code on its way.
        let changes = cx.spawn(async move |this, cx| {
            let mut changes = crate::machines::get().subscribe();
            while changes.next().await.is_some() {
                while changes.try_recv().is_ok() {}
                if this.update(cx, |this, cx| this.read_machines(cx)).is_err() {
                    break;
                }
            }
        });
        let device = ctx.device.clone();
        let personal = cx.new(|cx| super::cloud_personal::CloudPersonal::new(device, cx));
        let mut page = CloudPage {
            ctx,
            personal,
            account: None,
            saved: Setup::default(),
            machines: crate::machines::get().cloud(),
            token,
            typed: String::new(),
            replacing: false,
            extra_label,
            extra_token,
            adding: false,
            confirm: None,
            busy: None,
            error: None,
            error_at: ErrorAt::Page,
            code: None,
            signing_on: None,
            _subscription: subscription,
            _extra_typed: extra_typed,
            _changes: changes,
        };
        page.load(cx);
        page
    });
    Some(view.into())
}

/// The sign-ins as the Nexus app last saved them, for the read-only page while it runs the cloud machines.
#[derive(Debug, Clone, Default, PartialEq)]
struct Setup {
    claude: Option<String>,
    claude_saved_at: Option<i64>,
    github: Option<String>,
    github_saved_at: Option<i64>,
}

impl Setup {
    /// The hints saved, each only while its secret is in the keychain (`account_now`).
    fn read(settings: &Settings, claude_saved: bool, github_saved: bool) -> Setup {
        let saved = settings.cloud.clone().unwrap_or_default();
        Setup {
            claude: saved.claude_hint.filter(|_| claude_saved),
            claude_saved_at: saved.claude_saved_at.filter(|_| claude_saved),
            github: saved.github_user.filter(|_| github_saved),
            github_saved_at: saved.github_saved_at.filter(|_| github_saved),
        }
    }

    /// Off the UI thread: the keychain may be slow.
    fn load() -> Setup {
        let vault = crate::keychain::vault();
        let (claude, github) = (vault.get(CLAUDE_ACCOUNT).is_some(), vault.get(GITHUB_ACCOUNT).is_some());
        Setup::read(&crate::desktop_settings::load(), claude, github)
    }
}

/// Which sign-in a Remove is for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Secret {
    Claude,
    /// One more Claude account, by its id.
    Extra(String),
    Github,
}

struct CloudPage {
    ctx: Ctx,
    /// The cloud setup as the cloud machines see it (`cloud_account`), while they run here.
    account: Option<Result<CloudAccount, SharedString>>,
    /// The setup as the Nexus app saved it, while it runs the cloud machines.
    saved: Setup,
    machines: Vec<CloudView>,
    /// The Claude setup token as pasted; never read back.
    token: Entity<InputState>,
    typed: String,
    /// The Claude step's form is open over a saved token.
    replacing: bool,
    /// One more Claude account: its name, and its setup token as pasted, never read back.
    extra_label: Entity<InputState>,
    extra_token: Entity<InputState>,
    /// The form for it is open.
    adding: bool,
    /// The sign-in whose Remove was pressed once.
    confirm: Option<Secret>,
    /// The action on its way: `save`, `remove`, `local` or `code`.
    busy: Option<&'static str>,
    error: Option<SharedString>,
    /// Where `error` shows: under the GitHub step's buttons for a GitHub sign-in, else under the steps.
    error_at: ErrorAt,
    /// GitHub's device code and its page, while a sign-in on a machine waits for it.
    code: Option<(String, String)>,
    /// The machine the GitHub sign-in runs on.
    signing_on: Option<String>,
    /// The switch that copies the person's own instructions and skills to the machines.
    personal: Entity<super::cloud_personal::CloudPersonal>,
    _subscription: Subscription,
    _extra_typed: [Subscription; 2],
    _changes: Task<()>,
}

/// Where the page shows its one error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorAt {
    /// Under the steps: a Claude change, a removal, or no cloud machines here.
    Page,
    /// Under the GitHub step's buttons, next to what failed: this computer's gh, or the code on a machine.
    Github,
}

impl ErrorAt {
    /// Where a failure of the action named `what` (a `CloudPage::busy` value) shows.
    fn of(what: &str) -> ErrorAt {
        match what {
            "local" | "code" => ErrorAt::Github,
            _ => ErrorAt::Page,
        }
    }
}

/// Runs `work` on the cloud machines' runtime, and hands its answer to `then` on the UI thread.
fn on_runtime<T: Send + 'static>(
    cx: &mut Context<CloudPage>,
    work: impl Future<Output = T> + Send + 'static,
    then: impl FnOnce(&mut CloudPage, T, &mut Context<CloudPage>) + 'static,
) {
    let (answer, answered) = futures::channel::oneshot::channel();
    crate::code_run::runtime().spawn(async move {
        let _ = answer.send(work.await);
    });
    cx.spawn(async move |this, cx| {
        if let Ok(value) = answered.await {
            let _ = this.update(cx, |this, cx| {
                then(this, value, cx);
                cx.notify();
            });
        }
    })
    .detach();
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// "Oct 21", or "Oct 21, 2025" in another year (`shortDate`).
fn short_date(ms: i64, now: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (year, month, day) = civil(ms);
    let (this_year, _, _) = civil(now);
    let name = MONTHS[(month - 1).clamp(0, 11) as usize];
    if year == this_year {
        format!("{name} {day}")
    } else {
        format!("{name} {day}, {year}")
    }
}

/// The civil date of Unix milliseconds (Howard Hinnant's algorithm).
fn civil(ms: i64) -> (i64, i64, i64) {
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

impl CloudPage {
    fn load(&mut self, cx: &mut Context<Self>) {
        match nexus_desktop_sessions::cloud::get() {
            Some(cloud) => on_runtime(cx, async move { cloud.account().await }, |this, account, cx| {
                this.account_arrived(Ok(account), cx);
            }),
            None => off_thread(cx, Setup::load, |this, setup, _| this.saved = setup),
        }
    }

    /// The setup as the cloud machines just answered: the page shows it, and the app hears it
    /// ([`CloudAccountSaved`]), so the new session's card drops the step the person just finished. An error is not
    /// published: there is no account to show.
    fn account_arrived(&mut self, account: Result<CloudAccount, SharedString>, cx: &mut Context<Self>) {
        if let Ok(account) = &account {
            CloudAccountSaved::publish(account.clone(), cx);
        }
        self.account = Some(account);
    }

    /// Try again on a setup that failed to read: the machines are listed again first, so the answer is fresh.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        self.account = None;
        on_runtime(
            cx,
            async move {
                let synced = cloud.sync().await;
                (synced, cloud.account().await)
            },
            |this, (synced, account), cx| this.account_arrived(setup_line::read_again(synced, account), cx),
        );
        cx.notify();
    }

    /// Why cloud machines can't run for the person, at the top of the page, with its fix.
    fn render_blocked(&self, blocker: &Blocker, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let retry = crate::setup::Fix::act(move |_, cx| {
            if let Err(error) = this.update(cx, |this, cx| this.read_again(cx)) {
                eprintln!("nexus-desktop-gpui: cloud settings: read again: {error}");
            }
        });
        let line = setup_line::line(blocker, &self.ctx.org_name, retry);
        div().pb(px(12.)).children(crate::setup::slot(
            "cloud-settings-setup",
            Some(line),
            &self.ctx.fixer,
            palette,
            cx,
        ))
    }

    fn read_machines(&mut self, cx: &mut Context<Self>) {
        let machines = crate::machines::get();
        self.machines = machines.cloud();
        if let Some(machine) = self.signing_on.clone()
            && let Some(login) = machines.github_login(&machine)
        {
            match login["state"].as_str() {
                Some("code") => {
                    let code = login["code"].as_str().unwrap_or_default().to_string();
                    let link = login["link"]
                        .as_str()
                        .unwrap_or("https://github.com/login/device")
                        .to_string();
                    if self.code.as_ref().is_none_or(|(shown, _)| *shown != code) {
                        crate::external_link::open(&link, cx);
                    }
                    self.code = Some((code, link));
                }
                Some("done") => {
                    self.code = None;
                    self.signing_on = None;
                    self.busy = None;
                    self.load(cx);
                }
                _ => {
                    self.code = None;
                    self.signing_on = None;
                    self.busy = None;
                    self.error = login["error"].as_str().map(|error| error.to_string().into());
                    self.error_at = ErrorAt::Github;
                }
            }
        }
        cx.notify();
    }

    /// One of the cloud machines' account changes, on their runtime; the answer is the account as it stands.
    fn act(
        &mut self,
        what: &'static str,
        work: impl FnOnce(
            nexus_desktop_sessions::cloud::Cloud,
        ) -> futures::future::BoxFuture<'static, Result<CloudAccount, String>>
        + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            self.error = Some(NOT_HERE.into());
            self.error_at = ErrorAt::Page;
            cx.notify();
            return;
        };
        self.busy = Some(what);
        self.error = None;
        on_runtime(cx, work(cloud), move |this, done, cx| {
            this.busy = None;
            this.confirm = None;
            match done {
                Ok(account) => {
                    this.account_arrived(Ok(account), cx);
                    this.replacing = false;
                    this.adding = false;
                }
                Err(error) => {
                    this.error = Some(error.into());
                    this.error_at = ErrorAt::of(what);
                }
            }
        });
        cx.notify();
    }

    fn save_claude(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.typed.trim().to_string();
        if !looks_like_setup_token(&token) {
            return;
        }
        self.token.update(cx, |state, cx| state.set_value("", window, cx));
        self.typed.clear();
        self.act(
            "save",
            move |cloud| Box::pin(async move { cloud.claude_set(&token) }),
            cx,
        );
    }

    /// The name and token typed for one more account, when both can be saved.
    fn typed_account(&self, cx: &App) -> Option<(String, String)> {
        let label = self.extra_label.read(cx).value().trim().to_string();
        let token = self.extra_token.read(cx).value().trim().to_string();
        (!label.is_empty() && looks_like_setup_token(&token)).then_some((label, token))
    }

    fn add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((label, token)) = self.typed_account(cx).filter(|_| self.busy.is_none()) else {
            return;
        };
        self.clear_account_form(window, cx);
        self.act(
            "add",
            move |cloud| Box::pin(async move { cloud.claude_account_add(&label, &token) }),
            cx,
        );
    }

    fn clear_account_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.extra_label, &self.extra_token] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
    }

    fn remove(&mut self, secret: Secret, cx: &mut Context<Self>) {
        if self.confirm.as_ref() != Some(&secret) {
            self.confirm = Some(secret);
            cx.notify();
            return;
        }
        self.act(
            "remove",
            move |cloud| {
                Box::pin(async move {
                    match secret {
                        Secret::Claude => cloud.claude_clear(),
                        Secret::Extra(id) => cloud.claude_account_remove(&id),
                        Secret::Github => cloud.github_clear(),
                    }
                })
            },
            cx,
        );
    }

    fn use_local_github(&mut self, cx: &mut Context<Self>) {
        self.act(
            "local",
            |cloud| Box::pin(async move { cloud.github_use_local().await }),
            cx,
        );
    }

    /// GitHub's device code on a running machine: the code arrives on `cloud:github`, and the token it gets is kept here.
    fn sign_in_with_code(&mut self, machine: String, cx: &mut Context<Self>) {
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("code");
        self.error = None;
        self.signing_on = Some(machine.clone());
        on_runtime(
            cx,
            async move { cloud.github_login(&machine).await },
            |this, started, _| {
                if let Err(error) = started {
                    this.busy = None;
                    this.signing_on = None;
                    this.error = Some(error.into());
                    this.error_at = ErrorAt::Github;
                }
            },
        );
        cx.notify();
    }

    /// The error, when it belongs at `at`.
    fn error_here(&self, at: ErrorAt) -> Option<SharedString> {
        self.error.clone().filter(|_| self.error_at == at)
    }

    fn button(&self, id: &'static str, label: &'static str, primary: bool, palette: Palette) -> Stateful<Div> {
        if self.busy.is_some() {
            ui::disabled_button(id, label, palette)
        } else if primary {
            ui::primary_button(id, label, palette)
        } else {
            ui::button(id, label, palette)
        }
    }

    fn remove_button(&self, secret: Secret, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(match &secret {
            Secret::Claude => "cloud-claude-remove".to_string(),
            Secret::Extra(id) => format!("cloud-claude-remove-{id}"),
            Secret::Github => "cloud-github-remove".to_string(),
        });
        if self.busy.is_some() {
            return ui::disabled_button(id, "Remove", palette).into_any_element();
        }
        let label = if self.confirm.as_ref() == Some(&secret) {
            "Remove?"
        } else {
            "Remove"
        };
        ui::danger_button(id, label, palette)
            .on_click(cx.listener(move |this, _, _, cx| this.remove(secret.clone(), cx)))
            .into_any_element()
    }

    /// One step: its number (a check once done), its name and where it stands, its actions, and what it needs below.
    fn step(n: usize, done: bool, title: &'static str, summary: String, action: AnyElement, palette: Palette) -> Div {
        let mark = if done { "✓".to_string() } else { n.to_string() };
        h_flex()
            .gap(px(12.))
            .items_start()
            .pt(px(12.))
            .child(
                div()
                    .size(px(20.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .bg(if done { palette.primary } else { palette.hover })
                    .text_color(if done {
                        palette.primary_foreground
                    } else {
                        palette.muted
                    })
                    .child(mark),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(div().text_size(px(13.)).text_color(palette.strong).child(title))
                            .child(div().text_size(px(12.)).text_color(palette.faint).child(summary)),
                    )
                    .child(h_flex().flex_none().gap(px(6.)).child(action)),
            )
    }

    /// A command to run in a terminal, with Copy, as the Nexus app's `Command`.
    fn command(text: &'static str, palette: Palette) -> Div {
        h_flex()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .bg(palette.hover)
                    .font_family(ui::MONO)
                    .text_size(px(12.))
                    .text_color(palette.foreground)
                    .child(text),
            )
            .child(
                ui::button(SharedString::from(format!("cloud-copy-{text}")), "Copy", palette)
                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.into()))),
            )
    }

    fn render_claude(&self, account: &CloudAccount, palette: Palette, cx: &mut Context<Self>) -> Div {
        let claude = &account.claude;
        let now = now_ms();
        let valid = looks_like_setup_token(&self.typed);
        let save = if valid && self.busy.is_none() {
            ui::primary_button(
                "cloud-claude-save",
                if self.busy == Some("save") { "Saving…" } else { "Save" },
                palette,
            )
            .on_click(cx.listener(|this, _, window, cx| this.save_claude(window, cx)))
            .into_any_element()
        } else {
            ui::disabled_button("cloud-claude-save", "Save", palette).into_any_element()
        };
        let form = v_flex()
            .gap(px(8.))
            .pl(px(32.))
            .pt(px(8.))
            .child(ui::note("Run this in a terminal, then paste what it prints:", palette))
            .child(Self::command("claude setup-token", palette))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(ui::input_box(&self.token, palette).font_family(ui::MONO))
                    .child(save),
            )
            .when(!self.typed.trim().is_empty() && !valid, |form| {
                form.child(ui::note(
                    "That isn't a setup token. It starts with sk-ant-oat.",
                    palette,
                ))
            })
            .child(ui::note(
                "Kept in this computer's keychain and on your cloud machines only. Nexus never sees it.",
                palette,
            ));
        if !claude.connected {
            return v_flex()
                .child(Self::step(
                    1,
                    false,
                    "Claude",
                    "Claude sessions on Cloud run on your own Claude plan.".into(),
                    div().into_any_element(),
                    palette,
                ))
                .child(form);
        }
        let mut summary = format!("Your Claude plan, token {}", claude.hint.clone().unwrap_or_default());
        if let Some(at) = claude.saved_at {
            summary.push_str(&format!(" · saved {}", short_date(at, now)));
        }
        let warning = words::token_warning(claude.saved_at, now);
        let actions = h_flex()
            .gap(px(6.))
            .child(
                self.button(
                    "cloud-claude-replace",
                    if self.replacing { "Cancel" } else { "Replace" },
                    false,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.replacing = !this.replacing;
                    cx.notify();
                })),
            )
            .child(self.remove_button(Secret::Claude, palette, cx));
        v_flex()
            .child(Self::step(
                1,
                true,
                "Claude",
                summary,
                actions.into_any_element(),
                palette,
            ))
            .children(warning.map(|warning| div().pl(px(32.)).child(ui::error_line(warning, palette))))
            .when(self.replacing, |step| step.child(form))
            .child(self.render_more_accounts(account, palette, cx))
    }

    /// The other Claude accounts a cloud session can fork onto or switch to, and the form for one more.
    fn render_more_accounts(&self, account: &CloudAccount, palette: Palette, cx: &mut Context<Self>) -> Div {
        let now = now_ms();
        let rows: Vec<Div> = account
            .claude_accounts
            .iter()
            .map(|extra| {
                let detail = format!("Token {} · saved {}", extra.hint, short_date(extra.saved_at, now));
                ui::row(palette)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(ui::two_lines(extra.label.clone(), detail, palette)),
                    )
                    .child(self.remove_button(Secret::Extra(extra.id.clone()), palette, cx))
            })
            .collect();
        let toggle = self
            .button(
                "cloud-claude-add",
                if self.adding {
                    "Cancel"
                } else {
                    "Add another Claude account"
                },
                false,
                palette,
            )
            .when(self.busy.is_none(), |button| {
                button.on_click(cx.listener(|this, _, window, cx| {
                    this.adding = !this.adding;
                    this.clear_account_form(window, cx);
                    cx.notify();
                }))
            });
        let save = match self.typed_account(cx).filter(|_| self.busy.is_none()) {
            Some(_) => ui::primary_button("cloud-claude-add-save", "Save", palette)
                .on_click(cx.listener(|this, _, window, cx| this.add_account(window, cx)))
                .into_any_element(),
            None => ui::disabled_button("cloud-claude-add-save", "Save", palette).into_any_element(),
        };
        let form = v_flex()
            .gap(px(8.))
            .child(ui::note(
                "Sign in to the other account when this command opens the browser, then paste what it prints:",
                palette,
            ))
            .child(Self::command("claude setup-token", palette))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(ui::input_box(&self.extra_label, palette))
                    .child(ui::input_box(&self.extra_token, palette).font_family(ui::MONO))
                    .child(save),
            )
            .child(ui::note(
                "Kept in this computer's keychain. It goes to a cloud machine only when you pick it for a session there.",
                palette,
            ));
        v_flex()
            .pl(px(32.))
            .pt(px(8.))
            .gap(px(8.))
            .children(rows)
            .when(self.adding, |more| more.child(form))
            .child(h_flex().child(toggle))
    }

    fn render_github(&self, account: &CloudAccount, palette: Palette, cx: &mut Context<Self>) -> Div {
        let github = &account.github;
        if github.connected {
            // A person who connected the GitHub connector keeps no sign-in here: Remove has nothing to forget.
            let connector = github.via.as_deref() == Some("connector");
            let mut summary = words::github_step_line(github.user.as_deref(), github.via.as_deref());
            if let Some(at) = github.saved_at.filter(|_| !connector) {
                summary.push_str(&format!(" · saved {}", short_date(at, now_ms())));
            }
            summary.push_str(". Pushes and pull requests are yours.");
            let local = if self.busy == Some("local") {
                "Checking…"
            } else {
                "Update from this computer"
            };
            let actions = h_flex()
                .gap(px(6.))
                .child(
                    self.button("cloud-github-local", local, false, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.use_local_github(cx))),
                )
                .when(!connector, |actions| {
                    actions.child(self.remove_button(Secret::Github, palette, cx))
                });
            return v_flex()
                .child(Self::step(
                    2,
                    true,
                    "GitHub",
                    summary,
                    actions.into_any_element(),
                    palette,
                ))
                .children(
                    self.error_here(ErrorAt::Github)
                        .map(|error| div().pl(px(32.)).child(ui::error_line(error, palette))),
                );
        }
        let head = Self::step(
            2,
            false,
            "GitHub",
            "So the agent can clone your repositories, push branches and open pull requests as you.".into(),
            div().into_any_element(),
            palette,
        );
        if let Some((code, link)) = self.code.clone() {
            let copy = code.clone();
            return v_flex().child(head).child(
                v_flex()
                    .gap(px(8.))
                    .pl(px(32.))
                    .pt(px(8.))
                    .child(ui::note("Enter this code on the GitHub page that opened:", palette))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_family(ui::MONO)
                                    .text_size(px(16.))
                                    .text_color(palette.strong)
                                    .child(code),
                            )
                            .child(
                                ui::button("cloud-github-copy", "Copy the code", palette).on_click(cx.listener(
                                    move |_, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    },
                                )),
                            ),
                    )
                    .child(
                        h_flex().child(
                            ui::button("cloud-github-open", "Open GitHub again", palette)
                                .on_click(cx.listener(move |_, _, _, cx| crate::external_link::open(&link, cx))),
                        ),
                    ),
            );
        }
        // GitHub's device code runs on a machine: any cloud machine running now will do.
        let running = self
            .machines
            .iter()
            .find(|machine| matches!(machine.status, nexus_remote::machine::Status::Connected { .. }))
            .map(|machine| machine.id.clone());
        let local = if self.busy == Some("local") {
            "Checking…"
        } else {
            "Use this computer's GitHub"
        };
        let mut buttons = h_flex().gap(px(8.)).child(
            self.button("cloud-github-local", local, true, palette)
                .on_click(cx.listener(|this, _, _, cx| this.use_local_github(cx))),
        );
        if let Some(machine) = running {
            let label = if self.busy == Some("code") {
                "Waiting for GitHub…"
            } else {
                "Sign in with a code"
            };
            buttons = buttons.child(
                self.button("cloud-github-code", label, false, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.sign_in_with_code(machine.clone(), cx))),
            );
        }
        v_flex().child(head).child(
            v_flex()
                .gap(px(8.))
                .pl(px(32.))
                .pt(px(8.))
                .child(ui::note(
                    "This uses the GitHub sign-in of gh on this computer. Not signed in there? Run this first:",
                    palette,
                ))
                .child(Self::command("gh auth login", palette))
                .child(buttons)
                .children(
                    self.error_here(ErrorAt::Github)
                        .map(|error| ui::error_line(error, palette)),
                ),
        )
    }

    /// The setup as the Nexus app saved it, while it runs the cloud machines: no actions.
    fn render_saved(&self, palette: Palette) -> Div {
        let now = now_ms();
        let line = |name: &'static str, value: &Option<String>, at: Option<i64>, missing: &'static str| {
            let detail = match (value, at) {
                (Some(value), Some(at)) => format!("{value} · saved {}", short_date(at, now)),
                (Some(value), None) => value.clone(),
                (None, _) => missing.to_string(),
            };
            ui::setting(
                name,
                detail,
                ui::badge(if value.is_some() { "Done" } else { "Not set up" }, palette),
                palette,
            )
        };
        v_flex()
            .child(line(
                "Claude",
                &self.saved.claude,
                self.saved.claude_saved_at,
                "Claude sessions on Cloud run on your own Claude plan.",
            ))
            .child(line(
                "GitHub",
                &self.saved.github,
                self.saved.github_saved_at,
                "So the agent can clone your repositories, push branches and open pull requests as you.",
            ))
    }

    fn render_machine(&self, machine: &CloudView, palette: Palette) -> Div {
        let view = words::cloud_view(&machine.info, &machine.status, now_ms());
        let title = machine.info.title.clone().unwrap_or_else(|| "Cloud session".into());
        ui::row(palette)
            .child(v_flex().flex_1().min_w(px(0.)).child(ui::two_lines(
                title,
                view.detail.unwrap_or_else(|| machine.label(Room::Wide)),
                palette,
            )))
            .child(ui::badge(view.label, palette))
    }
}

fn start_button(palette: Palette, enabled: bool) -> Stateful<Div> {
    if enabled {
        ui::primary_button("cloud-start", "Start a session", palette)
    } else {
        ui::disabled_button("cloud-start", "Start a session", palette)
    }
}

pub(super) fn build_locked(cx: &mut App) -> AnyView {
    ui::locked_page(cx, |palette| {
        v_flex().child(start_button(palette, false)).into_any_element()
    })
}

impl Render for CloudPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let mut page = v_flex().w_full().children(read_only_note(palette));
        if nexus_desktop_sessions::cloud::get().is_none() {
            page = page
                .child(ui::section_head("Set up", palette))
                .child(self.render_saved(palette));
        } else {
            let blocker = self.account.as_ref().and_then(Blocker::of);
            match (self.account.clone(), blocker) {
                (None, _) => page = page.child(ui::note("Reading your cloud setup…", palette)),
                (Some(_), Some(blocker)) => page = page.child(self.render_blocked(&blocker, palette, cx)),
                (Some(Err(_)), None) => {}
                (Some(Ok(account)), None) => {
                    let done = usize::from(account.claude.connected) + usize::from(account.github.connected);
                    if done == 2 {
                        let start = self.ctx.new_cloud_session.clone();
                        page = page.child(
                            h_flex()
                                .gap(px(12.))
                                .py(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(13.5))
                                        .text_color(palette.strong)
                                        .child("Ready. Pick Cloud when you start a session."),
                                )
                                .child(start_button(palette, true).on_click(move |_, window, cx| start(window, cx))),
                        );
                    }
                    page = page
                        .child(
                            h_flex()
                                .justify_between()
                                .child(ui::section_head("Set up", palette))
                                .when(done < 2, |head| {
                                    head.child(ui::note(format!("{done} of 2 done"), palette))
                                }),
                        )
                        .child(self.render_claude(&account, palette, cx))
                        // The project menu's "GitHub isn't connected" opens here (`GITHUB_ANCHOR`).
                        .child({
                            let step = self.render_github(&account, palette, cx);
                            self.ctx.settings_fields.field(GITHUB_ANCHOR, step, None, cx)
                        })
                        .child(div().pt(px(12.)).child(ui::note(
                            "Codex needs nothing here: on Cloud it runs on Team API. Your ChatGPT sign-in stays on \
                             this computer.",
                            palette,
                        )))
                        .child(ui::section_head("Your agent setup", palette))
                        .child(self.personal.clone());
                }
            }
        }
        page = page
            .children(
                self.error_here(ErrorAt::Page)
                    .map(|error| div().pt(px(8.)).child(ui::error_line(error, palette))),
            )
            .child(div().pt(px(16.)).child(ui::note(
                format!(
                    "{}. Each cloud session has its own machine. It sleeps when the agent is done and you are away, \
                     and archiving the session deletes it.",
                    words::counts_line(words::session_counts(&self.machines))
                ),
                palette,
            )));
        let shown: Vec<&CloudView> = self
            .machines
            .iter()
            .filter(|machine| machine.info.state != nexus_desktop_sessions::cloud::CloudState::Gone)
            .collect();
        if !shown.is_empty() {
            page = page.child(ui::section_head("Your cloud sessions", palette));
            for machine in shown {
                page = page.child(self.render_machine(machine, palette));
            }
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use nexus_desktop_core::cloud as account;

    #[test]
    fn a_github_sign_in_error_shows_by_its_step() {
        assert_eq!(ErrorAt::of("local"), ErrorAt::Github);
        assert_eq!(ErrorAt::of("code"), ErrorAt::Github);
        assert_eq!(ErrorAt::of("save"), ErrorAt::Page);
        assert_eq!(ErrorAt::of("remove"), ErrorAt::Page);
    }

    #[test]
    fn reads_what_the_nexus_app_set_up() {
        let mut settings = Settings::default();
        account::change_account(&mut settings, |saved| {
            account::claude_saved(saved, "sk-ant-oat01-abcdefghijklmnopqrstuvwxyz0123", 1_762_300_800_000);
            account::github_saved(saved, "octo".into(), 1_762_300_800_000);
        });
        let setup = Setup::read(&settings, true, true);
        assert_eq!(setup.claude.as_deref(), Some("sk-ant-oat…0123"));
        assert_eq!(setup.github.as_deref(), Some("octo"));
        // A hint whose secret left the keychain is not shown.
        assert_eq!(Setup::read(&settings, false, true).claude, None);
    }

    #[test]
    fn dates_read_as_the_nexus_app_writes_them() {
        let now = 1_762_300_800_000; // 2025-11-05
        assert_eq!(short_date(now, now), "Nov 5");
        assert_eq!(short_date(1_729_468_800_000, now), "Oct 21, 2024");
    }
}
