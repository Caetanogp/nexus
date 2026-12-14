//! A terminal's share of the Workbench's limits: how far back its scrollback goes, and whether it is idle, so a full
//! set of terminals can offer to close one (`terminals.rs`).

use std::sync::atomic::Ordering;

use alacritty_terminal::term::Config;

use super::{Pty, Terminal};

/// Lines a terminal keeps above its screen: the Workbench's scrollback limit. Older lines drop.
pub const SCROLLBACK_LINES: usize = 10_000;

/// The terminal core's settings: the default, with [`SCROLLBACK_LINES`] of scrollback.
pub(super) fn config() -> Config {
    Config {
        scrolling_history: SCROLLBACK_LINES,
        ..Config::default()
    }
}

/// Whether a shell here runs nothing but itself: the terminal's foreground process group is the shell's own (the shell
/// leads its group). Unknown either way counts as busy, so nothing running is ever offered to close.
fn only_the_shell(shell: Option<u32>, foreground: Option<i32>) -> bool {
    match (shell, foreground) {
        (Some(shell), Some(foreground)) => u32::try_from(foreground).is_ok_and(|foreground| foreground == shell),
        _ => false,
    }
}

impl Terminal {
    /// Whether nothing runs in it beyond its shell: its shell ended or never started, or the shell itself has the
    /// terminal. A command run once, a server's shell and a session's shared terminal count as busy until they end,
    /// since what runs in them can't be told from here.
    pub(crate) fn idle(&self) -> bool {
        if self.attached.is_some() {
            return false;
        }
        let Some(shell) = &self.shell else {
            return true;
        };
        if self.ended.load(Ordering::Relaxed) {
            return true;
        }
        match &shell.pty {
            Pty::Here { master, .. } if !shell.once => only_the_shell(shell.pid, foreground_group(&**master)),
            _ => false,
        }
    }
}

#[cfg(unix)]
fn foreground_group(master: &dyn portable_pty::MasterPty) -> Option<i32> {
    master.process_group_leader()
}

#[cfg(not(unix))]
fn foreground_group(_: &dyn portable_pty::MasterPty) -> Option<i32> {
    None
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_terminal_keeps_ten_thousand_lines() {
        assert_eq!(SCROLLBACK_LINES, 10_000);
        assert_eq!(config().scrolling_history, SCROLLBACK_LINES);
    }

    #[test]
    fn a_shell_is_idle_only_while_it_has_the_terminal_itself() {
        assert!(only_the_shell(Some(4242), Some(4242)));
        assert!(!only_the_shell(Some(4242), Some(5000)), "a command runs in front");
        assert!(!only_the_shell(None, Some(4242)), "no shell process known");
        assert!(!only_the_shell(Some(4242), None), "the terminal's group is unknown");
        assert!(!only_the_shell(Some(4242), Some(-1)));
    }

    #[cfg(unix)]
    #[test]
    fn a_real_shell_is_idle_until_it_runs_a_command() {
        use std::time::{Duration, Instant};

        use portable_pty::{CommandBuilder, PtySize, native_pty_system};

        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.env_clear();
        command.env("PS1", "$ ");
        let mut child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        // Drain the output, so the shell never blocks on a full pseudo-terminal.
        std::thread::spawn(move || {
            let mut buffer = [0u8; 1024];
            while matches!(std::io::Read::read(&mut reader, &mut buffer), Ok(read) if read > 0) {}
        });
        let mut writer = pair.master.take_writer().unwrap();
        let pid = child.process_id();
        let idle = || only_the_shell(pid, foreground_group(&*pair.master));
        let wait_for = |want: bool| {
            let start = Instant::now();
            while idle() != want {
                assert!(start.elapsed() < Duration::from_secs(10), "idle stayed {}", !want);
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait_for(true);
        std::io::Write::write_all(&mut writer, b"sleep 30\n").unwrap();
        wait_for(false);
        child.kill().unwrap();
        child.wait().expect("the shell is reaped");
    }
}
