#![cfg(target_os = "macos")]

use nexus_workbench::local_acp::runtime_tests;

// The Desktop nextest job selects this crate on macOS.
nexus_workbench::local_acp_runtime_tests!(runtime_tests);
