//! Settings' sections drawn by the workspace itself (`ui/src/components/nexus-ui/settings/`): Preferences' Appearance,
//! Notifications and Shortcuts, Keys and Account. Appearance is this computer's (`paths::AppSettings`); notification
//! channels and API keys live on Gateway. The shell around them, its nav and its stacked pages are `settings_shell.rs`.

use crate::pages::PageExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::settings_shell::{RowStatus, Shell};
use super::{ThemeChoice, View, Workspace, glyph};
use crate::i18n::tr;
use crate::pages::{PageId, ui};
use crate::palette::Palette;
use crate::settings::{
    ApiToken, ChannelPreferences, ChannelSetting, GROUPS, MonthReport, MonthReportPreference, NewToken,
};
use crate::ui::tooltip::Tip as _;
use nexus_desktop_core::org_locks::LockedSetting;
use nexus_desktop_ui::colour_theme;
use nexus_desktop_ui::colour_theme_account::{self, Account};

// The theme cards live beside this file, so the Appearance section stays one call here.
#[path = "theme_cards.rs"]
pub(super) mod theme_cards;
#[path = "transparency_tune.rs"]
pub(super) mod transparency_tune;
// This computer's part of Notifications: the pause, "Your work" and the muted sessions.
#[path = "notifications_view.rs"]
pub(super) mod notifications_view;
// The organization table's head, rows and columns, so heads and cells share one width.
#[path = "channel_table.rs"]
mod channel_table;

/// The channels a person turns on per group. The Inbox is not one: it always gets every group.
const CHANNELS: [(&str, &str, Lucide); 2] = [("email", "Email", Lucide::Mail), ("push", "Push", Lucide::Smartphone)];
/// The "This computer" column's head, after the channels'.
const COMPUTER: (&str, Lucide) = ("This computer", Lucide::Laptop);

/// A section of Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsSection {
    Appearance,
    Notifications,
    ApiKeys,
    Shortcuts,
    Account,
    LocalProviders,
    GatewayLink(super::settings_registry::Dest),
    /// A page drawn by `pages/`.
    Page(PageId),
    /// Account › Assistant's page: what the Assistant knows and does, and the pause (`settings_assistant.rs`).
    Assistant,
    /// One of the Assistant's views, inside Settings under "Nexus › <view>".
    AssistantView(crate::pages::assistant_views::Part),
}

impl SettingsSection {
    pub(super) fn label(self) -> &'static str {
        match self {
            SettingsSection::Appearance => "Appearance",
            SettingsSection::Notifications => "Notifications",
            SettingsSection::ApiKeys => "API keys",
            SettingsSection::Shortcuts => "Keyboard shortcuts",
            SettingsSection::Account => "Account",
            SettingsSection::LocalProviders => "Local providers",
            SettingsSection::GatewayLink(dest) => dest.title(),
            SettingsSection::Page(id) => id.label(),
            SettingsSection::Assistant => "Nexus",
            SettingsSection::AssistantView(part) => part.title(),
        }
    }
}

/// What Settings shows.
pub(super) struct SettingsState {
    pub notifications: ChannelPreferences,
    /// "Monthly usage report", under Usage and billing in "Email and phone".
    pub month_report: MonthReportPreference,
    /// This computer's notification settings and why a change did not save (`notifications_view.rs`).
    pub this_computer: notifications_view::ThisComputer,
    pub tokens: Option<Result<Vec<ApiToken>, SharedString>>,
    pub token_label: Entity<InputState>,
    /// The key just made, shown once until the person leaves the section.
    pub new_token: Option<NewToken>,
    pub token_note: Option<SharedString>,
    pub creating: bool,
    /// The key whose Revoke was pressed once, waiting for the second press.
    pub confirm_revoke: Option<String>,
    /// When Copy was last pressed on the new key's secret: its check shows for a moment (`api_keys_view.rs`).
    pub copied: Option<std::time::Instant>,
    /// The install ID usage data had, shown once after it was turned off (PRIVACY.md, "The install ID").
    pub last_install_id: Option<String>,
    /// The signed-in apps opened to show each of their sign-ins, by `api_keys_view::App::key`.
    pub open_apps: std::collections::HashSet<String>,
    pub scroll: ScrollHandle,
    pub shortcuts: Entity<super::shortcuts_page::ShortcutsPage>,
    /// The nav, search, stacked pages and row feedback (`settings_shell.rs`).
    pub shell: Shell,
    /// Transparency's Fine-tune: open or not, and its sliders (`transparency_tune.rs`).
    pub tune: transparency_tune::Tune,
    /// "Mark a found setting"'s Fine-tune: open or not, and its sliders (`found_mark_setting.rs`).
    pub found_tune: super::found_mark_setting::FoundTune,
    /// Language's picker: its menu, and "Back to …" after a change (`language_picker.rs`).
    pub language: super::language_picker::Picker,
    _subscription: Subscription,
}

impl SettingsState {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> SettingsState {
        let token_label =
            cx.new(|cx| InputState::new(window, cx).placeholder("Name, such as \u{201c}CI deploy bot\u{201d}"));
        let subscription = cx.subscribe_in(&token_label, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.create_token(window, cx),
                // Create key waits for a name: each keystroke may turn it on or off.
                InputEvent::Change => cx.notify(),
                _ => {}
            }
        });
        let scroll = ScrollHandle::new();
        let shell = Shell::new(window, scroll.clone(), cx);
        SettingsState {
            notifications: ChannelPreferences::default(),
            month_report: MonthReportPreference::default(),
            this_computer: Default::default(),
            tokens: None,
            token_label,
            new_token: None,
            token_note: None,
            creating: false,
            confirm_revoke: None,
            copied: None,
            last_install_id: None,
            open_apps: Default::default(),
            scroll,
            shortcuts: cx.new(|cx| super::shortcuts_page::ShortcutsPage::new(window, cx)),
            shell,
            tune: Default::default(),
            found_tune: Default::default(),
            language: Default::default(),
            _subscription: subscription,
        }
    }

    pub(super) fn clear_account(&mut self) {
        self.shell.account_ctx = None;
        self.shell.views.retain(|(section, _)| {
            matches!(section, super::SettingsSection::LocalProviders)
                || matches!(section, super::SettingsSection::Page(id) if matches!(id.builder(), crate::pages::Builder::Device(_)))
        });
        self.shell.status.clear();
        self.shell.fields.clear();
        self.notifications = ChannelPreferences::default();
        self.month_report = MonthReportPreference::default();
        self.tokens = None;
        self.new_token = None;
        self.token_note = None;
        self.creating = false;
        self.confirm_revoke = None;
        self.copied = None;
        self.open_apps.clear();
    }
}

