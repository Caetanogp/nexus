use nexus_client::bots::{Bot, BotKind, BotOwnerKind, BotPauseReason, BotRunStatus};

use super::*;

fn bot(owner_kind: BotOwnerKind) -> Bot {
    Bot {
        id: "bot_a".into(),
        name: "Solve warnings".into(),
        owner_kind,
        ..Default::default()
    }
}

fn rows(groups: &[Vec<Item>]) -> Vec<Vec<Row>> {
    groups
        .iter()
        .map(|group| group.iter().map(|item| item.row).collect())
        .collect()
}

#[test]
fn the_persons_own_bot_offers_rename_and_pause_then_delete() {
    let mine = bot(BotOwnerKind::Person);
    assert_eq!(
        rows(&offer(&mine, false, false)),
        [vec![Row::Rename, Row::Pause], vec![Row::Delete]]
    );
    // The head keeps Pause as its own button.
    assert_eq!(rows(&offer(&mine, false, true)), [vec![Row::Rename], vec![Row::Delete]]);
}

#[test]
fn a_company_bot_changes_only_for_an_owner_or_admin() {
    let company = bot(BotOwnerKind::Company);
    assert!(can_change(&company, true));
    assert!(!can_change(&company, false));
    assert_eq!(rows(&offer(&company, false, false)), [vec![Row::Open]]);
    assert!(
        offer(&company, false, true).is_empty(),
        "no menu in the head for a member"
    );
    assert_eq!(
        rows(&offer(&company, true, false)),
        [vec![Row::Rename, Row::Pause], vec![Row::Delete]]
    );
    assert!(!can_change(&bot(BotOwnerKind::Unknown), true));
}

#[test]
fn nexus_can_be_paused_but_not_renamed_or_deleted() {
    let nexus = Bot {
        kind: BotKind::Nexus,
        ..bot(BotOwnerKind::Person)
    };
    assert_eq!(rows(&offer(&nexus, false, false)), [vec![Row::Pause]]);
    assert!(offer(&nexus, false, true).is_empty());
}

#[test]
fn resume_is_dimmed_with_its_reason_when_only_the_system_lifts_the_pause() {
    let paused = |reason| Bot {
        paused: true,
        paused_reason: Some(reason),
        ..bot(BotOwnerKind::Person)
    };
    let resume = |bot: &Bot| offer(bot, false, false)[0][1];
    assert_eq!(resume(&paused(BotPauseReason::Owner)), Item::on(Row::Resume));
    assert_eq!(
        resume(&paused(BotPauseReason::Quota)).blocked,
        Some("It used its runs for this hour. It resumes by itself.")
    );
    assert!(resume_blocked(BotPauseReason::Admin).is_none());
    assert!(resume_blocked(BotPauseReason::KillSwitch).is_some());
    assert!(resume_blocked(BotPauseReason::OwnerLeft).is_some());
    assert!(resume_blocked(BotPauseReason::SourceRemoved).is_some());
}

#[test]
fn a_rename_sends_a_trimmed_new_name_and_drops_an_empty_or_same_one() {
    assert_eq!(new_name("  Fix CI  ", "Solve warnings").as_deref(), Some("Fix CI"));
    assert_eq!(new_name("   ", "Solve warnings"), None);
    assert_eq!(new_name(" Solve warnings ", "Solve warnings"), None);
    let long = "a".repeat(NAME_MAX + 5);
    assert_eq!(new_name(&long, "x").map(|name| name.chars().count()), Some(NAME_MAX));
}

#[test]
fn the_confirm_says_truthfully_what_happens_to_a_run() {
    let mine = bot(BotOwnerKind::Person);
    assert_eq!(confirm_title(&mine.name), "Delete \u{201c}Solve warnings\u{201d}?");
    assert_eq!(
        confirm_text(&mine, None, None),
        "Its schedules and triggers stop. You can no longer open its chat, runs or memory. This can\u{2019}t be undone."
    );
    assert_eq!(
        confirm_text(&mine, Some(BotRunStatus::Done), None),
        confirm_text(&mine, None, None)
    );
    assert!(
        confirm_text(&mine, Some(BotRunStatus::Running), None).contains("the run in progress goes on until it ends")
    );
    assert!(confirm_text(&mine, Some(BotRunStatus::Queued), None).contains("its queued run won\u{2019}t start"));

    let company = bot(BotOwnerKind::Company);
    assert_eq!(
        confirm_text(&company, None, Some("Acme")),
        "Everyone in Acme loses this bot. Its schedules and triggers stop, and nobody can open its chat, runs or \
         memory. This can\u{2019}t be undone."
    );
    let running = confirm_text(&company, Some(BotRunStatus::Running), None);
    assert!(running.starts_with("Everyone in your organization loses this bot."));
    assert!(running.contains("goes on until it ends. Nobody can open"));
}
