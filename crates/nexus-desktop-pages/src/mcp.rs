//! Settings shows each MCP server's configuration without starting it.
//! Invalid names and plugin origins mark inactive servers. Other rows show Off, Needs a value, or Ready.
//! The page receives the names of saved credentials and never displays their values.
//!
//! Two settings cards: Included with Nexus (the built-in server and the way to Connectors), then the person's servers,
//! where Edit opens the editor in the row's place and Remove sits in the editor's footer.
//!
//! Add, Edit, Remove and the switch save the list as the Nexus app does (`wb_mcp_servers_set`), while this build owns
//! the store: `nexus-desktop-mcp`'s `mcp::check` first, then the keychain entry with `mcp::merge` (an empty value
//! keeps the saved one under the same name), then `settings.json`. A change reaches a session the next time its agent starts.
//!
//! Under the list, while this build owns the store: Outside access, as the Nexus app has it on this page
//! (`outside_access.rs`).

use std::collections::BTreeSet;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::settings::Settings;
use nexus_workbench::mcp_servers::CustomName;

use super::desktop_app::{off_thread, read_only_note};
use super::{DeviceCtx, Load, palette, ui};
use crate::palette::Palette;
use nexus_desktop_services::mcp::{McpServer, SettingsEligibility, VAULT_ACCOUNT, Values, settings_eligibility};

/// Whether the settings nav opens this page here (true) or in the browser.
pub const NATIVE: bool = true;

/// The built-in server shown in Settings.
const BUILTIN: &str = "nexus";

pub fn build(ctx: DeviceCtx, _window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let view = cx.new(|cx| {
        let mut page = McpPage {
            ctx,
            servers: Load::Loading,
            editor: None,
            confirm_remove: None,
            saving: false,
            error: None,
            outside_problem: None,
        };
        page.load(cx);
        page
    });
    Some(view.into())
}

/// What a row says (`mcpStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    InvalidName,
    PluginOrigin,
    Off,
    NeedsValue,
    Configured,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::InvalidName | Status::PluginOrigin => "Inactive",
            Status::Off => "Off",
            Status::NeedsValue => "Needs a value",
            Status::Configured => "Ready",
        }
    }

    /// Its dot, as Outside access colours its own: mint when ready, amber for a value to add (a step to take, not an
    /// error), grey when off.
    fn color(self, palette: Palette) -> Hsla {
        match self {
            Status::Off => palette.icon,
            Status::InvalidName | Status::PluginOrigin | Status::NeedsValue => palette.waiting(),
            Status::Configured => Palette::success(),
        }
    }
}

/// A server and the names of its secrets that have a value saved.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    server: McpServer,
    saved: BTreeSet<String>,
}

impl Row {
    fn status(&self) -> Status {
        match settings_eligibility(&self.server) {
            SettingsEligibility::PluginOrigin => Status::PluginOrigin,
            SettingsEligibility::InvalidName => Status::InvalidName,
            SettingsEligibility::Off => Status::Off,
            SettingsEligibility::Active if self.missing().is_empty() => Status::Configured,
            SettingsEligibility::Active => Status::NeedsValue,
        }
    }

    fn missing(&self) -> Vec<&str> {
        self.server
            .secrets
            .iter()
            .filter(|secret| !self.saved.contains(*secret))
            .map(String::as_str)
            .collect()
    }