/// The theme saved on this computer; System when none is.
pub(super) fn saved_theme() -> ThemeChoice {
    ThemeChoice::saved()
}

/// Wear this computer's own colour theme, kept while theme sync is off; Nexus's look when it has none. The windows
/// draw it from their next frame.
fn wear_local_colour_theme() {
    let account = crate::paths::local_colour_theme()
        .and_then(|record| Account::read(&record))
        .unwrap_or_else(Account::nexus);
    log::info!("colour theme: this computer's own, {:?}", account.selected);
    colour_theme::set_active(account.worn());
    colour_theme_account::remember(Some(account));
}

impl Workspace {
    /// Pick the theme and keep it for the next launch.
    pub(super) fn set_theme(&mut self, choice: ThemeChoice, cx: &mut Context<Self>) {
        self.theme = choice;
        let theme = match choice {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        };
        // The theme applies at once. A failed save says so: the next launch opens with the saved one.
        let status = match crate::paths::save_app_settings(&crate::paths::AppSettings {
            theme: Some(theme.into()),
        }) {
            Ok(()) => RowStatus::Saved(std::time::Instant::now()),
            Err(error) => RowStatus::Failed(format!("Applied until Nexus quits, but not kept. {error}").into()),
        };
        self.set_row_status("theme", status, cx);
    }

    /// Read the colour theme on the person's account, when account themes are on (`colour_theme::enabled`). With theme
    /// sync off, wear this computer's own choice instead, and ask the account nothing.
    pub(super) fn load_colour_theme(&self) {
        if !nexus_desktop_ui::colour_theme::enabled() {
            log::debug!(
                "colour theme: off ({} is not 1)",
                nexus_desktop_ui::colour_theme::SWITCH
            );
            return;
        }
        if !crate::paths::colour_theme_sync() {
            wear_local_colour_theme();
            return;
        }
        match self.account_gateway() {
            Some(account) => account.load_colour_theme(),
            None => log::info!("colour theme: not read, no account Gateway yet"),
        }
    }

