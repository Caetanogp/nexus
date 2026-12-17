use super::RunPlace;

fn places() -> [RunPlace; 4] {
    [
        RunPlace::ThisComputer,
        RunPlace::Cloud,
        RunPlace::Server {
            id: "s1".into(),
            name: "build-box".into(),
        },
        RunPlace::Running {
            machine: "cm_1".into(),
            session: "Report the hostname".into(),
        },
    ]
}

/// With its name dropped, the icon alone tells the place.
#[test]
fn no_two_places_share_an_icon() {
    let icons = places().map(|place| format!("{:?}", place.icon()));
    for (ix, icon) in icons.iter().enumerate() {
        assert!(!icons[..ix].contains(icon), "{icon} stands for two places");
    }
}

#[test]
fn the_hover_says_the_place_in_full() {
    let [_, _, server, running] = places();
    assert_eq!(server.full_name(), "Runs on: build-box");
    assert_eq!(running.full_name(), "Shares the cloud machine of “Report the hostname”");
}

/// A server that left the list, or a machine whose session has no title yet, is still not this computer.
#[test]
fn a_place_with_no_name_is_not_this_computer() {
    let here = RunPlace::ThisComputer;
    for place in [
        RunPlace::Server {
            id: "gone".into(),
            name: String::new(),
        },
        RunPlace::Running {
            machine: "cm_1".into(),
            session: String::new(),
        },
    ] {
        assert!(!place.name().is_empty());
        assert_ne!(place.name(), here.name());
        assert_ne!(format!("{:?}", place.icon()), format!("{:?}", here.icon()));
    }
}
