use std::path::PathBuf;

use super::*;

#[test]
fn reads_the_version_a_host_reports() {
    assert_eq!(
        reported_version("nexus-host 0.15.2+abc1234\n"),
        Some("0.15.2+abc1234".into())
    );
    assert_eq!(
        reported_version("nexus-host 0.15.2+hst-4554bc0a"),
        Some("0.15.2+hst-4554bc0a".into())
    );
    for bad in [
        "",
        "nexus-host ",
        "0.15.2",
        "nexus-host 0.15 2",
        "nexus-host ../x",
        "other 0.15.2",
    ] {
        assert_eq!(reported_version(bad), None, "{bad:?}");
    }
    assert_eq!(reported_version(&format!("nexus-host {}", "1".repeat(129))), None);
}

#[tokio::test]
async fn a_signed_release_names_its_own_version_and_a_keyless_one_none() {
    let release = |pubkey: Option<&str>| Source::release("https://downloads.example", "0.15.3+abc1234", pubkey);
    assert_eq!(
        release(Some("key")).cloud_host_version().await,
        Some("0.15.3+abc1234".into())
    );
    assert_eq!(release(None).cloud_host_version().await, None);
}

#[cfg(unix)]
#[tokio::test]
async fn a_local_host_names_the_version_it_reports() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = std::env::temp_dir().join(format!("nr-host-version-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let host = dir.join("nexus-host");
    std::fs::write(
        &host,
        "#!/bin/sh\n[ \"$1\" = version ] && echo 'nexus-host 0.15.2+hst-4554bc0a'\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|e| panic!("{e}"));
    let local = |path: PathBuf| Source::Local { path };
    assert_eq!(
        local(host.clone()).cloud_host_version().await,
        Some("0.15.2+hst-4554bc0a".into())
    );
    // A host that does not run here (another OS's build, a missing file) names none.
    assert_eq!(local(dir.join("missing")).cloud_host_version().await, None);
    let _ = std::fs::remove_dir_all(&dir);
}
