//! Linked sessions in the sidebar: a session a lead started sits under that lead, on an indented line, as the Nexus
//! app's `SessionList` draws `session-tree.ts`'s rows. The order rule is `nexus_workbench::session_tree`; this file
//! only applies it to a project's listed sessions and nests the drawn rows.

use std::collections::{HashMap, HashSet};
use std::iter::Peekable;
use std::sync::{LazyLock, RwLock};

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::ThreadStatus;
use nexus_workbench::session_tree::{Link, session_tree};

use nexus_desktop_sessions::code::CodeSession;
use nexus_desktop_ui::palette::Palette;

/// The subsessions the person moved to the top level with "Detach to top level" (canon `session_row` menu, nav.yaml).
/// Only the row moves: the session keeps its parent in the core, so it still reports to it, a stop of its parent still
/// stops it, and its top bar still names it. Kept in the app's settings (`paths::detached_sessions`), so a detached row
/// stays at the top after a restart. Changed only by [`detach`].
static DETACHED: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(|| {
    RwLock::new(if cfg!(test) {
        HashSet::new()
    } else {
        nexus_desktop_services::paths::detached_sessions()
    })
});

/// Whether the person detached session `id` to the top level.
pub fn detached(id: &str) -> bool {
    match DETACHED.read() {
        Ok(set) => set.contains(id),
        Err(error) => {
            eprintln!("nexus-desktop-gpui: the detached subsessions could not be read: {error}");
            false
        }
    }
}

/// "Detach to top level": session `id`'s row leaves its parent's for the top of its project, now and after a restart.
pub fn detach(id: &str) {
    match DETACHED.write() {
        Ok(mut set) => {
            if set.insert(id.to_string()) && !cfg!(test) {
                nexus_desktop_services::paths::save_detached_session(id);
            }
        }
        Err(error) => eprintln!("nexus-desktop-gpui: could not detach the subsession: {error}"),
    }
}

/// The session the sidebar nests `session`'s row under: the one that started it, unless the person detached it.
pub fn listed_parent(session: &CodeSession) -> Option<&str> {
    listed_parent_with(session, detached)
}

fn listed_parent_with(session: &CodeSession, detached: impl Fn(&str) -> bool) -> Option<&str> {
    session.parent.as_deref().filter(|_| !detached(&session.id))
}

/// Whether "Detach to top level" is offered for `session`: a subsession still nested under its parent (canon: "Only on
/// a child session"). An archived one is in no tree.
pub fn detach_offered(session: &CodeSession) -> bool {
    !session.archived && listed_parent(session).is_some()
}

/// `sessions` with each linked one after its parent, and its depth. A parent left out of `sessions` (a search, a
/// snooze) leaves its children at the top level, as does a detached child ([`detach`]).
pub fn tree<'a>(sessions: &[&'a CodeSession]) -> Vec<(&'a CodeSession, usize)> {
    tree_with(sessions, detached)
}

fn tree_with<'a>(sessions: &[&'a CodeSession], detached: impl Fn(&str) -> bool) -> Vec<(&'a CodeSession, usize)> {
    let links: HashMap<&str, Link> = sessions
        .iter()
        .map(|session| {
            let link = Link {
                parent: listed_parent_with(session, &detached),
                project: &session.project_id,
                archived: session.archived,
            };
            (session.id.as_str(), link)
        })
        .collect();
    let by_id: HashMap<&str, &CodeSession> = sessions.iter().map(|session| (session.id.as_str(), *session)).collect();
    let ids: Vec<&str> = sessions.iter().map(|session| session.id.as_str()).collect();
    session_tree(&ids, &links)
        .into_iter()
        .filter_map(|row| by_id.get(row.id).map(|session| (*session, row.depth)))
        .collect()
}

pub const HANDOFF_CAPTION_HEIGHT: f32 = 16.;

pub fn row_height(session: &CodeSession) -> f32 {
    if session.handoff_from.is_some() {
        crate::rows::ROW + HANDOFF_CAPTION_HEIGHT
    } else {
        crate::rows::ROW
    }
}

