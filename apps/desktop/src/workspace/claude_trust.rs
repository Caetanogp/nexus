//! The New session question about a project's own Claude settings or OpenCode config (`nexus_workbench::claude_trust`).
//! Until the person trusts the project, its Claude and OpenCode sessions load only the person's own settings. The
//! question shows once, as the first item of the setup strip (`start_blockers.rs`), only for Claude and OpenCode and
//! only when the chosen agent's project settings would turn something on.
//! Choose Trust or Don't trust. Use the sidebar project menu to change the answer later.
//!
//! The answer is read from the project's own runner (this computer's, or its server's) when New session opens or the
//! project changes. A runner that does not know the command (an older server) asks nothing. A send before the read
//! answers is not held: that session starts with only the person's settings, and its transcript says why.

use std::collections::{HashMap, HashSet};

use futures::{channel::oneshot, future::join_all};

use gpui_kit::*;
use nexus_workbench::claude_trust::ClaudeTrust;
use nexus_workbench::event::SessionAgent;
use serde_json::{Value, json};

use super::overlay::OverlaySlot;
use super::runs::Runs;
use super::{View, Workspace};
use crate::i18n::tr;

/// Each project's last read answer, by project id.
#[derive(Default)]
pub(super) struct Asks {
    pub(super) read: HashMap<String, ClaudeTrust>,
    pub(super) menu_ids: Vec<String>,
    pub(super) menu_reading: HashMap<String, Task<()>>,
    /// Copies that answered since the menu opened.
    pub(super) menu_answers: HashSet<String>,
    /// The project being read now.
    reading: Option<(String, Task<()>)>,
    pub(super) saving: HashSet<String>,
    /// Projects whose answer a session's trust notice asked for (`trust_notice_row.rs`): each is read once.
    pub(super) notice_reads: HashSet<String>,
    /// The same project menu's Memory row: each project's shared memory choice (`project_memory_menu.rs`).
    pub(super) memory: super::project_memory_menu::MemoryMenu,
}

pub(super) async fn trust_reply(answer: oneshot::Receiver<Result<Value, String>>) -> Result<ClaudeTrust, String> {
    let value = answer.await.map_err(|_| "The answer was lost.".to_string())??;
    serde_json::from_value(value).map_err(|error| error.to_string())
}

/// The setup item's title and text for `trust` and `agent`, when the question waits.
pub(super) fn question(trust: &ClaudeTrust, agent: SessionAgent) -> Option<(String, String)> {
    let found = trust.found_for(agent).filter(|_| trust.asks_for(agent))?;
    let name = crate::agents::ui(agent).short_name();
    Some((
        format!("Trust this project's {name} settings?"),
        format!(
            "It would turn on {}. Until you trust it, {name} uses only your own settings here. You can change this \
             later from the sidebar project menu.",
            found.summary()
        ),
    ))
}

impl Workspace {
    /// The New session form's local project, when its own settings matter: a Claude or OpenCode session that does not
    /// run on Cloud.
    fn claude_trust_project(&self) -> Option<&str> {
        let limited = ClaudeTrust::default().found_for(self.code_form.agent).is_some();
        (matches!(self.view, View::NewCode) && !self.cloud_ui.on && limited)
            .then_some(())
            .and(self.code_form.project.as_deref())
    }