    /// Wear the account's colour theme, and keep its record for the picker. A failed read keeps what the windows wear
    /// now; Nexus's look at first. The account's copy wins over a choice made here, as web adopts it. A read that lands
    /// after theme sync was turned off is dropped: this computer keeps its own.
    pub(super) fn colour_theme_read(&mut self, answer: Result<serde_json::Value, String>, cx: &mut Context<Self>) {
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => {
                log::warn!("colour theme: the read failed, keeping the current colours: {error}");
                return;
            }
        };
        if !crate::paths::colour_theme_sync() {
            log::debug!("colour theme: the account's answer is not worn, theme sync is off on this computer");
            return;
        }
        let selected = answer.get("selected").and_then(serde_json::Value::as_str).unwrap_or("");
        let account = Account::read(&answer);
        let theme = account.as_ref().and_then(Account::worn);
        log::info!(
            "colour theme: account selects {selected:?}, wearable: {}",
            theme.is_some()
        );
        colour_theme_account::remember(account);
        if colour_theme::enabled() && colour_theme::set_active(theme) {
            cx.refresh_windows();
        } else {
            cx.notify();
        }
    }

    /// Wear the colour theme `id` at once, then keep it on the account (`PUT /v1/theme`), or on this computer only when
    /// theme sync is off. A save that fails leaves it worn until Nexus quits, and the row says so.
    pub(super) fn set_colour_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(mut account) = colour_theme_account::known() else {
            return;
        };
        let Some(theme) = account.theme_of(id) else {
            return;
        };
        account.selected = id.to_string();
        let choice = account.body();
        colour_theme_account::remember(Some(account));
        if colour_theme::set_active(theme) {
            cx.refresh_windows();
        }
        if !crate::paths::colour_theme_sync() {
            let status = match crate::paths::save_local_colour_theme(&choice) {
                Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                Err(error) => RowStatus::Failed(format!("Applied until Nexus quits, but not kept. {error}").into()),
            };
            self.set_row_status("colour-theme", status, cx);
            return;
        }
        let Some(account_gateway) = self.account_gateway() else {
            let why = tr("Applied until Nexus quits, but not kept: sign in to keep it.");
            self.set_row_status("colour-theme", RowStatus::Failed(why), cx);
            return;
        };
        account_gateway.set_colour_theme(choice);
        self.set_row_status("colour-theme", RowStatus::Saving, cx);
    }

    /// How the save went. A theme changed on another device since: the account's copy is being read, and wins.
    pub(super) fn colour_theme_saved(&mut self, saved: nexus_desktop_gateway::ThemeSaved, cx: &mut Context<Self>) {
        use nexus_desktop_gateway::ThemeSaved;
        let status = match saved {
            ThemeSaved::Saved(record) => {
                if let Some(account) = Account::read(&record) {
                    colour_theme_account::remember(Some(account));
                }
                RowStatus::Saved(std::time::Instant::now())
            }
            ThemeSaved::Stale => RowStatus::Failed(tr(
                "Changed on another device. Nexus now shows the theme your account has.",
            )),
            ThemeSaved::Failed(error) => {
                RowStatus::Failed(format!("Applied until Nexus quits, but not kept. {error}").into())
            }
        };
        self.set_row_status("colour-theme", status, cx);
    }

    /// Turn theme sync on or off on this computer. Off keeps the theme worn now as this computer's own. On reads the
    /// account again, and the account's theme wins over this computer's, as web does; this one is not sent.
    pub(super) fn set_colour_theme_sync(&mut self, on: bool, cx: &mut Context<Self>) {
        let kept = if on {
            crate::paths::save_colour_theme_sync(true)
        } else {
            let record = colour_theme_account::known().unwrap_or_else(Account::nexus).body();
            crate::paths::save_local_colour_theme(&record).and_then(|()| crate::paths::save_colour_theme_sync(false))
        };
        let status = match kept {
            Ok(()) => RowStatus::Saved(std::time::Instant::now()),
            Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
        };
        self.set_row_status("colour-theme-sync", status, cx);
        if on {
            self.load_colour_theme();
        }
        cx.notify();
    }

    /// Pick a Transparency preset (`transparency_tune::set_frost`).
    pub(super) fn set_transparency(&mut self, level: crate::frost::Transparency, cx: &mut Context<Self>) {
        self.set_frost(level.frost(), cx);
    }

    pub(super) fn channels_loaded(&mut self, channels: Result<Vec<ChannelSetting>, String>, cx: &mut Context<Self>) {
        if matches!(self.settings.shell.status.get("channels"), Some(RowStatus::Saving)) {
            let status = match &channels {
                Ok(_) => RowStatus::Saved(std::time::Instant::now()),
                Err(error) => RowStatus::Failed(format!("Not saved: {error}").into()),
            };
            self.set_row_status("channels", status, cx);
        }
        self.settings.notifications.finish(channels);
    }

    /// Read the channels, and the monthly usage report's switch with them.
    pub(super) fn refresh_channels(&mut self, cx: &mut Context<Self>) {
        if let Some(account) = self.account_gateway()
            && self.settings.notifications.begin_read()
        {
            account.load_notification_settings();
            if !self.settings.month_report.pending() {
                account.load_month_report();
            }
            cx.notify();
        }
    }

    /// A change's answer. The switch already shows the change; a refusal puts it back and says why.
    pub(super) fn month_report_saved(&mut self, report: Result<MonthReport, String>, cx: &mut Context<Self>) {
        let status = match self.settings.month_report.finish(report) {
            None => RowStatus::Saved(std::time::Instant::now()),
            Some(error) => RowStatus::Failed(format!("Not saved: {error}").into()),
        };
        self.set_row_status("month-report", status, cx);
    }

    fn toggle_month_report(&mut self, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let Some(on) = self.settings.month_report.begin_change() else {
            return;
        };
        account_gateway.set_month_report(on);
        self.set_row_status("month-report", RowStatus::Saving, cx);
    }

    pub(super) fn tokens_loaded(&mut self, tokens: Result<Vec<ApiToken>, String>) {
        self.settings.confirm_revoke = None;
        match tokens {
            Ok(tokens) => self.settings.tokens = Some(Ok(tokens)),
            Err(error) if matches!(self.settings.tokens, Some(Ok(_))) => {
                self.settings.token_note = Some(error.into());
            }
            Err(error) => self.settings.tokens = Some(Err(error.into())),
        }
    }

    pub(super) fn token_created(
        &mut self,
        made: Result<NewToken, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.creating = false;
        match made {
            Ok(made) => {
                // A one-time secret belongs only on the API keys section, including a late response.
                self.settings.new_token = matches!(self.view, View::Settings(SettingsSection::ApiKeys)).then_some(made);
                self.settings.token_note = None;
                self.settings.copied = None;
                self.settings
                    .token_label
                    .update(cx, |state, cx| state.set_value("", window, cx));
            }
            Err(error) => self.settings.token_note = Some(format!("The key was not made: {error}").into()),
        }
    }

    pub(super) fn create_token(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        if self.settings.creating {
            return;
        }
        let label = self.settings.token_label.read(cx).value().trim().to_string();
        // Gateway refuses a key with no name (`label is required`): Enter on an empty field does nothing.
        if label.is_empty() {
            return;
        }
        self.settings.creating = true;
        self.settings.token_note = None;
        self.settings.new_token = None;
        account_gateway.create_token(label);
        cx.notify();
    }

    fn toggle_channel(&mut self, group: &str, channel: &str, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let Some(on) = self.settings.notifications.begin_change(group, channel) else {
            return;
        };
        account_gateway.set_notification_setting(group.to_string(), channel.to_string(), on);
        self.set_row_status("channels", RowStatus::Saving, cx);
    }

    /// The account's colour themes, under System, Light and Dark: they follow the person to web and other devices,
    /// unless this computer keeps its own (theme sync off).
    fn render_colour_themes(&self, account: &Account, palette: Palette, cx: &mut Context<Self>) -> Div {
        let synced = crate::paths::colour_theme_sync();
        v_flex()
            .mt(px(16.))
            .child(note(
                if synced {
                    tr("Colour themes are kept on your account, so web and your other devices wear the same one.")
                } else {
                    tr("This computer keeps its own colour theme. Web and your other devices keep theirs.")
                },
                palette,
            ))
            .child(self.render_colour_theme_sync(synced, palette, cx))
            .child(self.settings.shell.fields.field(
                "colour-theme",
                theme_cards::render_colour(account, palette, &self.settings.shell.fields, cx),
                None,
                cx,
            ))
            .children(self.row_status_tag("colour-theme", palette).map(|tag| tag.mt(px(8.))))
            .children(
                self.row_failure("colour-theme")
                    .map(|why| error_line(why, palette).mt(px(8.))),
            )
    }

    pub(super) fn render_appearance(
        &self,
        account: Option<&crate::pages::Ctx>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // A personal account has no team, so it has no Team section to show.
        let personal = self.org_scope.account(cx).is_some_and(|account| account.personal);
        v_flex()
            .child(ui::lead(tr("How Nexus looks, and what it sends when something breaks."), palette).mb(px(0.)))
            .child(ui::section_head(tr("Theme"), palette))
            .child(note(
                tr("The theme, text size and motion are kept on this computer."),
                palette,
            ))
            .child(self.settings.shell.fields.field(
                "theme",
                theme_cards::render(self.theme, palette, &self.settings.shell.fields, cx),
                None,
                cx,
            ))
            .children(self.row_status_tag("theme", palette).map(|tag| tag.mt(px(8.))))
            .children(self.row_failure("theme").map(|why| error_line(why, palette).mt(px(8.))))
            .children(
                colour_theme::enabled()
                    .then(colour_theme_account::known)
                    .flatten()
                    .map(|account| self.render_colour_themes(&account, palette, cx)),
            )
            .child(
                self.settings
                    .shell
                    .fields
                    .field("language", self.render_language(palette, cx), None, cx),
            )
            .child(
                self.settings
                    .shell
                    .fields
                    .field("transparency", self.render_transparency(palette, cx), None, cx),
            )
            .child(
                self.settings
                    .shell
                    .fields
                    .field("text-size", self.render_text_size(palette, cx), None, cx),
            )
            .child(
                self.settings
                    .shell
                    .fields
                    .field("reduce-motion", self.render_reduce_motion(palette, cx), None, cx),
            )
            .child({
                let row = super::found_mark_setting::FoundTune::render(self, palette, cx);
                self.settings
                    .shell
                    .fields
                    .field(super::found_mark_setting::ANCHOR, row, None, cx)
            })
            .child(self.settings.shell.fields.field(
                "assistant-sounds",
                self.render_assistant_sounds(palette, cx),
                None,
                cx,
            ))
            .child(
                self.settings
                    .shell
                    .fields
                    .field("agent-logos", self.render_agent_logos(palette, cx), None, cx),
            )
            .child(self.settings.shell.fields.field(
                "minimal-composer",
                self.render_minimal_composer(palette, cx),
                None,
                cx,
            ))
            .child(
                self.settings
                    .shell
                    .fields
                    .field("pin-prompt", self.render_pin_prompt(palette, cx), None, cx),
            )
            .child(
                self.settings
                    .shell
                    .fields
                    .field("new-design", self.render_new_design(palette, cx), None, cx),
            )
            .child(self.settings.shell.fields.field(
                "new-session-section",
                self.render_new_session_section(palette, cx),
                None,
                cx,
            ))
            .when(!personal, |page| {
                page.child(
                    self.settings
                        .shell
                        .fields
                        .field("show-team", self.render_show_team(palette, cx), None, cx),
                )
            })
            .child(
                self.settings
                    .shell
                    .fields
                    .field("show-replies", self.render_show_replies(palette, cx), None, cx),
            )
            .child(self.render_chat_width(palette, cx))
            .child(self.render_privacy(account, palette, cx))
    }

    /// "Show replies" (`show_replies.rs`): a pick is saved here and goes to the session core at once.
    fn render_show_replies(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        super::show_replies::render(
            self.row_status_tag(super::show_replies::ANCHOR, palette),
            self.row_failure(super::show_replies::ANCHOR),
            palette,
            move |mode, _, cx| {
                this.update(cx, |this, cx| {
                    let status = match super::show_replies::save(mode, cx) {
                        Ok(settings) => {
                            this.settings_saved(&settings);
                            crate::desktop_settings::Changed::publish(&settings, cx);
                            RowStatus::Saved(std::time::Instant::now())
                        }
                        Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                    };
                    this.set_row_status(super::show_replies::ANCHOR, status, cx);
                })
                .ok();
            },
            cx,
        )
    }

    /// Language (`ui/i18n.rs`): the interface's language, or the computer's. Kept on this computer, in `settings.json`.
    /// One picker for any number of languages (`language_picker.rs`).
    fn render_language(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        v_flex()
            .pt(px(14.))
            .gap(px(10.))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Language")))
                    .child(note(
                        tr("The language of menus, buttons and settings. Agents reply in the language you write in."),
                        palette,
                    )),
            )
            .child(self.render_language_picker(palette, cx))
            .children(self.row_status_tag("language", palette))
            .children(self.row_failure("language").map(|why| error_line(why, palette)))
    }

    /// Text size: the Nexus app's zoom, 50% to 200%, shown as the body text's size (`ui/zoom.rs`).
    /// Transparency (`frost.rs`): how much of the desktop shows through the window, under the theme.
    fn render_transparency(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let detail = if crate::frost::system_solid() {
            tr(
                "How much of your desktop shows through the window, blurred. Your system's reduce transparency setting \
                keeps the window solid.",
            )
        } else if crate::frost::can_blur() {
            tr("How much of your desktop shows through the window, blurred.")
        } else {
            tr(
                "How much of your desktop shows through the window, blurred. This desktop can't blur behind windows, \
                so Nexus stays opaque here.",
            )
        };
        v_flex()
            .pt(px(14.))
            .gap(px(10.))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Transparency")))
                    .child(note(detail, palette)),
            )
            .child(theme_cards::render_transparency(
                crate::frost::chosen().preset(),
                palette,
                &self.settings.shell.fields,
                cx,
            ))
            .child(self.render_tune("settings", palette, cx))
            .children(self.row_status_tag("transparency", palette))
            .children(self.row_failure("transparency").map(|why| error_line(why, palette)))
    }

    fn render_text_size(&self, palette: Palette, _cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let zoom = gpui::ui_zoom();
        let step = |id: &'static str, label: &'static str, active: bool, by: f32| {
            div()
                .id(id)
                .flex_none()
                .w(px(28.))
                .h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .bg(palette.hover)
                .text_size(px(15.))
                .when(active, |button| {
                    ui::focusable(button, palette)
                        .text_color(palette.strong)
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.selected))
                        .on_click(move |_, _, cx| crate::zoom::set(gpui::ui_zoom() + by, cx))
                })
                .when(!active, |button| button.text_color(palette.faint))
                .child(label)
        };
        h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Text size")))
                    .child(note(tr("Scales the app. Code and terminal follow it."), palette)),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .when(zoom != 1., |row| {
                        row.child(
                            ui::ghost_button("settings-text-reset", tr("Reset"), palette)
                                .on_click(|_, _, cx| crate::zoom::set(1., cx)),
                        )
                    })
                    .child(step("settings-text-smaller", "−", zoom > crate::zoom::MIN, -0.1))
                    .child(
                        div()
                            .w(px(48.))
                            .text_center()
                            .text_size(px(13.))
                            .text_color(palette.strong)
                            .child(crate::zoom::label(zoom)),
                    )
                    .child(step("settings-text-larger", "+", zoom < crate::zoom::MAX, 0.1)),
            )
    }

    /// Reduce motion: every animation shows its end, and a repeating one holds still (`ui/zoom.rs`). The switch is the
    /// app's own; the system's setting applies too, as the Nexus app says.
    fn render_reduce_motion(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = crate::paths::reduce_motion();
        let detail = if crate::zoom::system_reduces_motion() {
            tr("Shows things in place, with no slides or breathing dots. Your system asks for it too.")
        } else {
            tr("Shows things in place, with no slides or breathing dots. Off, your system's setting still applies.")
        };
        let row = h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Reduce motion")))
                    .child(note(detail, palette)),
            )
            .children(self.row_status_tag("reduce-motion", palette))
            .child(
                ui::switch("settings-reduce-motion", on, false, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let status = match crate::zoom::set_reduce_motion(!on, cx) {
                            Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                            Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                        };
                        this.set_row_status("reduce-motion", status, cx);
                    },
                )),
            );
        v_flex().child(row).children(
            self.row_failure("reduce-motion")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    /// Assistant sounds: the soft sounds when you send and when Nexus replies (`services/sounds.rs`). Kept on this computer.
    fn render_assistant_sounds(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = crate::paths::assistant_sounds();
        let row = h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Nexus sounds")))
                    .child(note(
                        tr(
                            "A soft sound when you send and when Nexus replies, while Nexus is in front. Quiet under \
                            Reduce motion.",
                        ),
                        palette,
                    )),
            )
            .children(self.row_status_tag("assistant-sounds", palette))
            .child(
                ui::switch("settings-assistant-sounds", on, false, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let status = match crate::paths::save_assistant_sounds(!on) {
                            Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                            Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                        };
                        this.set_row_status("assistant-sounds", status, cx);
                    },
                )),
            );
        v_flex().child(row).children(
            self.row_failure("assistant-sounds")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    /// Agent logos: each session row in the sidebar shows its agent's mark (`session_menu.rs`). Kept on this computer.
    /// "Sync theme across devices": on, the account's theme; off, this computer's own. Kept on this computer.
    fn render_colour_theme_sync(&self, on: bool, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let row = h_flex()
            .pt(px(10.))
            .pb(px(10.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Sync theme across devices")))
                    .child(note(
                        tr("Off: pick a theme for this computer only. On again: your account's theme comes back."),
                        palette,
                    )),
            )
            .children(self.row_status_tag("colour-theme-sync", palette))
            .child(
                ui::switch("settings-colour-theme-sync", on, false, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_colour_theme_sync(!on, cx))),
            );
        v_flex().child(row).children(
            self.row_failure("colour-theme-sync")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    fn render_agent_logos(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = crate::paths::agent_logos();
        let row = h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Agent logos")))
                    .child(note(
                        tr("Show which agent runs each session, as Claude's or Codex's mark."),
                        palette,
                    )),
            )
            .children(self.row_status_tag("agent-logos", palette))
            .child(
                ui::switch("settings-agent-logos", on, false, palette).on_click(cx.listener(move |this, _, _, cx| {
                    let status = match crate::paths::save_agent_logos(!on) {
                        Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                        Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                    };
                    this.set_row_status("agent-logos", status, cx);
                })),
            );
        v_flex().child(row).children(
            self.row_failure("agent-logos")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    /// Minimal composer: the composer keeps one line, with its chips in a strip under the box (`composer_strip.rs`).
    /// Off, the classic box: the text over a toolbar with the chips. Kept on this computer. The whole window draws
    /// again, so every composer changes at once.
    fn render_minimal_composer(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = crate::paths::minimal_composer();
        let row = h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Minimal composer")))
                    .child(note(
                        tr("One line to type in, with the project, model and usage under it. Off: the classic box with its toolbar."),
                        palette,
                    )),
            )
            .children(self.row_status_tag("minimal-composer", palette))
            .child(
                ui::switch("settings-minimal-composer", on, false, palette).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let status = match crate::paths::save_minimal_composer(!on) {
                            Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                            Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                        };
                        this.set_row_status("minimal-composer", status, cx);
                        // The composer draws in a view of its own: it draws again for the new style.
                        this.composer.edit(cx, |_, cx| cx.notify());
                        window.refresh();
                    },
                )),
            );
        v_flex().child(row).children(
            self.row_failure("minimal-composer")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    /// Pin the prompt while scrolling: scrolled up in a session, the prompt the visible part answers stays at the top
    /// (`code_scrollback.rs`). Off until turned on. Kept on this computer.
    fn render_pin_prompt(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = crate::paths::pin_prompt();
        let row = h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Pin the prompt while scrolling")))
                    .child(note(
                        tr("Scrolled up in a session, the message being answered stays at the top. Click it to go back to it."),
                        palette,
                    )),
            )
            .children(self.row_status_tag("pin-prompt", palette))
            .child(
                ui::switch("settings-pin-prompt", on, false, palette).on_click(cx.listener(move |this, _, _, cx| {
                    let status = match crate::paths::save_pin_prompt(!on) {
                        Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                        Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                    };
                    this.set_row_status("pin-prompt", status, cx);
                    // The transcript draws in a view of its own, in every window.
                    cx.refresh_windows();
                })),
            );
        v_flex().child(row).children(
            self.row_failure("pin-prompt")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    /// Show team in sidebar: the Team section above the person row (`team_presence.rs`). Off until turned on. Kept on
    /// this computer.
    fn render_show_team(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = crate::paths::sidebar_team();
        let row = h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Show team in sidebar")))
                    .child(note(
                        tr("Show who on your team is online above your name in the sidebar."),
                        palette,
                    )),
            )
            .children(self.row_status_tag("show-team", palette))
            .child(
                ui::switch("settings-show-team", on, false, palette).on_click(cx.listener(move |this, _, _, cx| {
                    let status = match crate::paths::save_sidebar_team(!on) {
                        Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                        Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                    };
                    this.set_row_status("show-team", status, cx);
                    // The sidebar draws in a view of its own, in every window.
                    cx.refresh_windows();
                })),
            );
        v_flex().child(row).children(
            self.row_failure("show-team")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    /// New design: the sidebar as a rail of tabs beside the picked tab's list (`sidebar_rail.rs`). Off until turned on.
    /// Kept on this computer. The sidebar draws again in every window, so the switch applies at once.
    fn render_new_design(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = crate::paths::new_design();
        let row = h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("New design")))
                    .child(note(
                        tr("Split the sidebar into a rail of tabs and the picked tab's list: Work, Chat, Inbox, Board and Artifacts."),
                        palette,
                    )),
            )
            .children(self.row_status_tag("new-design", palette))
            .child(
                ui::switch("settings-new-design", on, false, palette).on_click(cx.listener(move |this, _, _, cx| {
                    let status = match crate::paths::save_new_design(!on) {
                        Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                        Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                    };
                    this.set_row_status("new-design", status, cx);
                    // The sidebar draws in a view of its own, in every window.
                    cx.refresh_windows();
                })),
            );
        v_flex().child(row).children(
            self.row_failure("new-design")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    /// Section in New session: New session's where line shows a section chip after the project's
    /// (`section_chip.rs`). Off until turned on; a section's "+" files the session in it either way. Kept on this
    /// computer. Every window draws again, so an open New session shows or drops the chip at once.
    fn render_new_session_section(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = crate::paths::new_session_section();
        let row = h_flex()
            .pt(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(tr("Section in New session")))
                    .child(note(
                        tr("Pick the section a new session goes in, beside its project."),
                        palette,
                    )),
            )
            .children(self.row_status_tag("new-session-section", palette))
            .child(
                ui::switch("settings-new-session-section", on, false, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let status = match crate::paths::save_new_session_section(!on) {
                            Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                            Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                        };
                        this.set_row_status("new-session-section", status, cx);
                        cx.refresh_windows();
                    },
                )),
            );
        v_flex().child(row).children(
            self.row_failure("new-session-section")
                .map(|why| error_line(why, palette).mt(px(6.))),
        )
    }

    /// Privacy: "Send usage data" (off until chosen, PRIVACY.md) and "Send crash and error reports", as
    /// Nexus UI's Appearance page has it. Both kept on this computer.
    fn render_privacy(
        &self,
        account: Option<&crate::pages::Ctx>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let crash_lock = crate::setup::setting_locks::lock(LockedSetting::CrashReports, cx);
        let on = crate::setup::setting_locks::error_reports(cx);
        let usage = crate::paths::usage_data() == Some(true);
        v_flex()
            .child(ui::section_head("Privacy", palette))
            .child(
                setting_row(
                    "Send usage data",
                    "How often Nexus is used, its version and errors by name, never your chats, code, files or keys. \
                     PRIVACY.md lists every field.",
                    palette,
                )
                .children(self.row_status_tag("usage-data", palette))
                .child(
                    ui::switch("settings-usage-data", usage, false, palette).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let status = match crate::paths::save_usage_data(!usage) {
                                Ok(forgotten) => {
                                    this.settings.last_install_id = forgotten;
                                    RowStatus::Saved(std::time::Instant::now())
                                }
                                Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                            };
                            this.set_row_status("usage-data", status, cx);
                        },
                    )),
                ),
            )
            .children(self.row_failure("usage-data").map(|why| error_line(why, palette)))
            .children(crate::paths::install_id().map(|id| {
                install_id_line(
                    format!("{} {id}", tr("Install ID:")),
                    id,
                    "settings-copy-install-id",
                    palette,
                    cx,
                )
            }))
            .children(self.settings.last_install_id.clone().map(|id| {
                install_id_line(
                    format!(
                        "{} {id}",
                        tr("Install ID, now deleted. Copy it to ask privacy@nexus.inc to delete its data:")
                    ),
                    id,
                    "settings-copy-last-install-id",
                    palette,
                    cx,
                )
            }))
            .child(
                setting_row(
                    "Send crash and error reports",
                    "When Nexus crashes, it sends what failed and where in its code, never your chats, code or keys, \
                     with your name and email. Off, it asks after each crash.",
                    palette,
                )
                .children(self.row_status_tag("error-reports", palette))
                .children(
                    crash_lock
                        .as_ref()
                        .map(|lock| crate::setup::setting_locks::reason(lock, palette)),
                )
                .child(
                    ui::switch("settings-error-reports", on, crash_lock.is_some(), palette).on_click(cx.listener(
                        move |this, _, _, cx| {
                            // The organization locked it: the person cannot change it.
                            if crate::setup::setting_locks::lock(LockedSetting::CrashReports, cx).is_some() {
                                return;
                            }
                            let status = match crate::setup::setting_locks::save_error_reports(!on, cx) {
                                Ok(()) => RowStatus::Saved(std::time::Instant::now()),
                                Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
                            };
                            this.set_row_status("error-reports", status, cx);
                        },
                    )),
                ),
            )
            .children(self.row_failure("error-reports").map(|why| error_line(why, palette)))
            .children(self.render_presence_preference(account, palette, cx).map(|body| {
                self.settings
                    .shell
                    .fields
                    .field(super::team_presence::SHOW_ONLINE.0, body, None, cx)
            }))
    }

    /// "Your organization": each group's Email and Push, as Gateway keeps them for the account, and "This computer",
    /// which `settings.json` keeps (`notifications_view.rs`). The Inbox always gets every group, so it has no column;
    /// a group no channel carries (the person's own sessions) has no row.
    fn render_channels(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let head = h_flex().gap(px(8.)).child(div().flex_1().child(card_head(
            "Your organization",
            Lucide::Cloud,
            "Email and push saved to your account",
            palette,
        )));
        if self.is_local() {
            let heads: Vec<(&'static str, Lucide)> = CHANNELS
                .map(|(_, label, icon)| (label, icon))
                .into_iter()
                .chain([COMPUTER])
                .collect();
            let mut card = ui::card_frame(palette).child(channel_table::head(
                Some(ui::requires_sign_in(palette).into_any_element()),
                &heads,
                palette,
            ));
            let groups = GROUPS.into_iter().filter(|(group, _)| *group != "my_sessions");
            for (ix, (group, label)) in groups.enumerate() {
                let cells = CHANNELS
                    .map(|(channel, _, _)| channel)
                    .into_iter()
                    .chain(["computer"])
                    .map(|channel| {
                        channel_table::column(ui::switch(
                            SharedString::from(format!("notify-{group}-{channel}")),
                            false,
                            true,
                            palette,
                        ))
                    });
                if ix > 0 {
                    card = card.child(ui::card_rule(palette));
                }
                card = card.child(channel_table::row(
                    ui::setting_lines(label, group_detail(group), palette)
                        .flex_1()
                        .opacity(0.7),
                    cells,
                    false,
                ));
            }
            return v_flex().child(head).child(card);
        }
        let column = v_flex()
            .child(head)
            .when_some(self.settings.notifications.note.clone(), |column, error| {
                column.child(error_line(error.into(), palette).mb(px(8.)))
            })
            .children(
                self.row_failure("month-report")
                    .map(|why| error_line(why, palette).mb(px(8.))),
            );
        let channels = match &self.settings.notifications.channels {
            // Read when the page opens: rows of grey bars hold the card's shape until Gateway answers.
            None => {
                return column.child(
                    ui::card_frame(palette)
                        .px(px(16.))
                        .py(px(4.))
                        .id("settings-email-phone-loading")
                        .debug_selector(|| "settings-email-phone-loading".into())
                        .child(ui::skeleton(4, palette)),
                );
            }
            Some(Err(error)) => {
                let retry = if self.settings.notifications.pending {
                    ui::disabled_button("settings-retry-channels", "Trying…", palette)
                } else {
                    ui::button("settings-retry-channels", "Try again", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_channels(cx)))
                };
                return column.child(
                    ui::card_row()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(palette.border)
                        .child(error_line(format!("Couldn't read your settings: {error}").into(), palette).flex_1())
                        .child(retry),
                );
            }
            Some(Ok(channels)) => channels,
        };
        let available = |group: &str, channel: &str| {
            channels
                .iter()
                .find(|setting| setting.group == group && setting.channel == channel)
                .filter(|setting| setting.available)
        };
        // A channel no group reaches yet (push, before a phone is set up) gets no column, rather than a column of
        // dashes.
        let shown: Vec<(&'static str, &'static str, Lucide)> = CHANNELS
            .into_iter()
            .filter(|(channel, ..)| GROUPS.iter().any(|(group, _)| available(group, channel).is_some()))
            .collect();
        let groups: Vec<(&'static str, &'static str)> = GROUPS
            .into_iter()
            .filter(|(group, _)| shown.iter().any(|(channel, ..)| available(group, channel).is_some()))
            .collect();
        let pending = self.settings.notifications.pending;
        let heads: Vec<(&'static str, Lucide)> = shown
            .iter()
            .map(|(_, label, icon)| (*label, *icon))
            .chain([COMPUTER])
            .collect();
        let shown_ids: Vec<&'static str> = shown.iter().map(|(channel, ..)| *channel).collect();
        let mut card = ui::card_frame(palette).child(channel_table::head(
            self.row_status_tag("channels", palette)
                .map(IntoElement::into_any_element),
            &heads,
            palette,
        ));
        for (ix, (group, label)) in groups.iter().enumerate() {
            let group: &'static str = group;
            let mut cells: Vec<Div> = shown_ids
                .iter()
                .map(|channel| {
                    let channel: &'static str = channel;
                    match available(group, channel) {
                        // A required notice's channel: its state and a lock, not a greyed switch that reads as off.
                        Some(setting) if setting.locked => channel_table::column(locked_state(
                            format!("locked-{group}-{channel}"),
                            setting.on,
                            palette,
                        )),
                        Some(setting) => channel_table::column(
                            ui::switch(
                                SharedString::from(format!("notify-{group}-{channel}")),
                                setting.on,
                                pending,
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_channel(group, channel, cx))),
                        ),
                        None => channel_table::column(div().text_color(palette.faint).child("–")),
                    }
                })
                .collect();
            // Gateway sends this computer a group's notices only while its Push is on.
            let push_off = available(group, "push").is_some_and(|setting| !setting.on);
            cells.push(channel_table::column(
                self.settings.this_computer.cell(group, push_off, palette, cx),
            ));
            if ix > 0 {
                card = card.child(ui::card_rule(palette));
            }
            card = card.child(channel_table::row(
                ui::setting_lines(*label, group_detail(group), palette).flex_1(),
                cells,
                false,
            ));
            if group == "usage_and_billing"
                && let Some(report) = self.settings.month_report.visible()
            {
                card = card
                    .child(channel_table::nested_rule(palette))
                    .child(self.month_report_row(report, &shown_ids, palette, cx));
            }
        }
        let push_shown = shown_ids.contains(&"push");
        let card = card.child(channel_table::footnote(
            channel_table::footnote_text(push_shown),
            palette,
        ));
        column.when(!groups.is_empty(), |column| column.child(card))
    }

    /// "Monthly usage report", nested under Usage and billing. Its one switch sets the report's email and push; it
    /// sits in the Email column, the channel its text names (`channel_table::report_column`). Shown only to the people
    /// the report reaches (`MonthReport::applies`).
    fn month_report_row(&self, report: MonthReport, shown: &[&str], palette: Palette, cx: &mut Context<Self>) -> Div {
        let text = h_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(8.))
            .child(
                ui::setting_lines(
                    "Monthly usage report",
                    "An email after each month closes, with that month's spend in this organization. Your inbox keeps it \
                     either way.",
                    palette,
                )
                .flex_1(),
            )
            .children(self.row_status_tag("month-report", palette));
        let switch = ui::switch(
            "notify-month-report",
            report.on,
            self.settings.month_report.pending(),
            palette,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_month_report(cx)));
        // One cell per channel column and one for "This computer", which has nothing to say about an email.
        let mut cells: Vec<Div> = (0..=shown.len()).map(|_| channel_table::empty_column()).collect();
        cells[channel_table::report_column(shown)] = channel_table::column(switch);
        channel_table::row(text, cells, true)
    }

    pub(super) fn render_notifications(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let this_computer = &self.settings.this_computer;
        let tag = |anchor: &'static str| self.row_status_tag(anchor, palette);
        v_flex()
            .w_full()
            .min_w(px(0.))
            .child(ui::lead("Choose what reaches you, and where.", palette).mb(px(0.)))
            .child(this_computer.render(&tag, palette, cx))
            .child(self.render_channels(palette, cx))
            .children(this_computer.render_muted(!crate::desktop_settings::writable(), palette, cx))
    }

    pub(super) fn render_account(
        &self,
        ctx: Option<&crate::pages::Ctx>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let account = self.org_scope.account(cx).filter(|_| ctx.is_some());
        let or_dash = |value: Option<&String>| value.filter(|value| !value.is_empty()).cloned().unwrap_or("–".into());
        let name = or_dash(account.map(|account| &account.name));
        let email = or_dash(account.map(|account| &account.email));
        // The sidebar's initials, so the avatar here matches the one in the nav.
        let initials = account.map_or_else(|| "?".into(), |account| super::initials(&account.name));
        let avatar = div()
            .flex()
            .flex_none()
            .size(px(44.))
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(ui::thumb(palette))
            .text_size(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.strong)
            .child(initials);
        let who = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .child(name),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(palette.muted)
                    .child(email),
            );
        let sign_out = if ctx.is_none() {
            ui::disabled_button("settings-sign-out", "Sign out", palette)
        } else {
            ui::danger_button("settings-sign-out", "Sign out", palette).on_click(cx.listener(|this, _, _, cx| {
                this.request_sign_out();
                cx.notify();
            }))
        };
        // The organization and the role are the sidebar's group head, so the card names only the Gateway.
        let gateway = h_flex()
            .min_h(px(40.))
            .px(px(16.))
            .gap(px(16.))
            .border_t_1()
            .border_color(palette.border)
            .text_size(px(13.))
            .child(div().flex_none().text_color(palette.muted).child("Gateway"))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_right()
                    .font_family(ui::MONO)
                    .text_size(px(12.))
                    .text_color(palette.strong)
                    .child(ctx.map_or_else(|| "–".into(), |ctx| gateway_label(ctx.gateway.url()))),
            );
        // Google, Apple and the email code connect on the web's account page: this app signs in through the web.
        let manage = if ctx.is_none() {
            ui::disabled_button("settings-sign-in-methods", "Manage sign-in methods", palette)
        } else {
            ui::button("settings-sign-in-methods", "Manage sign-in methods", palette)
                .on_click(cx.listener(|this, _, _, cx| this.open_sign_in_methods(cx)))
        };
        let methods = h_flex()
            .min_h(px(48.))
            .px(px(16.))
            .gap(px(16.))
            .border_t_1()
            .border_color(palette.border)
            .child(
                ui::setting_lines(
                    "Sign-in methods",
                    "Google, Apple and email code. Opens in your browser.",
                    palette,
                )
                .flex_1(),
            )
            .child(manage);
        v_flex()
            .child(
                v_flex()
                    .rounded(px(12.))
                    .bg(palette.raised)
                    .shadow(ui::lift(palette))
                    .child(
                        h_flex()
                            .gap(px(14.))
                            .p(px(16.))
                            .child(avatar)
                            .child(who)
                            .child(sign_out),
                    )
                    .child(gateway)
                    .child(methods),
            )
            .child(
                ui::setting_detail("Signing out also signs out the Nexus app on this computer.", palette)
                    .mt(px(8.))
                    .px(px(16.)),
            )
    }
}

