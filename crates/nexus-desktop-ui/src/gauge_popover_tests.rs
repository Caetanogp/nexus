use super::{BodyKind, Mark, Payer, body_for, mark_for};

#[test]
fn the_mark_is_the_payers() {
    assert_eq!(mark_for(Payer::Plan { logins: 0 }), Mark::Ring);
    assert_eq!(mark_for(Payer::Budget), Mark::Wallet);
    // A profile's own sign-in pays as a key does: nothing reports its usage.
    assert_eq!(mark_for(Payer::Key), Mark::Key);
    assert_eq!(mark_for(Payer::Profile), Mark::Key);
    assert_eq!(mark_for(Payer::Server), Mark::Server);
    assert_eq!(mark_for(Payer::Checking), Mark::Spinner);
}

#[test]
fn the_body_follows_the_payer_and_its_logins() {
    assert_eq!(body_for(Payer::Plan { logins: 2 }), BodyKind::Rows);
    // One login, or none read yet: that plan's limits, or why there are none.
    assert_eq!(body_for(Payer::Plan { logins: 1 }), BodyKind::Limits);
    assert_eq!(body_for(Payer::Plan { logins: 0 }), BodyKind::Limits);
    assert_eq!(body_for(Payer::Budget), BodyKind::Budget);
    assert_eq!(body_for(Payer::Server), BodyKind::Key);
    assert_eq!(body_for(Payer::Profile), BodyKind::None);
}