    /// The URL, or the command with its arguments.
    fn line(&self) -> String {
        match &self.server.url {
            Some(url) => url.clone(),
            None => std::iter::once(self.server.command.clone().unwrap_or_default())
                .chain(self.server.args.iter().cloned())
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

fn valid_settings_identity(server: &McpServer) -> bool {
    matches!(
        settings_eligibility(server),
        SettingsEligibility::Active | SettingsEligibility::Off
    )
}

/// The editor can show saved fields for disabled servers without enabling them for sessions.
fn shows_saved_fields(server: &McpServer) -> bool {
    !server.secrets.is_empty() && valid_settings_identity(server)
}

fn saved_names(values: &Values, server: &McpServer) -> BTreeSet<String> {
    if !shows_saved_fields(server) {
        return BTreeSet::new();
    }
    let Some(saved) = values.get(&server.name) else {
        return BTreeSet::new();
    };
    server
        .secrets
        .iter()
        .filter(|name| saved.get(*name).is_some_and(|value| !value.is_empty()))
        .cloned()
        .collect()
}

fn settings_rows(settings: Settings, vault: &nexus_desktop_core::secrets::Vault) -> Vec<Row> {
    let values = if settings.mcp_servers.iter().any(shows_saved_fields) {
        nexus_desktop_mcp::mcp::values(vault)
    } else {
        Values::new()
    };
    rows(settings.mcp_servers, &values)
}

fn rows(servers: Vec<McpServer>, values: &Values) -> Vec<Row> {
    servers
        .into_iter()
        .map(|server| Row {
            saved: saved_names(values, &server),
            server,
        })
        .collect()
}

/// The editor's fields, as text (`Draft` in `mcp-settings.tsx`).
#[derive(Debug, Clone, Default, PartialEq)]
struct Draft {
    remote: bool,
    name: String,
    command: String,
    /// One argument per line.
    args: String,
    url: String,
    /// Each variable's (or header's) name, and a value typed now; empty keeps the saved one under the same name.
    secrets: Vec<(String, String)>,
}

impl Draft {
    fn of(server: &McpServer) -> Draft {
        Draft {
            remote: server.url.is_some(),
            name: server.name.clone(),
            command: server.command.clone().unwrap_or_default(),
            args: server.args.join("\n"),
            url: server.url.clone().unwrap_or_default(),
            secrets: server
                .secrets
                .iter()
                .map(|name| (name.clone(), String::new()))
                .collect(),
        }
    }

    /// The server as it is saved (`serverOf`).
    fn server(&self, enabled: bool) -> McpServer {
        let secrets = self
            .secrets
            .iter()
            .map(|(name, _)| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect();
        let name = self.name.trim().to_string();
        if self.remote {
            McpServer {
                name,
                enabled,
                command: None,
                args: Vec::new(),
                url: Some(self.url.trim().to_string()),
                secrets,
                tool_timeout_sec: None,
                plugin: None,
            }
        } else {
            McpServer {
                name,
                enabled,
                command: Some(self.command.trim().to_string()),
                args: self
                    .args
                    .lines()
                    .map(str::trim)
                    .filter(|arg| !arg.is_empty())
                    .map(String::from)
                    .collect(),
                url: None,
                secrets,
                tool_timeout_sec: None,
                plugin: None,
            }
        }
    }

    /// The values typed now, by this server's name.
    fn values(&self) -> Values {
        let typed: std::collections::BTreeMap<String, String> = self
            .secrets
            .iter()
            .filter(|(name, value)| !name.trim().is_empty() && !value.is_empty())
            .map(|(name, value)| (name.trim().to_string(), value.clone()))
            .collect();
        if typed.is_empty() {
            Values::new()
        } else {
            Values::from([(self.name.trim().to_string(), typed)])
        }
    }
}

/// The list with `server` put at `index`, or added at the end.
fn with_server(servers: &[McpServer], index: Option<usize>, server: McpServer) -> Vec<McpServer> {
    let mut servers = servers.to_vec();
    match index.filter(|index| *index < servers.len()) {
        Some(index) => servers[index] = server,
        None => servers.push(server),
    }
    servers
}

/// Keep exact legacy rows during unrelated changes. Each persisted row can match only once.
fn apply(settings: &mut Settings, servers: Vec<McpServer>) -> Result<Vec<McpServer>, String> {
    let mut conflicts: Vec<_> = settings
        .mcp_servers
        .iter()
        .filter(|s| !valid_settings_identity(s))
        .collect();
    let mut valid = Vec::new();
    for server in &servers {
        if !valid_settings_identity(server)
            && let Some(index) = conflicts.iter().position(|old| *old == server)
        {
            conflicts.swap_remove(index);
        } else {
            valid.push(server.clone());
        }
    }
    nexus_desktop_mcp::mcp::check(&valid)?;
    for plugin in servers.iter().filter(|row| row.plugin.is_some()) {
        if let Some(server) = valid.iter().find(|row| row.name.eq_ignore_ascii_case(&plugin.name))
            && !settings.mcp_servers.contains(server)
        {
            return Err(format!(
                "Remove the invalid plugin entry before using the name {}.",
                server.name
            ));
        }
    }
    Ok(std::mem::replace(&mut settings.mcp_servers, servers))
}

enum Change {
    Edit {
        expected: Vec<McpServer>,
        updated: Vec<McpServer>,
    },
    Append(Vec<McpServer>),
}

impl Change {
    fn resolve(self, current: &[McpServer]) -> Result<Vec<McpServer>, String> {
        match self {
            Self::Edit { expected, updated } if current == expected => Ok(updated),
            Self::Edit { .. } => Err("MCP servers changed. Reopen Settings before editing them.".into()),
            Self::Append(added) => {
                let mut all = current.to_vec();
                all.extend(added);
                Ok(all)
            }
        }
    }
}

fn write(change: Change, given: Values) -> Result<Vec<Row>, String> {
    if !crate::desktop_settings::writable() {
        return Err(crate::desktop_settings::READ_ONLY.into());
    }
    let vault = crate::keychain::vault();
    let (settings, kept) =
        crate::desktop_settings::update_with_rollback(|settings| save(settings, change, &given, &vault))?;
    Ok(rows(settings.mcp_servers, &kept))
}

/// Vault ownership uses exact names. New server names must also avoid case variants of unowned entries.
fn preserve_unowned(
    previous: &[McpServer],
    current: &[McpServer],
    saved: &Values,
    mut kept: Values,
) -> Result<Values, String> {
    let owned: BTreeSet<_> = previous.iter().map(|server| server.name.as_str()).collect();
    let claimed: BTreeSet<_> = current
        .iter()
        .filter(|server| server.plugin.is_none() && !owned.contains(server.name.as_str()))
        .map(|server| server.name.to_ascii_lowercase())
        .collect();
    for (name, values) in saved {
        if owned.contains(name.as_str()) {
            continue;
        }
        if claimed.contains(&name.to_ascii_lowercase()) {
            return Err(
                "Saved credentials already use this name. Restore your settings or choose another server name.".into(),
            );
        }
        kept.insert(name.clone(), values.clone());
    }
    Ok(kept)
}

fn save<'a>(
    settings: &mut Settings,
    change: Change,
    given: &Values,
    vault: &'a nexus_desktop_core::secrets::Vault,
) -> Result<(Values, impl FnOnce() -> Result<(), String> + use<'a>), String> {
    // The settings lock covers validation, vault access and the file write.
    let servers = change.resolve(&settings.mcp_servers)?;
    let mut previous = apply(settings, servers)?;
    for name in given.keys() {
        CustomName::parse(name)?;
        if settings
            .mcp_servers
            .iter()
            .any(|server| server.name == *name && server.plugin.is_some())
        {
            return Err("Remove the invalid plugin entry before saving credentials.".into());
        }
    }
    // Plugin entries never own Settings credentials, even under the same name.
    previous.retain(|old| old.plugin.is_none());
    const UNREADABLE: &str = "Nexus could not read the saved MCP credentials. It stopped the save to preserve them.";
    let original = vault.try_get(VAULT_ACCOUNT).map_err(|_| UNREADABLE)?;
    let saved: Values = original
        .as_deref()
        .map(|text| serde_json::from_str(text).map_err(|_| UNREADABLE))
        .transpose()?
        .unwrap_or_default();
    // Only previously declared keys at the exact persisted name can supply an editor value.
    let existing = nexus_desktop_mcp::mcp::merge(&previous, &saved, &Values::new());
    let kept = nexus_desktop_mcp::mcp::merge(&settings.mcp_servers, &existing, given);
    let persisted = preserve_unowned(&previous, &settings.mcp_servers, &saved, kept.clone())?;
    let changed = persisted != saved;
    if changed {
        if persisted.is_empty() {
            vault.delete(VAULT_ACCOUNT)?;
        } else {
            vault.set(
                VAULT_ACCOUNT,
                &serde_json::to_string(&persisted).map_err(|_| "Could not encode MCP credentials.")?,
            )?;
        }
    }
    let rollback = move || {
        if !changed {
            return Ok(());
        }
        match original {
            Some(text) => vault.set(VAULT_ACCOUNT, &text),
            None => vault.delete(VAULT_ACCOUNT),
        }
        .map_err(|_| {
            "Could not restore MCP credentials. Check the credential store before starting a session.".to_string()
        })
    };
    Ok((kept, rollback))
}

/// Append reviewed names under the settings lock. A concurrent name clash fails validation.
pub(crate) fn save_list(servers: Vec<McpServer>) -> Result<(), String> {
    write(Change::Append(servers), Values::new()).map(|_| ())
}

pub(crate) fn add_one(server: McpServer, given: Values) -> Result<(), String> {
    write(Change::Append(vec![server]), given).map(|_| ())
}

/// The open editor: `index` None for a new server.
struct Editor {
    index: Option<usize>,
    enabled: bool,
    remote: bool,
    name: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<TextareaState>,
    url: Entity<InputState>,
    /// Each secret's name and value fields; `saved` says a value is in the keychain.
    secrets: Vec<(Entity<InputState>, Entity<InputState>, bool)>,
}

impl Editor {
    fn new(index: Option<usize>, row: Option<&Row>, window: &mut Window, cx: &mut App) -> Editor {
        let draft = row.map(|row| Draft::of(&row.server)).unwrap_or_default();
        let input = |value: &str, placeholder: &str, window: &mut Window, cx: &mut App| {
            let value = value.to_string();
            let placeholder = placeholder.to_string();
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(value, window, cx);
                state
            })
        };
        let args = {
            let value = draft.args.clone();
            cx.new(|cx| {
                let mut state = TextareaState::new(window, cx)
                    .rows(3)
                    .placeholder("One argument per line");
                state.set_value(value, window, cx);
                state
            })
        };
        let mut editor = Editor {
            index,
            enabled: row.is_none_or(|row| row.server.enabled),
            remote: draft.remote,
            name: input(&draft.name, "github", window, cx),
            command: input(&draft.command, "npx", window, cx),
            args,
            url: input(&draft.url, "https://mcp.example.com/mcp", window, cx),
            secrets: Vec::new(),
        };
        for (name, _) in &draft.secrets {
            let saved = row.is_some_and(|row| row.saved.contains(name));
            editor.add_secret(name, saved, window, cx);
        }
        editor
    }

    fn add_secret(&mut self, name: &str, saved: bool, window: &mut Window, cx: &mut App) {
        let name_field = {
            let name = name.to_string();
            let placeholder = if self.remote { "Authorization" } else { "API_KEY" };
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(name, window, cx);
                state
            })
        };
        let value = cx.new(|cx| {
            InputState::new(window, cx).masked(true).placeholder(if saved {
                "Saved. Re-enter if renamed"
            } else {
                "Value"
            })
        });
        self.secrets.push((name_field, value, saved));
    }

    fn draft(&self, cx: &App) -> Draft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        Draft {
            remote: self.remote,
            name: text(&self.name),
            command: text(&self.command),
            args: self.args.read(cx).value().to_string(),
            url: text(&self.url),
            secrets: self
                .secrets
                .iter()
                .map(|(name, value, _)| (text(name), text(value)))
                .collect(),
        }
    }
}

