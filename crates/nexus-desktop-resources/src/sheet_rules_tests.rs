use std::collections::HashSet;

use nexus_resources::breakdown::{Breakdown, Group, Item, Metric, Part, Usage};
use nexus_resources::disk::WorktreeSize;

use super::*;

fn usage(rss_mb: u32, cpu: f32) -> Usage {
    Usage {
        procs: 1,
        cpu,
        rss_mb,
        ..Usage::default()
    }
}

#[test]
fn the_sheet_width_stays_between_its_narrowest_and_the_room_the_list_needs() {
    // A 1200 px page: the sheet goes up to 880, leaving the list 320.
    assert_eq!(sheet_max_width(1200.), 880.);
    assert_eq!(sheet_width(600.4, 1200.), 600.);
    assert_eq!(sheet_width(100., 1200.), SHEET_MIN_W);
    assert_eq!(sheet_width(2000., 1200.), 880.);
    assert_eq!(sheet_width(f32::NAN, 1200.), SHEET_DEFAULT_W);
    // A page too narrow for both keeps the narrowest sheet.
    assert_eq!(sheet_width(500., 500.), SHEET_MIN_W);
}

#[test]
fn a_drag_puts_the_left_edge_under_the_pointer_and_keys_step_it() {
    // The page's right edge at 1400, the page 1200 wide: the pointer at 800 makes the sheet 600.
    assert_eq!(sheet_width_at(800., 1400., 1200.), 600.);
    assert_eq!(sheet_width_at(100., 1400., 1200.), 880.);
    assert_eq!(sheet_key_width(480., 1200., "left"), Some(496.));
    assert_eq!(sheet_key_width(480., 1200., "right"), Some(464.));
    assert_eq!(sheet_key_width(SHEET_MIN_W, 1200., "right"), Some(SHEET_MIN_W));
    assert_eq!(sheet_key_width(480., 1200., "up"), None);
}

#[test]
fn a_ticking_number_reads_as_its_usage_would() {
    for metric in [Metric::Memory, Metric::Cpu, Metric::DiskIo] {
        let usage = Usage {
            read_mb_s: 0.7,
            write_mb_s: 0.5,
            ..usage(620, 340.)
        };
        assert_eq!(
            number_words(usage.value(metric), metric),
            value_words(&usage, metric),
            "{metric:?}"
        );
    }
    assert_eq!(number_words(-3., Metric::Memory), number_words(0., Metric::Memory));
}

fn item(label: &str, pid: u32, usage: Usage) -> Item {
    Item {
        label: label.into(),
        pid,
        session: None,
        nexus: false,
        programs: vec![(label.into(), 1)],
        age_s: 8040,
        usage,
    }
}

fn breakdown() -> Breakdown {
    Breakdown {
        session: "s".into(),
        total: usage(900, 350.),
        groups: vec![
            Group {
                part: Part::Harness,
                usage: usage(600, 30.),
                items: vec![item("claude", 1, usage(600, 30.))],
            },
            Group {
                part: Part::Builds,
                usage: usage(300, 320.),
                items: vec![item("cargo check", 2, usage(300, 320.))],
            },
        ],
    }
}

#[test]
fn the_largest_group_opens_and_a_toggle_flips_it() {
    let breakdown = breakdown();
    let none = HashSet::new();
    let memory = breakdown.opens(Metric::Memory);
    let cpu = breakdown.opens(Metric::Cpu);
    assert_eq!(open_parts(memory, &none), HashSet::from([Part::Harness]));
    assert_eq!(open_parts(cpu, &none), HashSet::from([Part::Builds]));
    let toggled = HashSet::from([Part::Builds]);
    assert_eq!(open_parts(cpu, &toggled), HashSet::new());
    assert_eq!(
        open_parts(memory, &toggled),
        HashSet::from([Part::Harness, Part::Builds])
    );
}

#[test]
fn values_read_in_each_metrics_words() {
    let busy = Usage {
        procs: 1,
        cpu: 340.,
        rss_mb: 620,
        read_mb_s: 1.0,
        write_mb_s: 0.25,
    };
    assert_eq!(value_words(&busy, Metric::Memory), "620 MB");
    assert_eq!(value_words(&busy, Metric::Cpu), "3.4 cores");
    assert_eq!(value_words(&busy, Metric::DiskIo), "1.2 MB/s");
    assert_eq!(cores(100.), "1 core");
    assert_eq!(cores(2.), "0 cores");
    assert_eq!(total_caption(SheetMetric::Cpu, 16), "of 16, now");
}

#[test]
fn groups_and_items_say_what_they_are() {
    let claude = item("claude", 48211, usage(620, 1.));
    assert_eq!(group_note(Part::Harness, std::slice::from_ref(&claude)), "claude");
    assert_eq!(item_note(&claude), "pid 48211 · since 2h 14m");
    let mut build = item(
        "cargo nextest run",
        7,
        Usage {
            procs: 9,
            ..usage(1, 1.)
        },
    );
    build.programs = vec![("rustc".into(), 7), ("ld".into(), 1), ("cargo".into(), 1)];
    build.age_s = 240;
    assert_eq!(item_note(&build), "rustc ×7, ld, cargo · since 4 min");
    let mut helper = item("nexus --mcp", 9, usage(38, 0.));
    helper.nexus = true;
    assert_eq!(item_note(&helper), "Nexus helper");
    assert_eq!(age(45), "45s");
    assert_eq!(age(3 * 86_400), "3d");
}

#[test]
fn the_disk_splits_by_kind_largest_first() {
    let size = WorktreeSize {
        build: 4_000,
        dependencies: 800,
        source: 0,
        output: Vec::new(),
    };
    let parts = disk_parts(&size);
    assert_eq!(
        parts.iter().map(|part| part.label).collect::<Vec<_>>(),
        vec!["Build output", "Dependencies"]
    );
}

#[test]
fn the_sparkline_buckets_and_scales() {
    assert_eq!(spark(&[1., 2., 4., 2.], 2), vec![0.5, 1.0]);
    assert_eq!(spark(&[0., 0.], 4), vec![0., 0.]);
    assert!(spark(&[], 4).is_empty());
}

#[test]
fn arrows_step_through_the_shown_sessions() {
    let shown = vec!["a".to_string(), "b".to_string(), "c".to_string()];
    assert_eq!(step(&shown, "b", 1).as_deref(), Some("c"));
    assert_eq!(step(&shown, "a", -1), None);
    assert_eq!(step(&shown, "gone", 1), None);
}
