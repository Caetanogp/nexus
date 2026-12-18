//! A bot's model pick from its chat. Shares `bots_tests.rs`'s fake Gateway and `bots_chat_tests.rs`'s chat.

use gpui_kit::TestAppContext;
use nexus_client::bots::BotEffort;
use serde_json::json;

use super::chat::opened;
use super::*;
use crate::bots::model_pick::{ModelChange, ModelMark};

const BOT: &str = "/v1/bots/bot_a";

fn model_of(f: &Fixture, cx: &mut TestAppContext) -> (String, Option<String>, Option<BotEffort>) {
    f.bots.read_with(cx, |bots, _| {
        let bot = bots.bot("bot_a").expect("listed");
        (bot.agent.clone(), bot.model.clone(), bot.effort)
    })
}

#[gpui_kit::test]
fn a_pick_shows_at_once_and_sends_only_its_fields(cx: &mut TestAppContext) {
    let f = opened(cx, vec![super::chat::card("r1", "done", "fix it")]);
    let change = ModelChange::Model {
        agent: Some("codex".into()),
        model: Some("gpt-5.5".into()),
    };
    f.bots.update(cx, |bots, cx| bots.pick_model("bot_a", change, cx));
    assert_eq!(model_of(&f, cx), ("codex".into(), Some("gpt-5.5".into()), None));
    let sent = f.gateway.sent.borrow().last().cloned().expect("a call");
    assert_eq!((sent.0, sent.1.as_str()), (Verb::Patch, BOT));
    assert_eq!(sent.2, Some(json!({"agent": "codex", "model": "gpt-5.5"})));

    let mut answered = bot("bot_a", "custom", "Alpha");
    answered["agent"] = json!("codex");
    answered["model"] = json!("gpt-5.5");
    f.gateway.answer(BOT, Ok(answered));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.picking("bot_a"), &WriteState::Idle);
        // At rest, nothing in the chat marks the change.
        assert!(bots.model_marks("bot_a").is_empty());
    });
}

#[gpui_kit::test]
fn a_refused_pick_puts_the_bot_back_and_says_why(cx: &mut TestAppContext) {
    let f = opened(cx, vec![super::chat::card("r1", "running", "fix it")]);
    let before = model_of(&f, cx);
    f.bots.update(cx, |bots, cx| {
        bots.pick_model("bot_a", ModelChange::Effort(Some(BotEffort::High)), cx)
    });
    assert_eq!(model_of(&f, cx).2, Some(BotEffort::High));
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.model_marks("bot_a").len(), 1));

    f.gateway.answer(BOT, offline());
    cx.run_until_parked();
    assert_eq!(model_of(&f, cx), before);
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.picking("bot_a"), WriteState::Failed(_)));
        assert!(bots.model_marks("bot_a").is_empty());
    });
    f.bots.update(cx, |bots, cx| bots.clear_picking("bot_a", cx));
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.picking("bot_a"), &WriteState::Idle));
}

/// A model the bot's agent cannot run: the line says so with the agent's name, not Gateway's raw error. Any other
/// refusal reads as Gateway said it.
#[gpui_kit::test]
fn a_model_the_agent_cannot_run_says_so_plainly(cx: &mut TestAppContext) {
    let refused = |code: Option<&str>| -> nexus_client::Result<serde_json::Value> {
        Err(nexus_client::error::CoreError {
            status: 400,
            message: "agent claude cannot run model gpt-6".into(),
            code: code.map(String::from),
            interval: None,
            details: None,
        }
        .into())
    };
    let f = opened(cx, vec![super::chat::card("r1", "done", "fix it")]);
    let pick = || ModelChange::Model {
        agent: None,
        model: Some("gpt-6".into()),
    };
    f.bots.update(cx, |bots, cx| bots.pick_model("bot_a", pick(), cx));
    f.gateway.answer(BOT, refused(Some("agent_model_mismatch")));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(
            bots.picking("bot_a"),
            &WriteState::Failed("Claude Code can't run gpt-6.".into())
        );
    });

    f.bots.update(cx, |bots, cx| bots.pick_model("bot_a", pick(), cx));
    f.gateway.answer(BOT, refused(None));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(
            bots.picking("bot_a"),
            &WriteState::Failed("agent claude cannot run model gpt-6".into())
        );
    });
}

/// A Gateway older than the agent change refuses the whole PATCH as an unknown field: the bot stays on its agent and
/// the line says so plainly, not as Gateway's parse error.
#[gpui_kit::test]
fn an_older_gateway_that_cannot_change_the_agent_says_so_plainly(cx: &mut TestAppContext) {
    let f = opened(cx, vec![super::chat::card("r1", "done", "fix it")]);
    let before = model_of(&f, cx);
    let change = ModelChange::Model {
        agent: Some("codex".into()),
        model: Some("gpt-6".into()),
    };
    f.bots.update(cx, |bots, cx| bots.pick_model("bot_a", change, cx));
    f.gateway.answer(
        BOT,
        Err(nexus_client::error::CoreError {
            status: 400,
            message: "a change is { name?, job?, model? }: unknown field `agent`, expected one of `name`, `job`".into(),
            code: Some("bad_request".into()),
            interval: None,
            details: None,
        }
        .into()),
    );
    cx.run_until_parked();
    assert_eq!(model_of(&f, cx), before);
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(
            bots.picking("bot_a"),
            &WriteState::Failed("Nexus can't change a bot's coding agent yet.".into())
        );
    });
}

#[gpui_kit::test]
fn a_move_with_its_reasoning_is_one_patch_and_one_refusal_undoes_both(cx: &mut TestAppContext) {
    let f = opened(cx, vec![super::chat::card("r1", "done", "fix it")]);
    let before = model_of(&f, cx);
    let sent_before = f.gateway.sent.borrow().len();
    let change = ModelChange::Both(
        Box::new(ModelChange::Model {
            agent: None,
            model: Some("sonnet".into()),
        }),
        Box::new(ModelChange::Effort(Some(BotEffort::High))),
    );
    f.bots.update(cx, |bots, cx| bots.pick_model("bot_a", change, cx));
    assert_eq!(
        model_of(&f, cx),
        (before.0.clone(), Some("sonnet".into()), Some(BotEffort::High))
    );
    let sent = f.gateway.sent.borrow();
    assert_eq!(sent.len(), sent_before + 1, "one PATCH");
    let last = sent.last().cloned().expect("a call");
    drop(sent);
    assert_eq!((last.0, last.1.as_str()), (Verb::Patch, BOT));
    assert_eq!(last.2, Some(json!({"model": "sonnet", "effort": "high"})));

    f.gateway.answer(BOT, offline());
    cx.run_until_parked();
    assert_eq!(model_of(&f, cx), before);
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.picking("bot_a"), WriteState::Failed(_)))
    });
}

#[gpui_kit::test]
fn picks_during_one_run_leave_one_mark_with_the_newest_settings(cx: &mut TestAppContext) {
    let f = opened(
        cx,
        vec![
            super::chat::card("r2", "running", "then this"),
            super::chat::card("r1", "done", "fix it"),
        ],
    );
    let model = ModelChange::Model {
        agent: None,
        model: Some("sonnet".into()),
    };
    f.bots.update(cx, |bots, cx| {
        bots.pick_model("bot_a", model, cx);
        bots.pick_model("bot_a", ModelChange::Fast(true), cx);
    });
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(
            bots.model_marks("bot_a"),
            [ModelMark {
                after: "r2".into(),
                model: Some("sonnet".into()),
                effort: None,
                fast: true,
            }]
        );
    });
}