struct McpPage {
    ctx: DeviceCtx,
    servers: Load<Vec<Row>>,
    editor: Option<Editor>,
    /// The server whose Remove was pressed once.
    confirm_remove: Option<String>,
    saving: bool,
    error: Option<SharedString>,
    /// Why outside access's switch or a Revoke failed (`outside_access.rs`).
    outside_problem: Option<SharedString>,
}

impl McpPage {
    fn load(&mut self, cx: &mut Context<Self>) {
        self.servers = Load::Loading;
        off_thread(
            cx,
            || settings_rows(crate::desktop_settings::load(), &crate::keychain::vault()),
            |this, rows, _| this.servers = Load::Ready(rows),
        );
    }

    fn current(&self) -> Vec<McpServer> {
        match &self.servers {
            Load::Ready(rows) => rows.iter().map(|row| row.server.clone()).collect(),
            _ => Vec::new(),
        }
    }

    /// Save `servers` and `given`, off the UI thread; the editor closes once saved.
    fn save(&mut self, servers: Vec<McpServer>, given: Values, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        let saved = self.ctx.settings_saved.clone();
        let change = Change::Edit {
            expected: self.current(),
            updated: servers,
        };
        off_thread(
            cx,
            move || write(change, given),
            move |this, written, cx| {
                this.saving = false;
                this.confirm_remove = None;
                match written {
                    Ok(rows) => {
                        this.servers = Load::Ready(rows);
                        this.editor = None;
                        saved(&crate::desktop_settings::load(), cx);
                    }
                    Err(error) => this.error = Some(error.into()),
                }
            },
        );
        cx.notify();
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut servers = self.current();
        if let Some(server) = servers.get_mut(index) {
            server.enabled = !server.enabled;
            self.save(servers, Values::new(), cx);
        }
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut servers = self.current();
        let Some(name) = servers.get(index).map(|server| server.name.clone()) else {
            return;
        };
        if self.confirm_remove.as_deref() != Some(name.as_str()) {
            self.confirm_remove = Some(name);
            cx.notify();
            return;
        }
        servers.remove(index);
        self.save(servers, Values::new(), cx);
    }

