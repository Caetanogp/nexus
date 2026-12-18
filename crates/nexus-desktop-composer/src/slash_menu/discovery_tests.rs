use super::*;

fn context() -> Context {
    Context {
        target: Target::Project {
            project_id: "project".into(),
            agent: SessionAgent::Codex,
            via: Via::Subscription,
        },
        agent: SessionAgent::Codex,
        via: Via::Subscription,
        scope: Some("|".into()),
        project: "project".into(),
        cwd: "/project".into(),
        machine: None,
        generation: None,
        account: None,
        provider: None,
        draft: None,
        live: false,
    }
}

fn skills(name: &str) -> Result<Inventory, ()> {
    Ok(Inventory {
        skills: vec![name.into()],
        ..Inventory::default()
    })
}

fn mcp(name: &str) -> Result<Inventory, ()> {
    Ok(Inventory {
        mcp: vec![name.into()],
        ..Inventory::default()
    })
}

const H: Source = Source::Harness;
const M: Source = Source::Mcp;

#[test]
fn late_answers_cannot_fill_a_replaced_context() {
    let a = context();
    let mut b = a.clone();
    b.cwd = "/worktree".into();
    b.generation = Some("runtime-2".into());
    let mut state = Discovery::default();

    let first = state.begin(a.clone(), H);
    assert!(!state.needs_read(&a, H));
    assert!(state.needs_read(&b, H));
    state.finish(first, H, Some(&b), skills("old"));
    assert!(state.inventory(Some(&a), H).is_none());
    let second = state.begin(b.clone(), H);
    state.finish(first, H, Some(&b), skills("old"));
    assert!(state.inventory(Some(&b), H).is_none());
    state.finish(second, H, Some(&b), skills("current"));
    assert_eq!(state.inventory(Some(&b), H).expect("answer").skills, ["current"]);
    assert!(state.inventory(Some(&a), H).is_none());

    // Back to `a`: nothing of `b` shows while `a` is read again.
    let third = state.begin(a.clone(), H);
    assert!(state.inventory(Some(&a), H).is_none());
    state.finish(second, H, Some(&a), skills("late"));
    assert!(state.inventory(Some(&a), H).is_none());
    state.finish(third, H, Some(&a), skills("a"));
    assert_eq!(state.inventory(Some(&a), H).expect("answer").skills, ["a"]);
}

#[test]
fn one_read_serves_every_slash_until_it_is_stale_and_then_refreshes_behind_the_kept_answer() {
    let a = context();
    let start = Instant::now();
    let mut state = Discovery::default();

    let first = state.begin_at(a.clone(), H, start);
    // A pending read is never started twice, however many times "/" is typed.
    assert!(!state.needs_read_at(&a, H, start + FRESH * 2));
    state.finish(first, H, Some(&a), skills("fixture"));
    assert!(!state.needs_read_at(&a, H, start + FRESH / 2));
    assert!(state.needs_read_at(&a, H, start + FRESH));

    let second = state.begin_at(a.clone(), H, start + FRESH);
    assert_eq!(state.inventory(Some(&a), H).expect("kept").skills, ["fixture"]);
    assert!(
        !state.first_read(Some(&a), H),
        "a refresh behind a kept answer holds no place"
    );
    state.finish(second, H, Some(&a), skills("added"));
    assert_eq!(state.inventory(Some(&a), H).expect("fresh").skills, ["added"]);
}

