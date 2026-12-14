use super::*;
use crate::{Coordinator, Disabled};

const STABLE: &str = "0.11.4";
const BETA: &str = "0.12.0-beta.1";

const ALL: Keys<'static> = Keys {
    own: Some("own"),
    stable: Some("stable"),
    beta: Some("beta"),
};

#[test]
fn the_choice_is_stored_by_name() {
    for choice in [ChannelChoice::Stable, ChannelChoice::Beta] {
        assert_eq!(ChannelChoice::parse(choice.name()), Some(choice));
    }
    for other in ["", "internal", "Beta", " beta"] {
        assert_eq!(ChannelChoice::parse(other), None, "{other:?}");
    }
}

/// Stable reads stable only. Beta reads the beta and stable. Without a choice, a stable build follows stable, and a
/// beta build follows the beta.
#[test]
fn each_choice_reads_its_feeds() {
    use Channel::{Beta, Stable};
    for (chosen, installed, feeds) in [
        (None, STABLE, &[Stable][..]),
        (None, BETA, &[Beta, Stable][..]),
        (Some(ChannelChoice::Beta), STABLE, &[Beta, Stable][..]),
        (Some(ChannelChoice::Beta), BETA, &[Beta, Stable][..]),
        (Some(ChannelChoice::Stable), STABLE, &[Stable][..]),
        (Some(ChannelChoice::Stable), BETA, &[Stable][..]),
    ] {
        let channel = ChannelChoice::of(chosen, installed).channel();
        assert_eq!(channel.feeds(), feeds, "{chosen:?} on {installed}");
    }
}

/// A beta tester keeps the beta after a stable release passes their build: a beta build saves the choice
/// it follows.
#[test]
fn a_beta_build_keeps_the_beta_once_chosen() {
    assert_eq!(ChannelChoice::to_keep(None, BETA), Some(ChannelChoice::Beta));
    assert_eq!(ChannelChoice::to_keep(Some(ChannelChoice::Stable), BETA), None);
    assert_eq!(ChannelChoice::to_keep(Some(ChannelChoice::Beta), BETA), None);
    assert_eq!(ChannelChoice::to_keep(None, STABLE), None);
}

#[test]
fn the_menu_names_each_choice() {
    assert_eq!(ChannelChoice::Stable.label(), "Stable");
    assert_eq!(ChannelChoice::Beta.label(), "Beta");
}

/// Under the menu: when the choice takes effect and what the beta trades, on every build. A beta build on
/// stable also says when it moves to stable.
#[test]
fn the_lines_say_when_it_applies_what_beta_trades_and_when_a_beta_moves_to_stable() {
    const APPLIES: &str = "This computer switches channel at Nexus's next update check.";
    const TRADE: &str = "Beta gets new features first and updates more often, with more risk of bugs.";
    for (choice, installed) in [
        (ChannelChoice::Stable, STABLE),
        (ChannelChoice::Beta, STABLE),
        (ChannelChoice::Beta, BETA),
    ] {
        assert_eq!(choice.lines(installed), [APPLIES, TRADE], "{choice:?} on {installed}");
    }
    assert_eq!(
        ChannelChoice::Stable.lines(BETA),
        [
            APPLIES,
            TRADE,
            "You move to stable at the next stable release newer than 0.12.0-beta.1."
        ]
    );
}

/// Each feed is checked with its own channel's keys, whatever the person chose: no key checks another channel's feed.
#[test]
fn each_feed_is_checked_with_its_own_keys() {
    use Channel::{Beta, Stable};
    let (own, stable, beta) = (Some("own"), Some("stable"), Some("beta"));
    let keys = |own, stable, beta| Keys { own, stable, beta };
    // A stable build carries the stable keys as its own, for the stable feed.
    assert_eq!(keys(own, None, beta).of(Stable, Some(Stable)), own);
    assert_eq!(ALL.of(Stable, Some(Stable)), stable);
    // It checks the beta feed with the beta keys only, and skips it in a build without them.
    assert_eq!(ALL.of(Beta, Some(Stable)), beta);
    assert_eq!(keys(own, stable, None).of(Beta, Some(Stable)), None);
    assert_eq!(keys(own, stable, Some(" ")).of(Beta, Some(Stable)), None);
    // A beta build checks its feed with the beta keys and stable with the stable keys only.
    assert_eq!(ALL.of(Beta, Some(Beta)), beta);
    assert_eq!(keys(own, stable, None).of(Beta, Some(Beta)), own);
    assert_eq!(ALL.of(Stable, Some(Beta)), stable);
    assert_eq!(keys(own, None, beta).of(Stable, Some(Beta)), None);
    assert_eq!(keys(own, Some(" "), beta).of(Stable, Some(Beta)), None);
    assert_eq!(ALL.of(Stable, None), None);
}

/// Settings shows the choice to everyone, staff included, on a build that can check both feeds.
#[test]
fn settings_offers_the_choice_where_it_applies() {
    let snapshot = |installed: &str| Coordinator::new(installed.into(), None, 0).snapshot;
    assert_eq!(
        ChannelChoice::offered(&snapshot(STABLE), None, ALL),
        Some(ChannelChoice::Stable)
    );
    assert_eq!(
        ChannelChoice::offered(&snapshot(STABLE), Some(ChannelChoice::Beta), ALL),
        Some(ChannelChoice::Beta)
    );
    assert_eq!(
        ChannelChoice::offered(&snapshot(BETA), None, ALL),
        Some(ChannelChoice::Beta)
    );
    assert_eq!(
        ChannelChoice::offered(&snapshot(BETA), Some(ChannelChoice::Stable), ALL),
        Some(ChannelChoice::Stable)
    );
    // A build that cannot check the beta feed, or a beta build that cannot check stable, offers nothing.
    let no_beta = Keys { beta: None, ..ALL };
    assert_eq!(ChannelChoice::offered(&snapshot(STABLE), None, no_beta), None);
    let no_stable = Keys { stable: None, ..ALL };
    assert_eq!(ChannelChoice::offered(&snapshot(BETA), None, no_stable), None);
    // An updater that is off has nothing to choose.
    let managed = Coordinator::new(STABLE.into(), Some(Disabled::Managed), 0).snapshot;
    assert_eq!(ChannelChoice::offered(&managed, None, ALL), None);
}
