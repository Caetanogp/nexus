use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use std::time::Duration;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use nexus_resources::disk::WorktreeSize;

fn listed(dir: &Path) -> Listed {
    Listed {
        path: dir.to_string_lossy().into_owned(),
        branch: Some(format!(
            "nexus/{}",
            dir.file_name().map(|name| name.to_string_lossy()).unwrap_or_default()
        )),
        thread_id: None,
        title: None,
        archived: false,
        updated_at: None,
        // Live: can_go answers without git.
        live: true,
        missing: false,
    }
}

fn until_finished(scan: &Entity<DiskScan>, cx: &mut TestAppContext) {
    for _ in 0..100 {
        cx.run_until_parked();
        if scan.read_with(cx, |scan, _| scan.progress().finished_at().is_some()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the scan never finished");
}

#[gpui_kit::test]
async fn measures_each_worktree_in_the_background_and_caches_it(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("nexus-disk-scan-{}", std::process::id()));
    let dir = root.join("w");
    std::fs::create_dir_all(dir.join("target")).expect("dir");
    std::fs::write(dir.join("target/out"), vec![1u8; 64 * 1024]).expect("file");
    let listed = listed(&dir);
    let scan = cx.new(|_| DiskScan::new());
    let roots = Roots {
        worktrees: Some(root.clone()),
        data: vec![root.clone()],
        ..Roots::default()
    };
    scan.update(cx, |scan, cx| scan.scan(vec![listed.clone()], roots.clone(), cx));
    scan.read_with(cx, |scan, _| {
        assert!(scan.rows()[0].size.is_none(), "measuring");
        let progress = scan.progress();
        assert_eq!((progress.measured, progress.listed), (0, 1));
        assert_eq!(progress.phase, ScanPhase::Measuring);
    });
    until_finished(&scan, cx);
    scan.read_with(cx, |scan, _| {
        let row = &scan.rows()[0];
        assert!(row.size.as_ref().is_some_and(|size| size.build >= 64 * 1024));
        assert_eq!(row.can_go, Some(cleanup::CanGo::InUse));
        assert!(scan.folders().data.is_some_and(|bytes| bytes >= 64 * 1024));
        assert!(scan.folders().free.is_some());
        let progress = scan.progress();
        assert_eq!((progress.measured, progress.checked), (1, 1));
    });
    // Opened again: the size shows at once, from the cache, and nothing is left to measure.
    let again = cx.new(|_| DiskScan::new());
    again.update(cx, |scan, cx| scan.scan(vec![listed.clone()], roots, cx));
    again.read_with(cx, |scan, _| {
        assert!(scan.rows()[0].size.is_some());
        assert!(scan.progress().fresh);
    });
    again.update(cx, |scan, _| scan.forget_sizes());
    assert!(sizes().get(&dir).is_none(), "Measure again forgets the listed sizes");
    again.update(cx, |scan, cx| scan.drop_rows(std::slice::from_ref(&listed.path), cx));
    again.read_with(cx, |scan, _| assert!(scan.rows().is_empty()));
    let _ = std::fs::remove_dir_all(&root);
}

fn row(path: &str, thread: Option<&str>, source: Option<u64>) -> WorktreeRow {
    WorktreeRow {
        listed: Listed {
            thread_id: thread.map(str::to_string),
            archived: true,
            live: false,
            ..listed(Path::new(path))
        },
        size: source.map(|source| WorktreeSize {
            source,
            ..WorktreeSize::default()
        }),
        can_go: source.map(|_| CanGo::Pushed),
        output_changed: None,
        review: false,
    }
}

#[test]
fn the_drawn_numbers_follow_each_change_and_rows_are_found_by_session() {
    let mut scan = DiskScan::new();
    scan.set(
        vec![row("/w/a", Some("t_a"), Some(2)), row("/w/b", Some("t_b"), None)],
        Folders::default(),
    );
    let first = scan.revision();
    assert_eq!(scan.breakdown().total(), 2);
    assert_eq!(scan.safe().archived.paths, ["/w/a"]);
    assert_eq!(scan.safe().pending, 1);
    assert_eq!(
        scan.row_for_session("t_b").map(|row| row.listed.path.as_str()),
        Some("/w/b")
    );
    assert!(scan.row_for_session("t_none").is_none());
    let order: Vec<&str> = scan.sorted().iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(order, ["/w/a", "/w/b"]);
    scan.land(
        "/w/b",
        (
            WorktreeSize {
                source: 5,
                ..WorktreeSize::default()
            },
            None,
        ),
        CanGo::Pushed,
    );
    assert_ne!(scan.revision(), first, "a landed row is a new revision");
    assert_eq!(scan.breakdown().total(), 7);
    assert_eq!(scan.safe().archived.paths, ["/w/a", "/w/b"]);
    assert_eq!(scan.safe().pending, 0);
    let order: Vec<&str> = scan.sorted().iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(order, ["/w/a", "/w/b"], "held while measuring");
    assert!(scan.sorted()[1].1.size.is_some(), "the drawn copy has the new size");
    scan.finish(Instant::now());
    let order: Vec<&str> = scan.sorted().iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(order, ["/w/b", "/w/a"]);
}

#[gpui_kit::test]
async fn worktrees_are_measured_before_the_folders(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("nexus-disk-scan-order-{}", std::process::id()));
    let dirs: Vec<PathBuf> = (0..5).map(|ix| root.join(format!("w{ix}"))).collect();
    for dir in &dirs {
        std::fs::create_dir_all(dir).expect("dir");
        std::fs::write(dir.join("file"), b"x").expect("file");
    }
    let scan = cx.new(|_| DiskScan::new());
    let events = Rc::new(RefCell::new(Vec::new()));
    let _watch = cx.update(|cx| {
        let events = events.clone();
        cx.subscribe(&scan, move |_, event: &DiskScanEvent, _| {
            events.borrow_mut().push(event.clone())
        })
    });
    let roots = Roots {
        worktrees: Some(root.clone()),
        data: vec![root.clone()],
        ..Roots::default()
    };
    scan.update(cx, |scan, cx| {
        scan.scan(dirs.iter().map(|dir| listed(dir)).collect(), roots, cx)
    });
    until_finished(&scan, cx);
    let events = events.borrow();
    assert_eq!(events.len(), dirs.len() + 1, "{events:?}");
    assert_eq!(events.last(), Some(&DiskScanEvent::Folders), "the folders come last");
    let _ = std::fs::remove_dir_all(&root);
}
