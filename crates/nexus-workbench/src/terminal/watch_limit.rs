use serde::{Deserialize, Serialize};

/// How many watched commands can wake one session between messages from the person or, for a subsession, from its parent.
/// Unlimited unless the person sets a number: every wake is a real command exit, not a loop, and an agent that ends its
/// turn to wait for a notice must get it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Option<usize>", into = "Option<usize>")]
pub struct WatchNoticeLimit(Option<usize>);

impl WatchNoticeLimit {
    pub const MAX: usize = 1_000;
    pub const UNLIMITED: Self = Self(None);

    pub fn cap(self) -> Option<usize> {
        self.0
    }
}

impl Default for WatchNoticeLimit {
    fn default() -> Self {
        Self::UNLIMITED
    }
}

impl TryFrom<Option<usize>> for WatchNoticeLimit {
    type Error = &'static str;

    fn try_from(cap: Option<usize>) -> Result<Self, Self::Error> {
        if cap.is_none_or(|cap| (1..=Self::MAX).contains(&cap)) {
            Ok(Self(cap))
        } else {
            Err("watch notice limit out of range")
        }
    }
}

impl From<WatchNoticeLimit> for Option<usize> {
    fn from(limit: WatchNoticeLimit) -> Self {
        limit.cap()
    }
}