#[test]
fn a_failed_read_keeps_the_last_answer_says_so_and_waits_before_trying_again() {
    let a = context();
    let start = Instant::now();
    let mut state = Discovery::default();

    let first = state.begin_at(a.clone(), H, start);
    state.finish(first, H, Some(&a), skills("fixture"));
    let second = state.begin_at(a.clone(), H, start + FRESH);
    state.finish(second, H, Some(&a), Err(()));
    assert_eq!(state.inventory(Some(&a), H).expect("kept").skills, ["fixture"]);
    assert_eq!(state.states(Some(&a)), [(H, SourceState::Failed)]);
    assert!(!state.needs_read_at(&a, H, start + FRESH + FRESH / 2));
    assert!(state.needs_read_at(&a, H, start + FRESH * 2));

    // The next read clears the failure once it answers.
    let third = state.begin_at(a.clone(), H, start + FRESH * 2);
    assert_eq!(state.states(Some(&a)), [(H, SourceState::Loading)]);
    state.finish(third, H, Some(&a), skills("back"));
    assert!(state.states(Some(&a)).is_empty());
}

#[test]
fn each_source_lands_freshens_and_fails_on_its_own() {
    let a = context();
    let start = Instant::now();
    let mut state = Discovery::default();

    let slow = state.begin_at(a.clone(), H, start);
    let fast = state.begin_at(a.clone(), M, start);
    assert!(state.first_read(Some(&a), H) && state.first_read(Some(&a), M));
    assert_eq!(
        state.states(Some(&a)),
        [(H, SourceState::Loading), (M, SourceState::Loading)]
    );

    // The fast source lands first; the slow one still loads, and neither answer covers the other.
    state.finish(fast, M, Some(&a), mcp("mcp__s__p"));
    assert_eq!(state.inventory(Some(&a), M).expect("mcp").mcp, ["mcp__s__p"]);
    assert!(state.inventory(Some(&a), H).is_none());
    assert_eq!(state.states(Some(&a)), [(H, SourceState::Loading)]);
    // A serial belongs to its source: the MCP read's serial cannot finish the harness read.
    state.finish(fast, H, Some(&a), skills("wrong"));
    assert!(state.inventory(Some(&a), H).is_none());

    state.finish(slow, H, Some(&a), Err(()));
    assert_eq!(state.states(Some(&a)), [(H, SourceState::Failed)]);
    assert_eq!(state.inventory(Some(&a), M).expect("mcp kept").mcp, ["mcp__s__p"]);

    // Freshness is per source too.
    let later = state.begin_at(a.clone(), M, start + FRESH);
    assert!(state.needs_read_at(&a, H, start + FRESH));
    assert!(!state.needs_read_at(&a, M, start + FRESH));
    state.finish(later, M, Some(&a), mcp("mcp__s__q"));
    assert_eq!(state.inventory(Some(&a), M).expect("mcp").mcp, ["mcp__s__q"]);
}

#[test]
fn a_context_switch_drops_every_source_and_their_late_answers() {
    let a = context();
    let mut b = a.clone();
    b.target = Target::Session {
        thread_id: "other-session".into(),
    };
    let mut state = Discovery::default();
    let h = state.begin(a.clone(), H);
    let m = state.begin(a.clone(), M);
    state.finish(m, M, Some(&a), mcp("mcp__a__kept"));

    let other = state.begin(b.clone(), M);
    assert!(state.inventory(Some(&b), M).is_none());
    assert!(state.inventory(Some(&a), M).is_none());
    assert!(
        state.states(Some(&a)).is_empty(),
        "nothing is said about a replaced context"
    );
    // `a`'s harness read lands late, now that `b` shows: nothing of it reaches `b`.
    state.finish(h, H, Some(&b), skills("from-a"));
    assert!(state.inventory(Some(&b), H).is_none());
    assert_eq!(state.states(Some(&b)), [(M, SourceState::Loading)]);
    state.finish(other, M, Some(&b), mcp("mcp__b__own"));
    assert_eq!(state.inventory(Some(&b), M).expect("b").mcp, ["mcp__b__own"]);
}

#[test]
fn settings_changes_drop_everything() {
    let a = context();
    let mut state = Discovery::default();
    let first = state.begin(a.clone(), H);
    state.finish(first, H, Some(&a), skills("fixture"));
    state.invalidate();
    assert!(state.inventory(Some(&a), H).is_none());
    assert!(state.needs_read(&a, H));
}
