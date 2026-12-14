//! Settings › Servers (the Nexus app's `settings/servers.tsx` and `server-settings.tsx`): your own Linux servers that run
//! Code sessions over SSH, from the Nexus app's `settings.json` (`machines` of kind `ssh`). Add and Remove change that
//! list here, through `nexus-desktop-core`, while this build owns the store.
//!
//! Each server is a row (`server_row.rs`) whose look comes from its connection's state (`state.rs`, from
//! `machines.rs`). Its chevron opens its details (`details.rs`): its host's Nexus sign-in (signed in from here with a
//! device code), Claude Code and Codex there, and whether the host starts on boot. "+ Add server" opens a draft row
//! (`add.rs`) that checks a host before it is added; once saved, the connection installs the Nexus host there.
//! Removing a server only forgets it here: its host and sessions keep running there.

mod add;
mod details;
mod rename;
mod server_row;
mod state;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::settings::{MachineSetting, Settings};

use super::desktop_app::{read_only_note, save_settings};
use super::{Ctx, DeviceCtx, Load, palette, ui};
use crate::machine_view::plain_error;
use crate::machines::ServerView;
use crate::palette::Palette;
use server_row::Confirm;

/// Whether the settings nav opens this page here (true) or in the browser.
pub const NATIVE: bool = true;

/// How long a Copy button reads "Copied".
const COPIED: Duration = Duration::from_millis(1200);