/// The line under a session that another one handed its work to: "from a Claude session".
pub fn handoff_line(session: &CodeSession) -> Option<String> {
    let from = session.handoff_from.as_ref()?;
    Some(format!(
        "from a {} session",
        nexus_desktop_agents::ui(from.agent).short_name()
    ))
}

/// For each row of `rows` (ids in tree order, with their depths), its family: the top-level session it hangs under
/// (itself at the top level) and the family's last row. A session dropped on a family lands before its top or after
/// its last row, never inside it (`session_drag.rs`).
pub fn families<'a>(rows: &[(&'a str, usize)]) -> Vec<(&'a str, &'a str)> {
    let mut families = Vec::with_capacity(rows.len());
    let mut start = 0;
    while start < rows.len() {
        let end = rows[start + 1..]
            .iter()
            .position(|(_, depth)| *depth == 0)
            .map_or(rows.len(), |next| start + 1 + next);
        let (top, last) = (rows[start].0, rows[end - 1].0);
        families.extend(std::iter::repeat_n((top, last), end - start));
        start = end;
    }
    families
}

/// What a parent's row says about the subsessions under it (board P2's "⌄ Refactor checkout totals ? 3").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Family {
    /// Its subsessions listed under it, one level down: every one not archived and not put aside, finished or not.
    pub children: usize,
    /// A subsession anywhere under it (a child, a grandchild…) waits on the person: an approval or a question.
    pub needs_you_below: bool,
}

/// Whether `session` waits on the person for an approval or a question: what rolls up to its parents' rows.
pub fn waits_on_person(session: &CodeSession) -> bool {
    session.activity.status == ThreadStatus::Approval
}

/// For each row of a tree (its depth, in tree order, and whether it waits on the person), what its row says of the
/// rows under it: how many are its own children, and whether any of them or theirs waits on the person.
pub fn family_summaries(rows: &[(usize, bool)]) -> Vec<Family> {
    let mut summaries = vec![Family::default(); rows.len()];
    // The rows above the current one that it sits under, nearest last.
    let mut above: Vec<usize> = Vec::new();
    for (at, (depth, waits)) in rows.iter().enumerate() {
        while above.last().is_some_and(|parent| rows[*parent].0 >= *depth) {
            above.pop();
        }
        if let Some(parent) = above.last() {
            summaries[*parent].children += 1;
        }
        if *waits {
            for parent in &above {
                summaries[*parent].needs_you_below = true;
            }
        }
        above.push(at);
    }
    summaries
}

/// For each row of a tree (its depth, in tree order, and whether the person folded it), whether it is drawn: nothing
/// under a folded row is, however deep. The folded row itself stays.
pub fn unfolded(rows: &[(usize, bool)]) -> Vec<bool> {
    let mut hidden_under: Option<usize> = None;
    rows.iter()
        .map(|(depth, folded)| {
            if let Some(top) = hidden_under {
                if *depth > top {
                    return false;
                }
                hidden_under = None;
            }
            if *folded {
                hidden_under = Some(*depth);
            }
            true
        })
        .collect()
}

