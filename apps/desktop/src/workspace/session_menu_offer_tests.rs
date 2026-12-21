use core::prelude::v1::test;

use super::{MenuPlace, cloud_stand_in, offer};

fn unread(thread_known: bool) -> MenuPlace {
    MenuPlace::Cloud {
        read: false,
        thread_known,
    }
}

#[test]
fn a_session_on_this_computer_or_a_server_keeps_every_row() {
    for place in [MenuPlace::Here, MenuPlace::Server] {
        for in_title in [false, true] {
            let rows = offer(place, in_title);
            assert!(rows.open_editor && rows.keep_awake && rows.change && rows.read);
            assert!(!rows.open && !rows.copy_id);
        }
    }
}

#[test]
fn a_server_session_opens_in_an_editor_over_ssh() {
    for in_title in [false, true] {
        assert!(offer(MenuPlace::Server, in_title).open_editor);
    }
}

#[test]
fn a_cloud_session_never_offers_this_computers_editor_or_its_sleep() {
    for place in [
        MenuPlace::Cloud {
            read: true,
            thread_known: true,
        },
        unread(true),
        unread(false),
    ] {
        for in_title in [false, true] {
            let rows = offer(place, in_title);
            assert!(
                !rows.open_editor,
                "{place:?}: no editor can reach a cloud machine's changing address"
            );
            assert!(!rows.keep_awake, "{place:?}: Keep awake holds this computer");
            assert!(rows.copy_id, "{place:?}: its Gateway id can be copied");
        }
    }
}

#[test]
fn a_read_cloud_session_keeps_the_rest_of_the_menu() {
    let rows = offer(
        MenuPlace::Cloud {
            read: true,
            thread_known: false,
        },
        false,
    );
    assert!(rows.read && rows.change);
    assert!(!rows.open, "a read row opens on a click");
}

#[test]
fn an_unread_cloud_session_offers_what_works_without_its_machine() {
    let rows = offer(unread(false), false);
    assert!(rows.open, "the stand-in row offers Open");
    assert!(!rows.read, "nothing that needs the session as its machine reports it");
    assert!(!rows.change, "Rename and Pin need the machine's own session id");
    assert!(offer(unread(true), false).change, "known, they wake the machine");
    assert!(!offer(unread(true), true).open, "from the top bar it is open already");
}

#[test]
fn a_stand_in_carries_gateway_s_id_title_and_machine() {
    let machine = crate::machines::CloudView {
        id: "cm_1".into(),
        info: crate::cloud::CloudInfo {
            provider: "nexus".into(),
            size: "small".into(),
            vcpu: None,
            memory_gb: None,
            state: crate::cloud::CloudState::Sleeping,
            error: None,
            sleeping_since: None,
            session_id: Some("cs_1".into()),
            title: Some("Fix login redirect".into()),
            queued_until: None,
            stop_reason: None,
            repo: None,
            thread_id: None,
        },
        status: nexus_remote::machine::Status::Connecting { attempt: 1 },
        progress: None,
        read: false,
    };
    let session = cloud_stand_in("cs_1", &machine, "Fix login redirect").expect("a summary that parses");
    assert_eq!(session.id, "cs_1");
    assert_eq!(session.title, "Fix login redirect");
    assert_eq!(session.machine.as_deref(), Some("cm_1"));
    assert!(!session.archived && !session.pinned && session.branch.is_none());
    assert!(session.parent.is_none() && !session.has_worktree);
}

#[test]
fn a_custom_session_menu_keeps_local_changes_and_omits_engine_actions() {
    for in_title in [false, true] {
        let custom = offer(MenuPlace::Custom, in_title);
        let builtin = offer(MenuPlace::Here, in_title);
        assert!(custom.change && custom.read);
        assert!(builtin.engine_actions && builtin.open_editor && builtin.keep_awake);
        assert!(!custom.engine_actions && !custom.open_editor && !custom.keep_awake);
    }
}