/// The Gateway's address as the Account card shows it: no `https://` and no trailing slash. Any other scheme stays,
/// so a plain `http://` Gateway still reads as one.
fn gateway_label(url: &str) -> String {
    let url = url.trim_end_matches('/');
    url.strip_prefix("https://").unwrap_or(url).to_string()
}

/// A setting's row: its name and what it does, wrapping in the column; the caller adds the control on the right.
pub(super) fn setting_row(title: &'static str, detail: &'static str, palette: Palette) -> Div {
    h_flex()
        .gap(px(24.))
        .py(px(8.))
        .child(ui::setting_lines(title, detail, palette).flex_1())
}

/// What a notification group carries, under its name (`nexus-base`'s `notify.rs` catalogue, by group).
fn group_detail(group: &str) -> &'static str {
    match group {
        "usage_and_billing" => "Spending limits, payments, plan changes, the month's report",
        "requests_and_approvals" => "Access requests, new members, skill promotions",
        "automations_and_integrations" => "A provider key is rejected, or a connector disconnects",
        "account_and_security" => "New keys, members and sign-ins",
        _ => "",
    }
}

/// A card's heading, with where its settings are kept on the right.
fn card_head(title: &'static str, icon: Lucide, place: &'static str, palette: Palette) -> Div {
    h_flex()
        .mt(px(24.))
        .mb(px(8.))
        .gap(px(12.))
        .child(
            div()
                .flex_1()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.muted)
                .child(title),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(palette.faint)
                .child(glyph(icon, palette.faint))
                .child(place),
        )
}