    /// "Add it ›" on a server that needs a value: its editor opens with the caret in the first value not saved.
    fn add_value(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(Some(index), window, cx);
        if let Some(editor) = &self.editor
            && let Some((_, value, _)) = editor.secrets.iter().find(|(_, _, saved)| !saved)
        {
            value.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    fn edit(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let row = match (&self.servers, index) {
            (Load::Ready(rows), Some(index)) => rows.get(index).cloned(),
            _ => None,
        };
        self.error = None;
        self.confirm_remove = None;
        let editor = Editor::new(index, row.as_ref(), window, cx);
        // The editor opens ready for typing in its first field, the name.
        editor.name.update(cx, |state, cx| state.focus(window, cx));
        self.editor = Some(editor);
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let draft = editor.draft(cx);
        let servers = with_server(&self.current(), editor.index, draft.server(editor.enabled));
        self.save(servers, draft.values(), cx);
    }

    /// A server as a row of the Servers card: its mark, its name and kind over its command or URL, then its status, a
    /// quiet Edit and its switch. Remove is in the editor, so no row carries a red button.
    fn render_row(&self, index: usize, row: &Row, palette: Palette, cx: &mut Context<Self>) -> Div {
        let status = row.status();
        let remote = row.server.url.is_some();
        let missing = row.missing();
        let editable = crate::desktop_settings::writable() && !self.saving;
        let name = row.server.name.clone();
        let switch = ui::switch(
            SharedString::from(format!("mcp-on-{name}")),
            row.server.enabled,
            !editable,
            palette,
        );
        let switch = if editable {
            switch
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(index, cx)))
                .into_any_element()
        } else {
            switch.into_any_element()
        };
        let edit = editable.then(|| {
            ui::ghost_button(SharedString::from(format!("mcp-edit-{name}")), "Edit", palette)
                .on_click(cx.listener(move |this, _, window, cx| this.edit(Some(index), window, cx)))
        });
        // The command, or the URL; a server waiting on a value names it after.
        let mut line = h_flex()
            .min_w(px(0.))
            .gap(px(4.))
            .text_size(px(12.))
            .text_color(palette.faint)
            .child(
                div()
                    .min_w(px(0.))
                    .when(!remote, |line| line.font_family(ui::MONO))
                    .truncate()
                    .child(row.line()),
            );
        if status == Status::PluginOrigin {
            line = line.child(div().flex_none().child("· Invalid plugin source. Remove and re-add."));
        } else if status == Status::InvalidName {
            let reason = if CustomName::reserved(&name) {
                "Reserved name"
            } else {
                "Invalid name"
            };
            line = line.child(div().flex_none().child(format!("· {reason}. Rename or remove.")));
        } else if status == Status::NeedsValue {
            line = line.child(
                div()
                    .flex_none()
                    .child(format!("· No value for {}", missing.join(", "))),
            );
            // The fix is on this page: the editor opens with the caret in the value.
            if editable {
                line = line.child(
                    crate::setup::quiet::link(SharedString::from(format!("mcp-add-value-{name}")), "Add it", palette)
                        .on_click(cx.listener(move |this, _, window, cx| this.add_value(index, window, cx))),
                );
            }
        }
        ui::card_row()
            .child(server_tile(&row.server.name, remote, palette))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .when(status == Status::Off, |column| column.opacity(0.6))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(div().text_size(px(13.)).text_color(palette.strong).child(name.clone()))
                            .child(ui::pill(if remote { "Remote" } else { "Local" }, palette)),
                    )
                    .child(line),
            )
            .child(ui::status(status.label(), status.color(palette), palette))
            .children(edit)
            .child(switch)
    }

    /// The editor, in the Servers card where its row was (or at the card's end for a new server): the kind, the fields,
    /// the variables or headers, and a footer with Remove at the left and Save at the right.
    fn render_editor(&self, editor: &Editor, rows: &[Row], palette: Palette, cx: &mut Context<Self>) -> Div {
        let editing = editor.index.and_then(|index| rows.get(index).map(|row| (index, row)));
        let title = match editing {
            Some((_, row)) => format!("Edit {}", row.server.name),
            None => "Add a server".to_string(),
        };
        let what = if editor.remote {
            "Headers"
        } else {
            "Environment variables"
        };
        let head = h_flex()
            .gap(px(12.))
            .child(match editing {
                Some((_, row)) => server_tile(&row.server.name, editor.remote, palette),
                None => ui::icon_tile(Lucide::Plus, palette),
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .truncate()
                    .child(title),
            )
            .child(
                ui::tabs(palette)
                    .child(
                        ui::tab("mcp-kind-local", "Local command", !editor.remote, palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(editor) = &mut this.editor {
                                    editor.remote = false;
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        ui::tab("mcp-kind-remote", "Remote URL", editor.remote, palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(editor) = &mut this.editor {
                                    editor.remote = true;
                                }
                                cx.notify();
                            },
                        )),
                    ),
            );
        // Name beside the command or URL, as one line: both are short, and the URL wants the width.
        let target = if editor.remote {
            ui::field(
                "URL",
                ui::input_box(&editor.url, palette).font_family(ui::MONO),
                palette,
            )
        } else {
            ui::field(
                "Command",
                ui::input_box(&editor.command, palette).font_family(ui::MONO),
                palette,
            )
        };
        let mut form = v_flex().gap(px(12.)).child(head).child(
            h_flex()
                .gap(px(10.))
                .items_start()
                .child(div().w(px(200.)).flex_none().child(ui::field(
                    "Name",
                    ui::input_box(&editor.name, palette),
                    palette,
                )))
                .child(div().flex_1().min_w(px(0.)).child(target)),
        );
        if !editor.remote {
            form = form.child(ui::field(
                "Arguments",
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .bg(palette.hover)
                    .text_size(px(13.))
                    .font_family(ui::MONO)
                    .child(Textarea::new(&editor.args).appearance(false)),
                palette,
            ));
        }
        let mut secrets = v_flex().gap(px(6.)).child(ui::label(what, palette));
        for (ix, (name, value, _)) in editor.secrets.iter().enumerate() {
            secrets = secrets.child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .w(px(200.))
                            .flex_none()
                            .child(ui::input_box(name, palette).font_family(ui::MONO)),
                    )
                    .child(ui::input_box(value, palette))
                    .child(
                        ui::focusable(
                            h_flex()
                                .id(("mcp-secret-remove", ix))
                                .flex_none()
                                .size(px(ui::CONTROL_HEIGHT))
                                .justify_center()
                                .rounded(px(8.))
                                .cursor_pointer()
                                .hover(|style| style.bg(palette.hover))
                                .active(|style| style.opacity(0.8)),
                            palette,
                        )
                        .child(ui::icon(Lucide::X, palette.icon))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = &mut this.editor
                                && ix < editor.secrets.len()
                            {
                                editor.secrets.remove(ix);
                            }
                            cx.notify();
                        })),
                    ),
            );
        }
        secrets = secrets
            .child(
                h_flex().child(
                    ui::ghost_button(
                        "mcp-secret-add",
                        if editor.remote {
                            "Add a header"
                        } else {
                            "Add a variable"
                        },
                        palette,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(editor) = &mut this.editor {
                            editor.add_secret("", false, window, cx);
                        }
                        cx.notify();
                    })),
                ),
            )
            .child(ui::setting_detail(values_note(false), palette))
            .children(
                editor
                    .remote
                    .then(|| ui::setting_detail(values_note(true), palette).text_color(palette.warning)),
            );
        // Remove asks once, here: the question names the server, and the button keeps its width.
        let remove = editing.map(|(index, row)| {
            let asking = self.confirm_remove.as_deref() == Some(row.server.name.as_str());
            let label = if asking {
                format!("Remove {}?", row.server.name)
            } else {
                "Remove server".to_string()
            };
            let button = if asking {
                ui::danger_button("mcp-remove", label, palette)
            } else {
                ui::ghost_button("mcp-remove", label, palette).text_color(palette.destructive)
            };
            button.on_click(cx.listener(move |this, _, _, cx| this.remove(index, cx)))
        });
        let footer = h_flex()
            .gap(px(8.))
            .px(px(16.))
            .py(px(12.))
            .border_t_1()
            .border_color(palette.border)
            .children(remove)
            .child(div().flex_1())
            .child(
                ui::button("mcp-cancel", "Cancel", palette).on_click(cx.listener(|this, _, _, cx| {
                    this.editor = None;
                    this.error = None;
                    this.confirm_remove = None;
                    cx.notify();
                })),
            )
            .child(
                ui::primary_button("mcp-save", if self.saving { "Saving…" } else { "Save" }, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
            );
        v_flex()
            .child(form.child(secrets).px(px(16.)).pt(px(14.)).pb(px(14.)))
            .child(footer)
    }

    /// The built-in server and the link to Connectors.
    fn render_builtin(&self, palette: Palette) -> Div {
        let builtin = ui::card_row()
            .child(ui::mark_tile(crate::assets::APP_MARK, None, palette))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(div().text_size(px(13.)).text_color(palette.strong).child(BUILTIN))
                            .child(ui::pill("Built in", palette)),
                    )
                    .child(ui::setting_detail(
                        "Nexus tools and connectors, signed in as this app.",
                        palette,
                    )),
            );
        let navigate = self.ctx.navigate.clone();
        let connectors = ui::nav_row(
            "mcp-manage-connectors",
            Lucide::Blocks,
            "Connectors",
            "Connect accounts and see which services your organization allows. No server per service.",
            false,
            ui::CardEdge::BOTTOM,
            palette,
        )
        .on_click(move |_, window, cx| navigate(super::PageId::Connectors, window, cx));
        v_flex()
            .child(ui::group_head("Included with Nexus", palette))
            .child(ui::group(
                [Some(builtin.into_any_element()), Some(connectors.into_any_element())],
                palette,
            ))
    }
}

