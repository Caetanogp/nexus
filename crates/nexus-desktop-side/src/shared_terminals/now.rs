//! How one command is doing now, for a row outside the Commands pane: a transcript's "Left running" row follows the
//! command it names. The list is read while its session is on screen, whether or not the pane is open.
use super::list::{self, Tone};
use super::*;

/// A command's state, as a row outside the pane says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandState {
    /// It runs; its age as the pane writes it ("4m").
    Running {
        age: Option<String>,
    },
    /// The person or the agent asked it to stop. `shimmers` once the wait passed `motion::HOLD_OFF`.
    Stopping {
        shimmers: bool,
    },
    Stopped,
    Exited(u32),
    /// It ended, and no exit code says how.
    Ended,
}

/// A command as a row outside the pane shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandNow {
    /// Its own name, or the first line of its command.
    pub title: String,
    pub state: CommandState,
    /// When its state last changed, while that is recent enough to show as motion.
    pub since: Option<Instant>,
    /// Whether Stop works on it.
    pub stops: bool,
}

impl SharedTerminals {
    /// Command `id` as it is now. None when the list has no such command, when it is private, or when Nexus cannot
    /// tell how it ended: the row then makes no claim.
    pub fn command_now(&self, id: &str) -> Option<CommandNow> {
        let entry = self.entries.iter().find(|entry| entry.id == id && !entry.private)?;
        let since = self.changed.get(id).copied();
        let state = match (list::tone(entry), entry.exit_code) {
            (Tone::Running, _) => CommandState::Running {
                age: list::age(entry.created_at, view::now_ms()),
            },
            (Tone::Stopping, _) => CommandState::Stopping {
                shimmers: rows::held_off(since, Instant::now()),
            },
            (Tone::Ended, _) if entry.status == "interrupted" => CommandState::Stopped,
            (Tone::Done | Tone::Failed, Some(code)) => CommandState::Exited(code),
            (Tone::Ended | Tone::Failed, _) => CommandState::Ended,
            _ => return None,
        };
        Some(CommandNow {
            title: list::label(&entry.name, &entry.command)
                .unwrap_or_else(|| list::first_line(&entry.command).0.to_string()),
            stops: !self.read_only && entry.attached() && matches!(state, CommandState::Running { .. }),
            state,
            since,
        })
    }

    /// Stop command `id`, as its row's Stop in the pane does.
    pub fn stop_command(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.command_now(id).is_some_and(|now| now.stops) {
            self.perform("stop", json!({"id": id}), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn entry(value: Value) -> Entry {
        let mut base = json!({"id":"one","name":"npm run dev","command":"npm run dev\n--open","cwd":"/work",
            "status":"running","private":false,"exitCode":null,"owner":"agent"});
        for (key, value) in value.as_object().unwrap() {
            base[key] = value.clone();
        }
        serde_json::from_value(base).unwrap()
    }

    #[gpui_kit::test]
    fn a_row_outside_the_pane_says_how_its_command_is_doing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (runner, _) = crate::code_run::test_runner(dir.path().into(), "https://gateway|org");
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let calls = asked.clone();
        runner.fixture_terminal(move |_, op, args, _| {
            calls.lock().unwrap().push((op, args["id"].clone()));
            futures::channel::oneshot::channel().1
        });
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
                crate::palette::ThemeChoice::Light,
                WindowAppearance::Light,
            )))
        });
        let (view, cx) =
            cx.add_window_view(|window, cx| SharedTerminals::new(Rc::new(runner), "session".into(), window, cx));
        let now = |value: Value, cx: &mut VisualTestContext| {
            view.update(cx, |view, _| {
                view.entries = vec![entry(value)];
                view.command_now("one")
            })
        };
        let running = now(json!({}), cx).expect("a running command");
        assert_eq!(running.title, "npm run dev", "the command's first line");
        assert_eq!(running.state, CommandState::Running { age: None });
        assert!(running.stops);
        let restored = now(json!({"restored": true}), cx).unwrap();
        assert!(!restored.stops, "nothing to stop behind a recovered row");

        let state = |value: Value, cx: &mut VisualTestContext| now(value, cx).map(|now| now.state);
        assert_eq!(
            state(json!({"stopRequested": true}), cx),
            Some(CommandState::Stopping { shimmers: true })
        );
        assert_eq!(
            state(json!({"status": "interrupted", "exitCode": 1}), cx),
            Some(CommandState::Stopped),
            "a stop's exit code is not a failure"
        );
        assert_eq!(
            state(json!({"status": "completed", "exitCode": 0}), cx),
            Some(CommandState::Exited(0))
        );
        assert_eq!(
            state(json!({"status": "failed", "exitCode": 101}), cx),
            Some(CommandState::Exited(101))
        );
        assert_eq!(state(json!({"status": "completed"}), cx), Some(CommandState::Ended));
        assert_eq!(state(json!({"status": "unknown"}), cx), None, "no claim");
        assert_eq!(state(json!({"private": true}), cx), None);
        assert_eq!(view.read_with(cx, |view, _| view.command_now("other")), None);

        view.update(cx, |view, cx| {
            view.entries = vec![entry(json!({"status": "completed", "exitCode": 0}))];
            view.stop_command("one", cx);
            view.entries = vec![entry(json!({}))];
            view.stop_command("one", cx);
        });
        let stops: Vec<_> = asked
            .lock()
            .unwrap()
            .iter()
            .filter(|(op, _)| op == "stop")
            .cloned()
            .collect();
        assert_eq!(stops, [("stop".to_string(), json!("one"))], "only the running one");
        view.update(cx, |view, cx| view.retire(cx));
    }
}
