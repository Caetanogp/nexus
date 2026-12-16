use std::time::{Duration, Instant};

use nexus_client::bot_sessions::{RunCard, read_card};
use nexus_client::bots::{Bot, BotOwnerKind, BotPays, BotRunsOn};
use serde_json::json;

use super::{AGAIN, Asks, waits};

fn card(status: &str) -> RunCard {
    read_card(&json!({ "id": "brun_1", "botId": "bot_a", "status": status, "queuedAt": "2026-12-10T12:00:00Z", "sessions": [] })).expect("a card")
}

#[test]
fn only_a_run_the_persons_plan_pays_waits_for_this_app() {
    let bot = Bot {
        owner_kind: BotOwnerKind::Person,
        pays: Some(BotPays::Plan),
        ..Bot::default()
    };
    let queued = [card("queued")];
    assert!(waits(&bot, &queued));
    assert!(!waits(&bot, &[card("queued"), card("running")]), "its turn comes after");
    assert!(!waits(&bot, &[card("done")]));
    for other in [
        Bot {
            pays: Some(BotPays::Credits),
            ..bot.clone()
        },
        Bot {
            owner_kind: BotOwnerKind::Company,
            ..bot.clone()
        },
        // This computer's own runs start another way.
        Bot {
            runs_on: BotRunsOn::Unknown,
            ..bot.clone()
        },
        Bot {
            paused: true,
            ..bot.clone()
        },
    ] {
        assert!(!waits(&other, &queued), "{other:?}");
    }
}

#[test]
fn the_chat_does_not_ask_at_each_change() {
    let (mut asks, start) = (Asks::default(), Instant::now());
    assert!(asks.due(start));
    assert!(!asks.due(start + Duration::from_secs(1)));
    assert!(asks.due(start + AGAIN));
}