    /// Reads the New session project's answer again (its folder may have changed since).
    pub(super) fn check_claude_trust(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.code_form.project.clone().filter(|_| !self.cloud_ui.on) else {
            return;
        };
        if self.claude_trust.saving.contains(&project)
            || self
                .claude_trust
                .reading
                .as_ref()
                .is_some_and(|(reading, _)| *reading == project)
        {
            return;
        }
        let Some(runs) = self.runs(&project) else {
            return;
        };
        let answer = runs.call("wb_project_claude_trust", json!({ "projectId": project }));
        let id = project.clone();
        let task = cx.spawn(async move |this, cx| {
            let trust = trust_reply(answer).await;
            this.update(cx, |this, cx| {
                this.claude_trust.reading = None;
                match trust {
                    Ok(trust) => {
                        this.claude_trust.read.insert(id, trust);
                    }
                    Err(error) => {
                        eprintln!("nexus-desktop: could not read the project's Claude settings answer: {error}");
                        if this.overlay.project_menu().is_none() || !this.claude_trust.menu_answers.contains(&id) {
                            this.claude_trust.read.remove(&id);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        });
        self.claude_trust.reading = Some((project, task));
    }

    /// The question's title and text for the New session project, if it waits for the person.
    pub(super) fn claude_trust_question(&self) -> Option<(String, String)> {
        question(
            self.claude_trust.read.get(self.claude_trust_project()?)?,
            self.code_form.agent,
        )
    }

    /// Trust or Don't trust, from the setup strip.
    pub(super) fn answer_claude_trust(&mut self, trusted: bool, cx: &mut Context<Self>) {
        let Some(project) = self.claude_trust_project().map(String::from) else {
            return;
        };
        let Some(runs) = self.runs(&project) else {
            self.refuse_read_only(cx);
            return;
        };
        if !self.claude_trust.saving.contains(&project) {
            self.save_project_trust(vec![(project, runs)], trusted, false, cx);
        }
    }

    /// The open session's project, which its trust notice is about (`trust_notice_row.rs`).
    fn trust_notice_project(&self) -> Option<String> {
        self.code_session().map(|session| session.project_id.clone())
    }

    /// A session's trust notice, with Trust project and Keep off (`trust_notice_row.rs`). It asks for the project's
    /// answer once per project, so a project trusted elsewhere shows as trusted here.
    pub(super) fn render_trust_notice(
        &self,
        ix: usize,
        agent: nexus_workbench::event::TrustAgent,
        found: &str,
        palette: crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = self.trust_notice_project();
        if let Some(project) = project.clone().filter(|id| self.claude_trust.notice_wants_read(id)) {
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.claude_trust.take_notice_read(&project) {
                        this.read_project_trust(project, cx);
                    }
                });
            });
        }
        let state = self.claude_trust.notice_answer(project.as_deref());
        let this = cx.weak_entity();
        let answerable = project.is_some();
        super::trust_notice_row::render(ix, agent, found, state, answerable, palette, move |trusted, _, cx| {
            let _ = this.update(cx, |this, cx| this.answer_trust_notice(trusted, cx));
        })
    }

    /// Trust project or Keep off, from a session's trust notice.
    fn answer_trust_notice(&mut self, trusted: bool, cx: &mut Context<Self>) {
        let Some(project) = self.trust_notice_project() else {
            return;
        };
        if self.claude_trust.saving.contains(&project) {
            return;
        }
        let Some(runs) = self.runs(&project) else {
            self.refuse_read_only(cx);
            return;
        };
        self.save_project_trust(vec![(project, runs)], trusted, false, cx);
    }

    pub(super) fn save_project_trust(
        &mut self,
        copies: Vec<(String, Runs)>,
        trusted: bool,
        from_menu: bool,
        cx: &mut Context<Self>,
    ) {
        let replies = copies
            .into_iter()
            .map(|(id, runs)| {
                self.claude_trust.saving.insert(id.clone());
                self.claude_trust.menu_reading.remove(&id);
                self.claude_trust.menu_answers.remove(&id);
                if self
                    .claude_trust
                    .reading
                    .as_ref()
                    .is_some_and(|(reading, _)| *reading == id)
                {
                    self.claude_trust.reading = None;
                }
                let reply = runs.call(
                    "wb_project_claude_trust_set",
                    json!({ "projectId": id, "trusted": trusted }),
                );
                async move { (id, trust_reply(reply).await) }
            })
            .collect::<Vec<_>>();
        cx.spawn(async move |this, cx| {
            let results = join_all(replies).await;
            this.update(cx, |this, cx| {
                let total = results.len();
                let mut errors = Vec::new();
                for (id, result) in results {
                    this.claude_trust.saving.remove(&id);
                    match result {
                        Ok(answer) => {
                            this.claude_trust.read.insert(id.clone(), answer);
                        }
                        Err(error) if from_menu => {
                            let place = this.project_trust_place(&id);
                            errors.push(
                                tr("{place} did not answer: {error}.")
                                    .replace("{place}", &place)
                                    .replace("{error}", error.trim_end_matches('.')),
                            );
                        }
                        Err(error) => errors.push(error),
                    }
                    if this.overlay.project_menu().is_some() && this.claude_trust.menu_ids.contains(&id) {
                        this.read_project_trust(id, cx);
                    }
                }
                if !errors.is_empty() {
                    if from_menu {
                        let summary = if trusted {
                            tr("Trusted {saved} of {total} copies.")
                        } else {
                            tr("Untrusted {saved} of {total} copies.")
                        };
                        errors.insert(
                            0,
                            summary
                                .replace("{saved}", &(total - errors.len()).to_string())
                                .replace("{total}", &total.to_string()),
                        );
                    }
                    this.composer.pass_note(errors.join(" "), cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn project_trust_place(&self, id: &str) -> String {
        let Some(machine) = self
            .projects
            .iter()
            .find(|project| project.id == id)
            .and_then(|project| project.machine.as_deref())
        else {
            return tr(crate::code::THIS_COMPUTER).to_string();
        };
        self.servers
            .iter()
            .find(|server| server.id == machine)
            .map(|server| server.name.clone())
            .or_else(|| {
                self.cloud_ui
                    .sessions
                    .machines()
                    .iter()
                    .find(|cloud| cloud.id == machine)
                    .map(|cloud| cloud.label(crate::machines::Room::Compact))
            })
            .unwrap_or_else(|| machine.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use nexus_workbench::claude_trust::Found;

    fn found() -> Found {
        Found {
            hooks: 3,
            allowed: 2,
            mcp_servers: 1,
            other: false,
            extras: 0,
            plugins: 0,
        }
    }

    #[test]
    fn asks_only_an_unanswered_project_with_settings_that_matter() {
        let waiting = ClaudeTrust {
            trusted: None,
            found: found(),
            ..ClaudeTrust::default()
        };
        let (title, text) = question(&waiting, SessionAgent::Claude).expect("a question");
        assert_eq!(title, "Trust this project's Claude settings?");
        assert!(
            text.contains("3 hooks, 2 pre-approved commands, 1 MCP server"),
            "{text}"
        );
        for answered in [Some(true), Some(false)] {
            let trust = ClaudeTrust {
                trusted: answered,
                found: found(),
                ..ClaudeTrust::default()
            };
            assert_eq!(question(&trust, SessionAgent::Claude), None);
        }
        assert_eq!(question(&ClaudeTrust::default(), SessionAgent::Claude), None);
        // Only the agents whose project settings are limited are asked.
        assert_eq!(question(&waiting, SessionAgent::Codex), None);
    }

    #[test]
    fn asks_opencode_about_its_own_config() {
        let waiting = ClaudeTrust {
            trusted: None,
            found: Found::default(),
            opencode: Found {
                mcp_servers: 1,
                plugins: 2,
                ..Found::default()
            },
        };
        assert_eq!(question(&waiting, SessionAgent::Claude), None);
        let (title, text) = question(&waiting, SessionAgent::Opencode).expect("a question");
        assert_eq!(title, "Trust this project's OpenCode settings?");
        assert!(text.contains("1 MCP server, 2 plugins or custom tools"), "{text}");
        assert!(text.contains("OpenCode uses only your own settings"), "{text}");
        let trusted = ClaudeTrust {
            trusted: Some(true),
            ..waiting
        };
        assert_eq!(question(&trusted, SessionAgent::Opencode), None);
    }

    #[test]
    fn trust_replies_support_older_runners() {
        let reply = |value| {
            let (send, receive) = oneshot::channel();
            send.send(value).unwrap();
            futures::executor::block_on(trust_reply(receive))
        };
        assert_eq!(reply(Err("Unknown command".into())), Err("Unknown command".into()));
        let read = reply(Ok(json!({
            "trusted": null,
            "found": { "hooks": 3, "allowed": 2, "mcpServers": 1, "other": false }
        })))
        .unwrap();
        assert!(read.asks());
        assert_eq!(read.opencode, Found::default());
    }
}
