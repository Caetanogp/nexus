//! The usage warnings over the composer that the person dismissed. The warning (`render_usage_warning` in
//! `new_code.rs`) offers Dismiss beside View usage. Dismiss hides that limit's warning until the limit resets; a
//! limit that then runs out warns again (`allowance::Dismissal`). `PlanProbe` holds them (field `warnings`), so they
//! last while the app runs.

use nexus_workbench::allowance::{Allowance, Dismissal, Source};

#[derive(Default)]
pub(super) struct UsageWarnings {
    dismissed: Vec<Dismissal>,
}

impl UsageWarnings {
    /// Whether the person dismissed the warning `source` and `allowance` show at `now`.
    pub(super) fn hides(&self, source: Source, allowance: &Allowance<'_>, now: i64) -> bool {
        self.dismissed
            .iter()
            .any(|dismissal| dismissal.hides(source, allowance, now))
    }

    /// Keep `dismissal`, and drop those whose limit has reset.
    pub(super) fn dismiss(&mut self, dismissal: Dismissal, now: i64) {
        self.dismissed.retain(|kept| !kept.expired(now));
        self.dismissed.push(dismissal);
    }
}
