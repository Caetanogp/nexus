use super::*;
use core::prelude::v1::test;

#[test]
fn a_never_answered_copy_offers_trust() {
    assert_eq!(trust_row(false, [None]), Some(TrustRow::Trust));
    assert_eq!(trust_row(false, [Some(true), None]), Some(TrustRow::Trust));
}

#[test]
fn a_dont_trust_copy_offers_trust() {
    assert_eq!(trust_row(false, [Some(false)]), Some(TrustRow::Trust));
    assert_eq!(trust_row(false, [Some(false), Some(true)]), Some(TrustRow::Trust));
}

#[test]
fn only_trusted_copies_offer_untrust() {
    assert_eq!(trust_row(false, [Some(true)]), Some(TrustRow::Untrust));
    assert_eq!(trust_row(false, [Some(true), Some(true)]), Some(TrustRow::Untrust));
}

#[test]
fn no_answer_hides_the_row() {
    assert_eq!(trust_row(false, []), None);
}

#[test]
fn a_running_write_shows_saving_whatever_was_read() {
    assert_eq!(trust_row(true, []), Some(TrustRow::Saving));
    assert_eq!(trust_row(true, [None]), Some(TrustRow::Saving));
    assert_eq!(trust_row(true, [Some(true)]), Some(TrustRow::Saving));
}

#[test]
fn each_row_writes_the_opposite_of_what_it_fixes() {
    assert_eq!(TrustRow::Trust.writes(), Some(true));
    assert_eq!(TrustRow::Untrust.writes(), Some(false));
    assert_eq!(TrustRow::Saving.writes(), None);
    assert_eq!(TrustRow::Trust.label(), "Trust project");
    assert_eq!(TrustRow::Untrust.label(), "Untrust project");
    assert_eq!(TrustRow::Saving.label(), "Saving…");
}