/// A server's mark: the service's logo when its name is one the app knows (`linear`, `github`), else a terminal for a
/// command or a globe for a URL.
fn server_tile(name: &str, remote: bool, palette: Palette) -> Div {
    match crate::assets::connector_named(name) {
        Some((path, color)) => ui::mark_tile(path, color, palette),
        None => ui::icon_tile(if remote { Lucide::Globe } else { Lucide::SquareTerminal }, palette),
    }
}

impl Render for McpPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let mut page = v_flex()
            .w_full()
            .child(ui::lead(
                "Every Code session gets these, on top of the agent's own. A change applies the next time a session's \
                 agent starts.",
                palette,
            ))
            .children(read_only_note(palette));
        let editable = crate::desktop_settings::writable() && !self.saving;
        // The Servers card's head: how many, Refresh, and Add server while no editor is open.
        let servers_head = |count: Option<usize>, cx: &mut Context<Self>| {
            let add = if editable && self.editor.is_none() {
                ui::button("mcp-add", "Add server", palette)
                    .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx)))
                    .into_any_element()
            } else {
                ui::disabled_button("mcp-add", "Add server", palette).into_any_element()
            };
            ui::group_head("Additional servers", palette)
                .children(count.filter(|count| *count > 0).map(|count| {
                    div()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(count.to_string())
                }))
                .child(
                    ui::ghost_button("mcp-refresh", "Refresh", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                )
                .child(add)
        };
        page = match &self.servers {
            Load::Loading => page.child(servers_head(None, cx)).child(ui::skeleton(3, palette)),
            Load::Failed(error) => page.child(ui::failed(error.clone(), palette)),
            Load::Ready(rows) => {
                let editing = self.editor.as_ref().and_then(|editor| editor.index);
                let mut items: Vec<Option<AnyElement>> = Vec::new();
                for (index, row) in rows.iter().enumerate() {
                    items.push(Some(match (&self.editor, editing == Some(index)) {
                        (Some(editor), true) => self.render_editor(editor, rows, palette, cx).into_any_element(),
                        _ => self.render_row(index, row, palette, cx).into_any_element(),
                    }));
                }
                if let Some(editor) = self.editor.as_ref().filter(|editor| editor.index.is_none()) {
                    items.push(Some(self.render_editor(editor, rows, palette, cx).into_any_element()));
                }
                if items.is_empty() {
                    let add = if editable {
                        ui::primary_button("mcp-add-first", "Add server", palette)
                            .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx)))
                            .into_any_element()
                    } else {
                        ui::disabled_button("mcp-add-first", "Add server", palette).into_any_element()
                    };
                    items.push(Some(
                        v_flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(16.))
                            .py(px(24.))
                            .child(ui::icon_tile(Lucide::SquareTerminal, palette).mb(px(4.)))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(palette.strong)
                                    .child("No additional servers"),
                            )
                            .child(ui::setting_detail(
                                "Add another tool with a command or a remote server's URL.",
                                palette,
                            ))
                            .child(h_flex().mt(px(6.)).gap(px(8.)).child(add).child({
                                let navigate = self.ctx.navigate.clone();
                                ui::button(
                                    "mcp-bring-setup",
                                    "Bring your setup from Claude Code, Cursor or Codex",
                                    palette,
                                )
                                .on_click(move |_, window, cx| navigate(super::PageId::ImportSetup, window, cx))
                            }))
                            .into_any_element(),
                    ));
                }
                page.child(self.render_builtin(palette))
                    .child(servers_head(Some(rows.len()), cx))
                    .child(ui::group(items, palette))
                    .children(
                        self.error
                            .clone()
                            .map(|error| ui::error_line(error, palette).mt(px(8.))),
                    )
                    .child(ui::footnote(
                        "Saved values stay in the OS credential store. If you rename a server, enter its values again.",
                        palette,
                    ))
            }
        };
        let outside = super::outside_access::render(
            (self.ctx.code)(cx).outside,
            self.outside_problem.clone(),
            |this: &mut McpPage, problem| this.outside_problem = problem,
            palette,
            cx,
        );
        page.children(outside)
    }
}

