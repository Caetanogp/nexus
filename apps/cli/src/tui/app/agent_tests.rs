use super::*;
use crate::{style::Style, tui::view::Theme};

#[test]
fn always_allow_for_remember_does_not_allow_commands_or_other_tools() {
    let mut app = App::new(
        Theme::new(Style::new(false), None),
        "nexus/auto".into(),
        None,
        Vec::new(),
    );
    let tool = |name: &str| Ask::Tool {
        name: name.into(),
        input: "{}".into(),
    };
    let command = || Ask::Run {
        command: "cargo test".into(),
    };

    assert_eq!(app.ask(tool("remember")), None);
    assert_eq!(
        app.approval_key(&Key::Char('a')),
        Some(Command::Decide(Decision::Always))
    );
    assert_eq!(app.ask(tool("remember")), Some(Command::Decide(Decision::Allow)));
    assert_eq!(app.ask(command()), None);
    assert_eq!(
        app.approval_key(&Key::Char('a')),
        Some(Command::Decide(Decision::Always))
    );
    assert_eq!(app.ask(command()), Some(Command::Decide(Decision::Allow)));
    assert_eq!(app.ask(tool("forget")), None);
}

#[test]
fn terminal_approval_levels_apply_to_memory_writes_and_clear_always() {
    let mut app = App::new(
        Theme::new(Style::new(false), None),
        "nexus/auto".into(),
        None,
        Vec::new(),
    );
    app.switch_mode();
    let remember = || Ask::Tool {
        name: "remember".into(),
        input: "{}".into(),
    };
    let approvals = |app: &mut App, level: &str| {
        for key in format!("/approvals {level}").chars() {
            app.key(Key::Char(key), 80, 0);
        }
        app.key(Key::Enter, 80, 0);
        assert_eq!(app.approvals(), level);
    };
    approvals(&mut app, "auto-edit");
    assert_eq!(app.ask(remember()), None);
    assert_eq!(
        app.approval_key(&Key::Char('a')),
        Some(Command::Decide(Decision::Always))
    );
    assert!(app.always_tools.contains("remember"));

    approvals(&mut app, "ask");
    assert_eq!(app.ask(remember()), None);
    app.approval_key(&Key::Esc);

    approvals(&mut app, "auto");
    assert_eq!(app.ask(remember()), Some(Command::Decide(Decision::Allow)));
}
