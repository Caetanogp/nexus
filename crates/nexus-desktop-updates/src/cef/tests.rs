use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// A temp folder with CEF files in it.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nexus-cef-list-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("locales")).unwrap();
        std::fs::write(dir.join("libcef.so"), "cef").unwrap();
        std::fs::write(dir.join("locales/en-US.pak"), "en").unwrap();
        Folder(dir)
    }

    fn list(&self) -> String {
        list(&self.0, "156.0.15", &["locales/en-US.pak", "libcef.so"]).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_list_names_its_cef_and_checks_each_file() {
    let folder = Folder::new();
    let text = folder.list();
    let files = Files::parse(&text).expect("list");
    assert!(files.id().starts_with("156.0.15+"));
    assert_eq!(files.id().len(), "156.0.15+".len() + 64);
    assert_eq!(files.paths().collect::<Vec<_>>(), ["libcef.so", "locales/en-US.pak"]);
    assert_eq!(files.verify(&folder.0), Ok(()));
    // The same version from other files has another id.
    std::fs::write(folder.0.join("libcef.so"), "patched").unwrap();
    assert_ne!(Files::parse(&folder.list()).unwrap().id(), files.id());
    assert_eq!(
        files.verify(&folder.0),
        Err("libcef.so does not match the CEF list.".into())
    );
    // With libcef.so restored, a missing file is the first error. The OS's own text follows the path.
    std::fs::write(folder.0.join("libcef.so"), "cef").unwrap();
    std::fs::remove_file(folder.0.join("locales/en-US.pak")).unwrap();
    let error = files.verify(&folder.0).expect_err("missing");
    assert!(error.starts_with("Couldn't read locales/en-US.pak: "), "{error}");
}

/// An installed folder with its CEF list, and a thin package beside it: the app and the same list, no CEF files.
fn installed_and_thin() -> (Folder, Folder) {
    let installed = Folder::new();
    std::fs::write(installed.0.join(FILE), installed.list()).unwrap();
    let thin = Folder::new();
    std::fs::write(thin.0.join(FILE), installed.list()).unwrap();
    std::fs::remove_file(thin.0.join("libcef.so")).unwrap();
    std::fs::remove_dir_all(thin.0.join("locales")).unwrap();
    std::fs::write(thin.0.join("app"), "new app").unwrap();
    (installed, thin)
}

#[test]
fn a_thin_package_gets_the_installed_cef_when_it_matches() {
    let (installed, thin) = installed_and_thin();
    assert_eq!(graft(&installed.0, &thin.0), Ok(()));
    assert_eq!(std::fs::read_to_string(thin.0.join("libcef.so")).unwrap(), "cef");
    assert_eq!(std::fs::read_to_string(thin.0.join("locales/en-US.pak")).unwrap(), "en");
    assert_eq!(std::fs::read_to_string(thin.0.join("app")).unwrap(), "new app");
}

#[test]
fn a_thin_package_for_another_cef_is_refused() {
    let (installed, thin) = installed_and_thin();
    std::fs::write(installed.0.join("libcef.so"), "another cef").unwrap();
    std::fs::write(installed.0.join(FILE), installed.list()).unwrap();
    let error = graft(&installed.0, &thin.0).expect_err("another CEF");
    assert!(error.starts_with("The update needs CEF 156.0.15+"), "{error}");
    assert!(!thin.0.join("libcef.so").exists());
    // Without a list on either side, there is nothing to match.
    std::fs::remove_file(installed.0.join(FILE)).unwrap();
    assert_eq!(graft(&installed.0, &thin.0), Err("This copy has no CEF list.".into()));
    std::fs::remove_file(thin.0.join(FILE)).unwrap();
    assert_eq!(graft(&installed.0, &thin.0), Err("The update has no CEF list.".into()));
}

/// The running install's list still names the CEF, but a file of it changed on disk: the graft fails on its hash.
#[test]
fn a_damaged_installed_cef_file_fails_the_graft() {
    let (installed, thin) = installed_and_thin();
    std::fs::write(installed.0.join("locales/en-US.pak"), "damaged").unwrap();
    assert_eq!(
        graft(&installed.0, &thin.0),
        Err("locales/en-US.pak does not match the CEF list.".into())
    );
    let (installed, thin) = installed_and_thin();
    std::fs::remove_file(installed.0.join("libcef.so")).unwrap();
    assert!(
        graft(&installed.0, &thin.0)
            .expect_err("missing")
            .starts_with("Couldn't copy libcef.so: ")
    );
}

#[test]
fn a_thin_package_that_already_has_a_cef_file_is_refused() {
    let (installed, thin) = installed_and_thin();
    std::fs::write(thin.0.join("libcef.so"), "bundled").unwrap();
    assert_eq!(
        graft(&installed.0, &thin.0),
        Err("The update already has libcef.so.".into())
    );
}

#[test]
fn a_list_is_read_from_its_folder_when_there_is_one() {
    let folder = Folder::new();
    assert_eq!(Files::read(&folder.0), Ok(None));
    let text = folder.list();
    std::fs::write(folder.0.join(FILE), &text).unwrap();
    assert_eq!(Files::read(&folder.0), Ok(Some(Files::parse(&text).unwrap())));
    std::fs::write(folder.0.join(FILE), "nonsense").unwrap();
    assert!(Files::read(&folder.0).is_err());
}

#[test]
fn a_list_that_does_not_match_its_id_or_leaves_the_folder_is_refused() {
    let folder = Folder::new();
    let text = folder.list();
    let (id, lines) = text.split_once('\n').unwrap();
    // An edited line no longer matches the id.
    let edited = format!("{id}\n{}", lines.replace("libcef.so", "libcef.sx"));
    assert_eq!(Files::parse(&edited), Err("The CEF list does not match its id.".into()));
    // Lines that match their id but leave the folder, repeat or are out of order.
    let hash = "0".repeat(64);
    for lines in [
        format!("{hash}  ../libcef.so\n"),
        format!("{hash}  /etc/passwd\n"),
        format!("{hash}  a\\b\n"),
        format!("{hash}  a//b\n"),
        format!("{hash}  ./a\n"),
        format!("{hash}  b\n{hash}  a\n"),
        format!("{hash}  a\n{hash}  a\n"),
        format!("{}  a\n", "0".repeat(63)),
        "a\n".to_string(),
        String::new(),
    ] {
        let id = hex(&Sha256::digest(lines.as_bytes()));
        assert!(Files::parse(&format!("156.0.15+{id}\n{lines}")).is_err(), "{lines}");
    }
    for text in ["", "156.0.15", "156.0.15\n", "+00\n", "156.0.15+XY\n"] {
        assert!(Files::parse(text).is_err(), "{text}");
    }
}
