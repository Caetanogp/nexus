//! Run the executable fixtures over pipes with the Python standard library.
#![cfg(unix)]

#[test]
fn offline_acp_peers() {
    let status = nexus_workbench::process::command("python3")
        .args(["-I", "tests/fixtures/acp/test_peers.py"])
        .status()
        .expect("start the offline ACP tests");
    assert!(status.success());
}