/// `tree` as the sidebar draws it: without the rows under a parent the person folded (`folded`, by session id; a row
/// with no children never folds), and beside each row what it says of its subsessions. The summaries are taken before
/// the fold, so a folded parent still counts its children and still shows a grandchild that waits on the person.
pub fn drawn<'a>(
    tree: &[(&'a CodeSession, usize)],
    folded: &HashSet<String>,
) -> (Vec<(&'a CodeSession, usize)>, Vec<Family>) {
    let summaries = family_summaries(
        &tree
            .iter()
            .map(|(session, depth)| (*depth, waits_on_person(session)))
            .collect::<Vec<_>>(),
    );
    let shown = unfolded(
        &tree
            .iter()
            .zip(&summaries)
            .map(|((session, depth), family)| (*depth, family.children > 0 && folded.contains(&session.id)))
            .collect::<Vec<_>>(),
    );
    tree.iter()
        .zip(summaries)
        .zip(shown)
        .filter(|(_, shown)| *shown)
        .map(|((row, family), _)| (*row, family))
        .unzip()
}

/// For each row of a tree (its id and depth, in tree order), how far it is in sight while parents fold
/// (`Sidebar::parent_unfolded`): the product of how far each parent above it is unfolded. A row under no moving fold
/// is 1; the sidebar scales its height by this, so a project or a section around a folding parent shrinks with it.
pub fn openness(rows: &[(&str, usize)], unfolded: impl Fn(&str) -> f32) -> Vec<f32> {
    // The rows above the current one that it sits under, nearest last, each with how far the rows under it show.
    let mut above: Vec<(usize, f32)> = Vec::new();
    rows.iter()
        .map(|(id, depth)| {
            while above.last().is_some_and(|(at, _)| at >= depth) {
                above.pop();
            }
            let open = above.last().map_or(1., |(_, under)| *under);
            above.push((*depth, open * unfolded(id)));
            open
        })
        .collect()
}

/// What [`nest`] needs of a drawn row: its own height, and how far its subsessions are unfolded (1 at rest open).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nested {
    pub height: f32,
    pub unfolded: f32,
}

/// Rows drawn in tree order, each with its depth, as nested lists: a row's children hang under it behind a thin line
/// (`.wb-linked-threads`). A parent's children fold as one box: its height and opacity follow how far they are
/// unfolded, so the rows slide under the parent's row and the line shortens with them.
pub fn nest(rows: Vec<(AnyElement, usize, Nested)>, palette: Palette) -> Vec<AnyElement> {
    level(&mut rows.into_iter().peekable(), 0, palette)
        .into_iter()
        .map(|(row, _)| row)
        .collect()
}

/// The rows of one level, each with the height it takes now, its children included.
fn level(
    rows: &mut Peekable<impl Iterator<Item = (AnyElement, usize, Nested)>>,
    depth: usize,
    palette: Palette,
) -> Vec<(AnyElement, f32)> {
    let mut drawn = Vec::new();
    while let Some((row, _, nested)) = rows.next_if(|(_, at, _)| *at >= depth) {
        let next = rows.peek().map(|(_, at, _)| *at).filter(|at| *at > depth);
        drawn.push(match next {
            Some(next) => {
                let (children, heights): (Vec<AnyElement>, Vec<f32>) = level(rows, next, palette).into_iter().unzip();
                let full: f32 = heights.iter().sum();
                let shown = full * nested.unfolded;
                let block = v_flex()
                    .child(row)
                    .child(linked(children, full, nested.unfolded, palette))
                    .into_any_element();
                (block, nested.height + shown)
            }
            None => (row, nested.height),
        });
    }
    drawn
}

/// A level of linked sessions: the Nexus app's 13px in, 8px padding and its edge line, less the 4px this sidebar's
/// rows sit further left. Each child joins the line with a short tick at its row's middle, so the eye follows who
/// started whom. While it folds (`unfolded` under 1) it is `full` times `unfolded` high, clipped and faded.
fn linked(children: Vec<AnyElement>, full: f32, unfolded: f32, palette: Palette) -> impl IntoElement {
    v_flex()
        .ml(px(9.))
        .pl(px(8.))
        .border_l_1()
        .border_color(palette.border)
        .when(unfolded < 1., |level| {
            level
                .flex_none()
                .h(px(full * unfolded))
                .opacity(unfolded)
                .overflow_hidden()
        })
        .children(children.into_iter().map(|child| {
            div()
                .relative()
                .child(
                    div()
                        .absolute()
                        .left(px(-8.))
                        .top(px(crate::rows::ROW / 2.))
                        .w(px(6.))
                        .h(px(1.))
                        .bg(palette.border),
                )
                .child(child)
        }))
}

#[cfg(test)]
mod tests {
    use super::{families, tree};
    use nexus_desktop_sessions::code::CodeSession;

    #[test]
    fn each_row_knows_the_top_and_the_last_row_of_its_family() {
        let rows = [("other", 0), ("lead", 0), ("child", 1), ("grandchild", 2), ("last", 0)];
        assert_eq!(
            families(&rows),
            [
                ("other", "other"),
                ("lead", "grandchild"),
                ("lead", "grandchild"),
                ("lead", "grandchild"),
                ("last", "last"),
            ]
        );
        assert!(families(&[]).is_empty());
    }

    fn session(id: &str, parent: Option<&str>) -> CodeSession {
        let mut thread: nexus_workbench::event::ThreadSummary = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": "p", "title": id, "agent": "claude", "model": null, "permissionMode": "default",
            "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
            "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false,
        }))
        .expect("thread");
        thread.parent_thread_id = parent.map(str::to_string);
        CodeSession::of(thread)
    }

    #[test]
    fn a_linked_session_follows_its_lead_one_level_in() {
        let sessions = [
            session("child", Some("lead")),
            session("other", None),
            session("lead", None),
            session("grandchild", Some("child")),
        ];
        let listed: Vec<&CodeSession> = sessions.iter().collect();
        let rows: Vec<(&str, usize)> = tree(&listed)
            .into_iter()
            .map(|(session, depth)| (session.id.as_str(), depth))
            .collect();
        assert_eq!(rows, [("other", 0), ("lead", 0), ("child", 1), ("grandchild", 2)]);
    }

    #[test]
    fn a_handed_off_session_says_which_agent_it_came_from() {
        let mut next = session("next", None);
        assert_eq!(super::handoff_line(&next), None);
        next.handoff_from = Some(nexus_workbench::event::HandoffFrom {
            thread_id: "old".into(),
            title: "Fix login".into(),
            agent: nexus_workbench::event::SessionAgent::Claude,
        });
        assert_eq!(super::handoff_line(&next).as_deref(), Some("from a Claude session"));
    }

    #[test]
    fn a_parent_counts_its_own_children_and_any_wait_below_it_rolls_up() {
        // lead > (child > grandchild), sibling; then a lone session.
        let rows = [(0, false), (1, false), (2, true), (1, false), (0, false)];
        let summaries = super::family_summaries(&rows);
        let shape: Vec<(usize, bool)> = summaries
            .iter()
            .map(|family| (family.children, family.needs_you_below))
            .collect();
        assert_eq!(shape, [(2, true), (1, true), (0, false), (0, false), (0, false)]);
        // A wait on the row itself is its own mark, not a roll-up.
        assert!(!super::family_summaries(&[(0, true)])[0].needs_you_below);
        assert!(super::family_summaries(&[]).is_empty());
    }

    #[test]
    fn a_folded_row_hides_every_row_under_it_and_nothing_after_it() {
        let rows = [
            (0, true),
            (1, false),
            (2, false),
            (0, false),
            (1, true),
            (2, false),
            (1, false),
        ];
        assert_eq!(super::unfolded(&rows), [true, false, false, true, true, false, true]);
    }

    #[test]
    fn a_folding_parent_scales_every_row_under_it_and_nothing_after_it() {
        // lead (half folded) > (child (half folded) > grandchild), sibling; then a lone session.
        let rows = [
            ("lead", 0),
            ("child", 1),
            ("grandchild", 2),
            ("sibling", 1),
            ("alone", 0),
        ];
        let unfolded = |id: &str| match id {
            "lead" | "child" => 0.5,
            _ => 1.,
        };
        assert_eq!(super::openness(&rows, unfolded), [1., 0.5, 0.25, 0.5, 1.]);
        // At rest every row is whole.
        assert_eq!(super::openness(&rows, |_| 1.), [1.; 5]);
        assert!(super::openness(&[], |_| 0.).is_empty());
    }

    #[gpui_kit::test]
    fn a_folding_level_takes_the_height_the_sidebar_counts_for_it(cx: &mut gpui_kit::TestAppContext) {
        // The block `nest` draws is as tall as the rows `openness` counts, so a project around it fits it.
        cx.update(|_| {
            use gpui_kit::IntoElement as _;
            let rows = [("lead", 0), ("child", 1), ("grandchild", 2), ("sibling", 1)];
            let unfolded = |id: &str| if id == "lead" { 0.4 } else { 1. };
            let heights = [32., 48., 32., 32.];
            let counted: f32 = super::openness(&rows, unfolded)
                .iter()
                .zip(heights)
                .map(|(open, height)| open * height)
                .sum();
            let drawn = super::level(
                &mut rows
                    .iter()
                    .zip(heights)
                    .map(|((id, depth), height)| {
                        let nested = super::Nested {
                            height,
                            unfolded: unfolded(id),
                        };
                        (gpui_kit::div().into_any_element(), *depth, nested)
                    })
                    .peekable(),
                0,
                nexus_desktop_ui::palette::Palette::for_choice(
                    nexus_desktop_ui::palette::ThemeChoice::Dark,
                    gpui_kit::WindowAppearance::Dark,
                ),
            );
            assert_eq!(drawn.len(), 1);
            assert!((drawn[0].1 - counted).abs() < 1e-4, "{} != {counted}", drawn[0].1);
            assert!((counted - (32. + 0.4 * 112.)).abs() < 1e-4);
        });
    }

    #[test]
    fn a_folded_parent_still_counts_and_still_shows_a_grandchild_that_waits() {
        let mut sessions = [
            session("lead", None),
            session("child", Some("lead")),
            session("grandchild", Some("child")),
            session("alone", None),
        ];
        sessions[2].activity.status = nexus_workbench::event::ThreadStatus::Approval;
        let listed: Vec<&CodeSession> = sessions.iter().collect();
        let rows = tree(&listed);
        // Folding a session with no children changes nothing.
        let folded = std::collections::HashSet::from(["lead".to_string(), "alone".to_string()]);
        let (shown, summaries) = super::drawn(&rows, &folded);
        let ids: Vec<&str> = shown.iter().map(|(session, _)| session.id.as_str()).collect();
        assert_eq!(ids, ["lead", "alone"]);
        assert_eq!(
            summaries,
            [
                super::Family {
                    children: 1,
                    needs_you_below: true
                },
                super::Family::default(),
            ]
        );
        let (open, _) = super::drawn(&rows, &std::collections::HashSet::new());
        assert_eq!(open.len(), 4);
    }

    #[test]
    fn a_detached_child_sits_at_the_top_with_its_own_children_under_it() {
        let sessions = [
            session("lead", None),
            session("child", Some("lead")),
            session("grandchild", Some("child")),
            session("sibling", Some("lead")),
        ];
        let listed: Vec<&CodeSession> = sessions.iter().collect();
        let rows: Vec<(&str, usize)> = super::tree_with(&listed, |id| id == "child")
            .into_iter()
            .map(|(session, depth)| (session.id.as_str(), depth))
            .collect();
        assert_eq!(rows, [("lead", 0), ("sibling", 1), ("child", 0), ("grandchild", 1)]);
        // The core link stays: only the row moved.
        assert_eq!(sessions[1].parent.as_deref(), Some("lead"));
        assert_eq!(super::listed_parent_with(&sessions[1], |id| id == "child"), None);
        assert_eq!(
            super::listed_parent_with(&sessions[2], |id| id == "child"),
            Some("child")
        );
    }

    #[test]
    fn detach_is_offered_only_on_a_child_still_under_its_parent() {
        let child = session("offered-child", Some("lead"));
        assert!(super::detach_offered(&child));
        assert!(!super::detach_offered(&session("offered-top", None)));
        let mut archived = session("offered-archived", Some("lead"));
        archived.archived = true;
        assert!(!super::detach_offered(&archived));
        super::detach("offered-child");
        assert!(super::detached("offered-child"));
        assert!(!super::detach_offered(&child));
    }

    #[test]
    fn a_child_without_its_listed_lead_stays_at_the_top() {
        let sessions = [session("child", Some("lead"))];
        let listed: Vec<&CodeSession> = sessions.iter().collect();
        assert_eq!(
            tree(&listed).into_iter().map(|(_, depth)| depth).collect::<Vec<_>>(),
            [0]
        );
    }
}