/// A channel nobody can change here: its state beside a lock, and why on hover. Plain text, not a chip, so it does
/// not read as a button.
fn locked_state(id: String, on: bool, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(SharedString::from(id))
        .gap(px(4.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(glyph(Lucide::Lock, palette.faint).size(px(12.)))
        .child(if on { "On" } else { "Off" })
        .tip_disabled("Nexus always sends this group's required notices, such as a security change")
}

/// The install ID under "Send usage data", with Copy: a person quotes it to have their data deleted (PRIVACY.md, "Your
/// choices").
fn install_id_line(
    text: String,
    id: String,
    button: &'static str,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Div {
    h_flex()
        .gap(px(12.))
        .pb(px(8.))
        .child(note(text, palette).flex_1())
        .child(
            ui::button(button, "Copy", palette).on_click(cx.listener(move |_, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
            })),
        )
}

/// A setting's explanation. Takes a translated text (`i18n::tr`) as well as a literal.
pub(super) fn note(text: impl Into<SharedString>, palette: Palette) -> Div {
    let text: SharedString = text.into();
    div()
        .w_full()
        .min_w(px(0.))
        .whitespace_normal()
        .text_size(px(13.))
        .text_color(palette.faint)
        .child(text)
}

pub(super) fn error_line(text: SharedString, palette: Palette) -> Div {
    div().text_size(px(13.)).text_color(palette.destructive).child(text)
}

#[cfg(test)]
mod tests {
    use super::gateway_label;

    #[test]
    fn the_gateway_label_drops_only_https() {
        assert_eq!(gateway_label("https://api.nexus.inc/"), "api.nexus.inc");
        assert_eq!(gateway_label("http://localhost:8080"), "http://localhost:8080");
    }
}
