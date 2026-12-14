use serde_json::json;

use super::{ASK, Choice, Computer, choice, computers, picked_label};

fn computer(id: &str, name: &str) -> Computer {
    Computer {
        computer_id: id.into(),
        name: name.into(),
        enabled: true,
    }
}

#[test]
fn the_list_keeps_the_computers_that_are_on_by_name_once_each() {
    let list = json!({"computers": [
        {"computerId": "b", "name": "studio", "enabled": true},
        {"computerId": "a", "name": "Laptop"},
        {"computerId": "c", "name": "old", "enabled": false},
        {"computerId": "b", "name": "studio", "enabled": true},
        {"name": "no id"},
        {"computerId": "", "name": "empty id"},
    ]});
    assert_eq!(computers(&list), [computer("a", "Laptop"), computer("b", "studio")]);
    assert!(
        computers(&json!({})).is_empty(),
        "an answer with no list is no computer"
    );
}

#[test]
fn one_computer_is_the_one_and_several_take_the_saved_pick_while_it_is_listed() {
    assert_eq!(choice(Vec::new(), Some("a")), Choice::None);
    assert_eq!(
        choice(vec![computer("a", "Laptop")], None),
        Choice::Only(computer("a", "Laptop"))
    );
    let two = vec![computer("a", "Laptop"), computer("b", "studio")];
    assert_eq!(
        choice(two.clone(), Some("b")),
        Choice::Pick {
            computers: two.clone(),
            picked: Some("b".into())
        }
    );
    assert_eq!(
        choice(two.clone(), Some("gone")),
        Choice::Pick {
            computers: two.clone(),
            picked: None
        },
        "a saved computer that is gone reads as no pick"
    );
    assert_eq!(picked_label(&two, Some("b")), "studio");
    assert_eq!(picked_label(&two, None), ASK);
}