pub fn build(ctx: DeviceCtx, account: Option<Ctx>, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let view = cx.new(|cx| {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("The host's name, unless you name it"));
        let ssh = cx.new(|cx| InputState::new(window, cx).placeholder("me@my-server.example.com"));
        let subscriptions = vec![
            cx.subscribe_in(
                &ssh,
                window,
                |this: &mut ServersPage, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.draft_enter(window, cx),
                    InputEvent::Change => this.draft_edited(cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &name,
                window,
                |this: &mut ServersPage, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.draft_enter(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
        ];
        // The skeleton waits out the hold-off: settings usually load sooner, and then nothing flashes.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::motion::HOLD_OFF).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        // The servers' connections as they change.
        let changes = cx.spawn(async move |this, cx| {
            let mut changes = crate::machines::get().subscribe();
            while changes.next().await.is_some() {
                while changes.try_recv().is_ok() {}
                let read = this.update(cx, |this, cx| {
                    this.read_machines(cx);
                    this.take_sign_in_ask(cx);
                });
                if read.is_err() {
                    break;
                }
            }
        });
        let mut page = ServersPage {
            ctx,
            account,
            servers: Load::Loading,
            machines: crate::machines::get().servers(),
            hosts: Vec::new(),
            name,
            ssh,
            draft: None,
            save_problem: None,
            highlight: None,
            opened: Instant::now(),
            draft_closing: false,
            leaving: HashSet::new(),
            copied: None,
            confirm_focus: cx.focus_handle(),
            new: HashSet::new(),
            confirm: None,
            menu: None,
            renaming: None,
            seen: HashMap::new(),
            tick: None,
            saving: false,
            error: None,
            open: HashSet::new(),
            checks: HashMap::new(),
            acting: HashMap::new(),
            problems: HashMap::new(),
            sign_in: None,
            _subscriptions: subscriptions,
            _changes: changes,
        };
        page.note_statuses();
        page.load(cx);
        page.take_sign_in_ask(cx);
        page
    });
    Some(view.into())
}

/// The servers reached over SSH; cloud machines are on the Cloud page.
fn ssh_servers(settings: &Settings) -> Vec<MachineSetting> {
    settings
        .machines
        .iter()
        .filter(|machine| machine.kind == "ssh" && !machine.ssh.trim().is_empty())
        .cloned()
        .collect()
}

/// Forget server `id`. A cloud machine is not removed here: it is deleted on the Cloud page.
fn remove_server(settings: &mut Settings, id: &str) -> Result<(), String> {
    let before = settings.machines.len();
    settings
        .machines
        .retain(|machine| !(machine.id == id && machine.kind == "ssh"));
    if settings.machines.len() == before {
        return Err("That server is not on the list.".into());
    }
    Ok(())
}

/// What a server's Sign-ins say about its host starting on boot.
fn boot_note(name: &str, starts: bool) -> String {
    if starts {
        format!("The Nexus host starts when {name} boots, and runs after you log out.")
    } else {
        format!(
            "The Nexus host does not start when {name} boots: after a restart, sessions there wait until Nexus \
             connects again. Turning it on leaves the host and its sessions running."
        )
    }
}

/// A server's Nexus sign-in on its way: the code to approve once its host prints it.
struct SignIn {
    machine: String,
    code: Option<(String, String)>,
    _task: Task<()>,
}

struct ServersPage {
    ctx: DeviceCtx,
    account: Option<Ctx>,
    servers: Load<Vec<MachineSetting>>,
    /// Their connections, as `machines.rs` has them now.
    machines: Vec<ServerView>,
    /// The hosts `~/.ssh/config` names, offered under the SSH field.
    hosts: Vec<String>,
    /// The draft row's fields: its SSH destination and its name.
    name: Entity<InputState>,
    ssh: Entity<InputState>,
    /// The draft row, while a server is being added, and why its save failed.
    draft: Option<add::Draft>,
    save_problem: Option<SharedString>,
    /// The host highlighted in the draft's ~/.ssh/config list, moved with ↑ and ↓.
    highlight: Option<usize>,
    /// When the page opened: the skeleton waits out `HOLD_OFF` from here.
    opened: Instant,
    /// The draft is collapsing away (Cancel, Esc), before it is dropped.
    draft_closing: bool,
    /// Rows collapsing away before their removal saves.
    leaving: HashSet<String>,
    /// The Copy button that reads "Copied", and since when.
    copied: Option<(String, Instant)>,
    /// A confirm strip's Cancel, which takes the focus when the strip opens.
    confirm_focus: FocusHandle,
    /// Servers added in this visit: their first connection reads "Installing…".
    new: HashSet<String>,
    /// The row asking once more before it removes, or updates while sessions run there.
    confirm: Option<(String, Confirm)>,
    /// The row whose "…" menu is open.
    menu: Option<String>,
    /// The row whose name is a field, while it is renamed.
    renaming: Option<rename::Renaming>,
    /// Each server's status and when the page saw it arrive, for the "Next try in" countdown.
    seen: HashMap<String, (nexus_remote::machine::Status, Instant)>,
    /// Redraws once a second while a countdown shows.
    tick: Option<Task<()>>,
    saving: bool,
    error: Option<SharedString>,
    /// Servers whose details are open, what each check read, and the servers with an action on its way (since when).
    open: HashSet<String>,
    checks: HashMap<String, details::Probe>,
    acting: HashMap<String, Instant>,
    problems: HashMap<String, SharedString>,
    sign_in: Option<SignIn>,
    _subscriptions: Vec<Subscription>,
    _changes: Task<()>,
}

impl ServersPage {
    fn load(&mut self, cx: &mut Context<Self>) {
        self.servers = Load::Loading;
        super::desktop_app::off_thread(
            cx,
            || {
                (
                    ssh_servers(&crate::desktop_settings::load()),
                    crate::machines::ssh_hosts(),
                )
            },
            |this, (servers, hosts), _| {
                this.servers = Load::Ready(servers);
                this.hosts = hosts;
            },
        );
    }

    fn read_machines(&mut self, cx: &mut Context<Self>) {
        self.machines = crate::machines::get().servers();
        self.note_statuses();
        cx.notify();
    }

    /// Notes when each server's status changed, so an offline row counts down from its own arrival.
    fn note_statuses(&mut self) {
        let now = Instant::now();
        for machine in &self.machines {
            let changed = self
                .seen
                .get(&machine.id)
                .is_none_or(|(status, _)| *status != machine.status);
            if changed {
                self.seen.insert(machine.id.clone(), (machine.status.clone(), now));
            }
        }
    }

    /// Redraws once a second while any row counts down; stops when none does.
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_some() {
            return;
        }
        self.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let counting = this.update(cx, |this, cx| {
                    cx.notify();
                    this.counting_down()
                });
                if !counting.unwrap_or(false) {
                    break;
                }
            }
            let _ = this.update(cx, |this, _| this.tick = None);
        }));
    }

    fn counting_down(&self) -> bool {
        match &self.servers {
            Load::Ready(servers) => servers.iter().any(|server| self.view_of(server).2.retry_in.is_some()),
            _ => false,
        }
    }

    /// "Try now" and "Try again": the connection tries at once, and its status says how it goes.
    fn try_now(&mut self, id: String, cx: &mut Context<Self>) {
        self.problems.remove(&id);
        if let Err(error) = crate::machines::get().reconnect(&id) {
            self.problems.insert(id, plain_error(&error).into());
        }
        cx.notify();
    }

    fn machine(&self, id: &str) -> Option<&ServerView> {
        self.machines.iter().find(|machine| machine.id == id)
    }

    fn save(
        &mut self,
        change: impl FnOnce(&mut Settings) -> Result<Option<String>, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        save_settings(&self.ctx, cx, change, |this, saved, cx| {
            this.saving = false;
            this.confirm = None;
            match &saved {
                // A removed row is off the list now; a failed removal brings its row back.
                Ok((settings, _)) => {
                    let listed = ssh_servers(settings);
                    this.leaving.retain(|id| listed.iter().any(|server| server.id == *id));
                }
                Err(_) => this.leaving.clear(),
            }
            match saved {
                Ok((settings, added)) => {
                    this.servers = Load::Ready(ssh_servers(&settings));
                    // The draft becomes the server's row in place.
                    if let Some(added) = added {
                        this.new.insert(added);
                        this.draft = None;
                    }
                    this.read_machines(cx);
                }
                Err(error) => match this.draft.take() {
                    Some(add::Draft::Saving { ssh, check, .. }) => {
                        this.draft = Some(add::Draft::Checked { ssh, check });
                        this.save_problem = Some(plain_error(&error).into());
                    }
                    draft => {
                        this.draft = draft;
                        this.error = Some(plain_error(&error).into());
                    }
                },
            }
        });
        cx.notify();
    }

    fn ssh_value(&self, cx: &App) -> String {
        self.ssh.read(cx).value().trim().to_string()
    }

    /// Forgets server `id`, once its confirm strip's Remove is pressed. Its row fades and collapses first (COLLAPSE),
    /// then the save drops it; a save that fails brings the row back with the error.
    fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        if self.sign_in.as_ref().is_some_and(|sign_in| sign_in.machine == id) {
            self.cancel_sign_in(cx);
        }
        self.leaving.insert(id.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::motion::COLLAPSE).await;
            let _ = this.update(cx, |this, cx| {
                if this.saving {
                    // Another change is saving: the row comes back, and Remove can be asked again.
                    this.leaving.remove(&id);
                    this.error = Some("Another change was saving. Remove it again.".into());
                    cx.notify();
                    return;
                }
                // The row stays collapsed until the save answers (`save` lets go of it).
                this.save(move |settings| remove_server(settings, &id).map(|()| None), cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks once more before `confirm` on server `id`: the strip under its row, with the focus on its Cancel, so Esc
    /// and Enter both answer it safely.
    fn ask(&mut self, id: String, confirm: Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm = Some((id, confirm));
        window.focus(&self.confirm_focus, cx);
        cx.notify();
    }

    /// Copies `text` and marks `key`'s button "Copied" for `COPIED`.
    fn copy(&mut self, key: String, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let at = Instant::now();
        self.copied = Some((key, at));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = this.update(cx, |this, cx| {
                if this.copied.as_ref().is_some_and(|(_, since)| *since == at) {
                    this.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether `key`'s button reads "Copied" now.
    fn copied(&self, key: &str) -> bool {
        self.copied.as_ref().is_some_and(|(copied, _)| copied == key)
    }

    /// Esc on the page: it closes what is open, the nearest first: a confirm, a menu, then the draft.
    fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirm.take().is_some() || self.menu.take().is_some() {
            cx.notify();
            return true;
        }
        if self.draft.as_ref().is_some_and(add::Draft::cancellable) {
            self.cancel_draft(cx);
            return true;
        }
        false
    }

    /// "Update": asked once more while sessions run there, since they stop.
    fn update(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.machine(&id).map_or(0, |machine| machine.busy);
        if busy > 0 {
            self.ask(id, Confirm::Update, window, cx);
            return;
        }
        self.update_now(id, cx);
    }

    fn update_now(&mut self, id: String, cx: &mut Context<Self>) {
        let answer = crate::machines::get().update(&id);
        self.act(id, answer, |_, _, _| {}, cx);
    }

    /// Runs a server's action: its button waits (its label shimmers after `HOLD_OFF`), and its error shows under the
    /// server.
    fn act<T: 'static>(
        &mut self,
        id: String,
        answer: futures::channel::oneshot::Receiver<Result<T, String>>,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.acting.insert(id.clone(), Instant::now());
        self.problems.remove(&id);
        // Draw again once the hold-off is over, so a wait that lasts shows its shimmer.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::motion::HOLD_OFF).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Cancelled.".into()));
            let _ = this.update(cx, |this, cx| {
                this.acting.remove(&id);
                match answer {
                    Ok(value) => done(this, value, cx),
                    Err(error) => {
                        this.problems.insert(id, plain_error(&error).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_sign_ins(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.open.remove(&id) {
            self.open.insert(id.clone());
            self.check(id, cx);
        }
        cx.notify();
    }

    /// Makes server `id`'s host start on boot, then reads the server again. The host running now goes on.
    fn start_on_boot(&mut self, id: String, cx: &mut Context<Self>) {
        let answer = crate::machines::get().start_on_boot(&id);
        let again = id.clone();
        self.act(id, answer, move |this, (), cx| this.check(again, cx), cx);
    }

    /// Signs server `id`'s host in to Nexus: its code shows here, and the approval page opens in the browser.
    fn start_sign_in(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(account) = &self.account else { return };
        let (codes, mut code_stream) = futures::channel::mpsc::unbounded::<(String, String)>();
        let answer = crate::machines::get().sign_in(&id, account.gateway.url(), codes);
        let machine = id.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut answer = answer;
            loop {
                futures::select! {
                    code = code_stream.next() => {
                        let Some((link, code)) = code else { continue };
                        let _ = this.update(cx, |this, cx| {
                            if !link.is_empty() {
                                crate::external_link::open(&link, cx);
                            }
                            if let Some(sign_in) = &mut this.sign_in {
                                sign_in.code = Some((link, code));
                            }
                            cx.notify();
                        });
                    }
                    signed = answer => {
                        let signed = signed.unwrap_or_else(|_| Err("Cancelled.".into()));
                        let _ = this.update(cx, |this, cx| {
                            this.sign_in = None;
                            match signed {
                                Ok(_) => this.check(machine.clone(), cx),
                                Err(error) if error == "Cancelled." => {}
                                Err(error) => {
                                    this.problems.insert(machine.clone(), plain_error(&error).into());
                                }
                            }
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        });
        self.problems.remove(&id);
        self.sign_in = Some(SignIn {
            machine: id,
            code: None,
            _task: task,
        });
        cx.notify();
    }

    /// A chat asked to sign a server in (`Machines::ask_sign_in`): its Sign-ins open and the sign-in starts, unless
    /// another is on its way.
    fn take_sign_in_ask(&mut self, cx: &mut Context<Self>) {
        if self.account.is_some()
            && let Some(id) = crate::machines::get().take_sign_in_ask()
        {
            self.take_sign_in_for(id, cx);
        }
    }

    /// Opens server `id`'s Sign-ins and starts its Nexus sign-in, unless another is on its way.
    fn take_sign_in_for(&mut self, id: String, cx: &mut Context<Self>) {
        if self.open.insert(id.clone()) {
            self.check(id.clone(), cx);
        }
        if self.sign_in.is_none() {
            self.start_sign_in(id, cx);
        }
    }

    fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Some(sign_in) = self.sign_in.take() {
            crate::machines::get().cancel_sign_in(&sign_in.machine);
        }
        cx.notify();
    }

    /// The section's head: "Your servers", and "+ Add server" while there is a list to add to. While a draft is open
    /// the button waits, so the page has one draft at a time.
    fn render_head(&self, empty: bool, palette: Palette, cx: &mut Context<Self>) -> Div {
        let add: Option<AnyElement> = (!empty || self.draft.is_some()).then(|| {
            if self.draft.is_some() || !crate::desktop_settings::writable() {
                ui::disabled_button("server-add", "+ Add server", palette).into_any_element()
            } else {
                ui::button("server-add", "+ Add server", palette)
                    .on_click(cx.listener(|this, _, window, cx| this.open_draft(None, window, cx)))
                    .into_any_element()
            }
        });
        ui::group_head("Your servers", palette).children(add)
    }

    /// No servers yet: one way in, and the hosts ~/.ssh/config already names.
    fn render_empty(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let writable = crate::desktop_settings::writable();
        let hosts: Vec<AnyElement> = self
            .hosts
            .iter()
            .take(8)
            .map(|host| {
                let picked = host.clone();
                ui::chip(
                    SharedString::from(format!("ssh-host-{host}")),
                    host.clone(),
                    false,
                    palette,
                )
                .font_family(ui::MONO)
                .when(writable, |chip| {
                    chip.on_click(
                        cx.listener(move |this, _, window, cx| this.open_draft(Some(picked.clone()), window, cx)),
                    )
                })
                .into_any_element()
            })
            .collect();
        let add = if writable {
            ui::primary_button("server-add-first", "+ Add server", palette)
                .on_click(cx.listener(|this, _, window, cx| this.open_draft(None, window, cx)))
                .into_any_element()
        } else {
            ui::disabled_button("server-add-first", "+ Add server", palette).into_any_element()
        };
        ui::empty_state(
            gpui_kit::assets::IconName::Server,
            "No servers yet",
            "Add one by its SSH host. Nexus installs its host there and keeps it connected.",
            palette,
        )
        .pt(px(40.))
        .child(add)
        .when(!hosts.is_empty(), |column| {
            column
                .child(div().pt(px(16.)).child(ui::label("In your ~/.ssh/config", palette)))
                .child(h_flex().flex_wrap().justify_center().gap(px(6.)).children(hosts))
        })
    }
}

fn agent_name(agent: &str) -> &str {
    nexus_client::agent_entries::Agent::parse(agent).map_or(agent, |agent| agent.entry().identity.name)
}

impl Render for ServersPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        if self.counting_down() {
            self.keep_ticking(cx);
        }
        let mut page = v_flex()
            .w_full()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.escape(cx) {
                    cx.stop_propagation();
                }
            }))
            .child(ui::lead(
                "Run Code sessions on your own Linux server over SSH. They keep going when this computer sleeps.",
                palette,
            ))
            .children(read_only_note(palette));
        let empty = matches!(&self.servers, Load::Ready(servers) if servers.is_empty());
        page = page.child(self.render_head(empty, palette, cx));
        page = match &self.servers {
            // Settings usually load within the hold-off; only a slower read shows the skeleton.
            Load::Loading if self.opened.elapsed() < crate::motion::HOLD_OFF => page,
            Load::Loading => page.child(ui::skeleton(2, palette)),
            Load::Failed(error) => page.child(ui::failed(error.clone(), palette)),
            Load::Ready(servers) if servers.is_empty() && self.draft.is_none() => {
                page.child(self.render_empty(palette, cx))
            }
            Load::Ready(servers) => {
                // The draft arrives (rise and fade) and leaves by collapsing (`cancel_draft`).
                let draft = self.draft.as_ref().map(|draft| {
                    let body = crate::motion::arrive(self.render_draft(draft, palette, cx), "server-draft", 4.);
                    crate::motion::reveal("server-draft-area", !self.draft_closing, Some(body.into_any_element()))
                        .into_any_element()
                });
                let rows: Vec<Option<AnyElement>> = std::iter::once(draft)
                    .chain(
                        servers
                            .iter()
                            .map(|server| Some(self.render_server(server, palette, cx).into_any_element())),
                    )
                    .collect();
                page.child(ui::group(rows, palette))
            }
        };
        page.children(self.error.clone().map(|error| ui::error_line(error, palette)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn says_whether_the_host_starts_on_boot() {
        assert!(boot_note("vps", true).starts_with("The Nexus host starts when vps boots"));
        let off = boot_note("vps", false);
        assert!(off.starts_with("The Nexus host does not start when vps boots"));
        assert!(off.contains("leaves the host and its sessions running"));
    }

    #[test]
    fn adds_and_removes_ssh_servers_only() {
        let file = crate::desktop_settings::TempFile::new("servers");
        nexus_desktop_core::settings::save(
            file.path(),
            &Settings {
                machines: vec![MachineSetting {
                    id: "cloud-1".into(),
                    name: "Cloud".into(),
                    kind: "cloud".into(),
                    ssh: String::new(),
                    cloud: None,
                }],
                ..Settings::default()
            },
        )
        .expect("save");
        let (_, added) = file
            .update(|settings| settings.add_ssh_machine("Build box", " dev@build.example.com "))
            .expect("added");
        assert!(
            file.update(|settings| settings.add_ssh_machine("", "-oProxyCommand=x"))
                .is_err()
        );
        let saved = nexus_desktop_core::settings::load(file.path());
        assert_eq!(
            ssh_servers(&saved)
                .iter()
                .map(|server| server.ssh.as_str())
                .collect::<Vec<_>>(),
            vec!["dev@build.example.com"]
        );
        assert!(
            file.update(|settings| remove_server(settings, "cloud-1")).is_err(),
            "cloud machines stay"
        );
        file.update(|settings| remove_server(settings, &added.id))
            .expect("removed");
        let saved = nexus_desktop_core::settings::load(file.path());
        assert!(ssh_servers(&saved).is_empty());
        assert_eq!(saved.machines.len(), 1);
    }
}