/// The editor's note under the values. A remote server gets a second note: the coding agent sends its headers itself,
/// so the values are in the agent's environment, where every command it runs can read them.
fn values_note(remote: bool) -> &'static str {
    if remote {
        "The coding agent sends these headers itself. Commands it runs can read their values."
    } else {
        "An empty field keeps the saved value for the same server and field names. After a rename, enter the value again."
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::collections::BTreeMap;

    fn linear() -> Draft {
        Draft {
            remote: false,
            name: " linear ".into(),
            command: "npx".into(),
            args: "-y\n\nlinear-mcp\n".into(),
            url: String::new(),
            secrets: vec![("LINEAR_KEY".into(), "s3cret".into()), (" ".into(), String::new())],
        }
    }

    #[test]
    fn reserved_names_are_inactive_even_when_enabled_or_missing_values() {
        for name in [
            "NEXUS",
            "nexus_app",
            "nexus_browser",
            "nexus__alias",
            "nexus_app_terminal",
        ] {
            let mut server = linear().server(true);
            server.name = name.into();
            let mut row = Row {
                server,
                saved: BTreeSet::new(),
            };
            assert_eq!(row.status(), Status::InvalidName);
            row.saved.insert("LINEAR_KEY".into());
            assert_eq!(row.status().label(), "Inactive");
            row.server.enabled = false;
            assert_eq!(row.status(), Status::InvalidName);
        }
    }

    #[test]
    fn says_what_each_server_needs_without_starting_it() {
        let docs = Draft {
            remote: true,
            name: "docs".into(),
            url: "https://mcp.example.test/mcp".into(),
            secrets: vec![("Authorization".into(), String::new())],
            ..Draft::default()
        };
        let servers = vec![
            linear().server(true),
            docs.server(true),
            Draft {
                name: "off".into(),
                command: "srv".into(),
                ..Draft::default()
            }
            .server(false),
        ];
        let values = Values::from([(
            "linear".to_string(),
            BTreeMap::from([("LINEAR_KEY".to_string(), "s3cret".to_string())]),
        )]);
        let rows = rows(servers, &values);
        assert_eq!(rows[0].status(), Status::Configured);
        assert_eq!(rows[0].line(), "npx -y linear-mcp");
        assert_eq!(rows[1].status(), Status::NeedsValue);
        assert_eq!(rows[1].missing(), vec!["Authorization"]);
        assert_eq!(rows[1].line(), "https://mcp.example.test/mcp");
        assert_eq!(rows[2].status(), Status::Off);
    }

    #[test]
    fn a_remote_server_warns_that_the_agent_can_read_its_headers() {
        assert!(values_note(true).contains("can read their values"));
        assert!(!values_note(false).contains("agent"));
    }

    #[test]
    fn the_editor_makes_the_server_and_only_the_values_typed() {
        let server = linear().server(true);
        assert_eq!(server.name, "linear");
        assert_eq!(server.args, vec!["-y", "linear-mcp"]);
        assert_eq!(server.secrets, vec!["LINEAR_KEY"]);
        assert_eq!(linear().values()["linear"]["LINEAR_KEY"], "s3cret");
        assert_eq!(Draft::of(&server).server(true), server);
        assert!(
            Draft::of(&server).values().is_empty(),
            "an empty value keeps the saved one"
        );
    }

    #[test]
    fn add_edit_toggle_and_remove_save_the_list() {
        let file = crate::desktop_settings::TempFile::new("mcp");
        let added = with_server(&[], None, linear().server(true));
        file.update(|settings| apply(settings, added.clone())).expect("added");
        let mut edited = linear();
        edited.url = "https://mcp.example.test".into();
        edited.remote = true;
        let list = with_server(&added, Some(0), edited.server(false));
        file.update(|settings| apply(settings, list)).expect("edited");
        let saved = nexus_desktop_core::settings::load(file.path()).mcp_servers;
        assert_eq!(saved.len(), 1);
        assert!(!saved[0].enabled);
        assert_eq!(saved[0].url.as_deref(), Some("https://mcp.example.test"));
        assert_eq!(saved[0].command, None);
        // A list the Nexus app would refuse is not saved.
        let twice = with_server(&saved, None, saved[0].clone());
        assert!(file.update(|settings| apply(settings, twice)).is_err());
        file.update(|settings| apply(settings, Vec::new())).expect("removed");
        assert!(nexus_desktop_core::settings::load(file.path()).mcp_servers.is_empty());
    }
}

#[cfg(test)]
#[path = "mcp_recovery_tests.rs"]
mod recovery_tests;
