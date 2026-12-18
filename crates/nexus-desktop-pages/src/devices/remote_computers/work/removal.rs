//! Remove from list: takes another, offline computer off Your computers. Its device stays trusted, and it shows again
//! once Nexus runs on it again. The phone does the same (`DELETE /v1/computers/{computerId}`).
use super::*;
use nexus_workbench::computer::ListRemoval;

pub(super) const CONFIRM_DETAIL: &str =
    "This only removes it from the list. It appears again if Nexus runs on it again.";
const ONLINE: &str = "It\u{2019}s online: quit Nexus on it first.";
const UNSUPPORTED: &str = "Your Nexus Gateway can\u{2019}t remove computers from the list yet.";

/// Remove from list's state, for the computers in Your computers.
#[derive(Default)]
pub(super) struct Removal {
    /// The computer whose Remove from list waits for the person to confirm.
    pub(super) confirming: Option<String>,
    /// The computer being removed now.
    pub(super) removing: Option<String>,
    /// Gateway has no such route: the option hides until the account changes.
    pub(super) unsupported: bool,
    /// What the last removal said, and for which computer.
    pub(super) message: Option<(String, String)>,
}

/// Whether `peer`'s listed presence lapsed by `now`: only then can it leave the list. Gateway refuses an online one.
pub(super) fn offline(peer: &Peer, now: i64) -> bool {
    peer.expires_at <= now
}

/// What the page does with a removal's answer.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    /// Off the list, or gone already: the row goes, and the list is read again.
    Removed,
    /// A line under the computer's row.
    Say(String),
    /// An older Gateway: the option hides, with a line saying why.
    Hide(&'static str),
}

pub(super) fn effect(answer: Result<ListRemoval, String>) -> Effect {
    match answer {
        Ok(ListRemoval::Removed) => Effect::Removed,
        Ok(ListRemoval::Online) => Effect::Say(ONLINE.into()),
        Ok(ListRemoval::Unsupported) => Effect::Hide(UNSUPPORTED),
        Err(error) => Effect::Say(explain(&error)),
    }
}

impl RemoteComputers {
    /// Remove from list pressed: ask first.
    pub(super) fn confirm_removal(&mut self, computer_id: String, cx: &mut Context<Self>) {
        if self.work.removal.removing.is_some() {
            return;
        }
        self.work.removal.confirming = Some(computer_id);
        self.work.removal.message = None;
        cx.notify();
    }

    pub(super) fn cancel_removal(&mut self, cx: &mut Context<Self>) {
        self.work.removal.confirming = None;
        cx.notify();
    }

    /// Confirmed: asks Gateway to take the computer off the list.
    pub(super) fn remove_from_list(&mut self, computer_id: String, cx: &mut Context<Self>) {
        if self.work.removal.removing.is_some() {
            return;
        }
        let Some(commands) = self.access(cx) else { return };
        self.work.removal.confirming = None;
        self.work.removal.removing = Some(computer_id.clone());
        cx.notify();
        let identity = self.identity.clone();
        let request = commands.computer_remove_from_list(computer_id.clone());
        cx.spawn(async move |this, cx| {
            let answer = answer(request).await;
            let _ = this.update(cx, |this, cx| {
                if this.identity != identity || this.access(cx).is_none() {
                    return;
                }
                this.work.removal.removing = None;
                this.removal_answered(computer_id, effect(answer), cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn removal_answered(&mut self, computer_id: String, effect: Effect, cx: &mut Context<Self>) {
        match effect {
            Effect::Removed => {
                if let Some(Ok(peers)) = &mut self.work.peers {
                    peers.retain(|peer| peer.computer_id != computer_id);
                }
                self.load_peers(cx);
            }
            Effect::Say(line) => self.work.removal.message = Some((computer_id, line)),
            Effect::Hide(line) => {
                self.work.removal.unsupported = true;
                self.work.removal.message = Some((computer_id, line.into()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's own `test` attribute would shadow the standard one.
    use super::{Effect, ListRemoval, Peer, effect, offline};

    fn peer(expires_at: i64) -> Peer {
        Peer {
            computer_id: "computer".into(),
            name: "Studio Mac".into(),
            enabled: true,
            expires_at,
            capabilities: vec!["projects".into(), "start".into()],
            linked: false,
        }
    }

    #[test]
    fn only_a_computer_whose_presence_lapsed_can_leave_the_list() {
        assert!(offline(&peer(1_000), 1_000));
        assert!(offline(&peer(999), 1_000));
        assert!(!offline(&peer(1_001), 1_000), "online: Gateway would refuse");
    }

    #[test]
    fn each_answer_says_what_happened() {
        assert_eq!(effect(Ok(ListRemoval::Removed)), Effect::Removed);
        assert_eq!(
            effect(Ok(ListRemoval::Online)),
            Effect::Say("It\u{2019}s online: quit Nexus on it first.".into())
        );
        assert!(matches!(effect(Ok(ListRemoval::Unsupported)), Effect::Hide(_)));
        assert_eq!(
            effect(Err("session sync: Gateway refused the call (500)".into())),
            Effect::Say("Gateway refused the call (500)".into())
        );
    }
}
