//! A pull request's badge as drawn: its icon and its hue, one per state (`nexus_pull_requests::badge::Badge`). The
//! session menu, the top bar's chip, the stack view and the pull request page all draw them.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{Hsla, rgb};
use nexus_desktop_ui::palette::Palette;

/// Each state's icon, as the Nexus app's `pull-badge.tsx` has them; the top bar's chip uses them too.
pub fn pull_icon(badge: nexus_pull_requests::badge::Badge) -> Lucide {
    use nexus_pull_requests::badge::Badge;
    match badge {
        Badge::Draft => Lucide::GitPullRequestDraft,
        Badge::Open | Badge::Changes => Lucide::GitPullRequest,
        Badge::Approved => Lucide::Check,
        Badge::Merged => Lucide::GitMerge,
        Badge::Closed => Lucide::GitPullRequestClosed,
    }
}

/// Each state's hue, as on GitHub and in the Nexus app's `sidebar.css` (`.wb-thread-pr`): draft grey, open blue,
/// approved green, changes amber, merged purple, closed red. The word still says it.
pub fn pull_color(badge: nexus_pull_requests::badge::Badge, palette: Palette) -> Hsla {
    use nexus_pull_requests::badge::Badge;
    let (light, dark) = match badge {
        Badge::Draft => return palette.muted,
        Badge::Open => (0x0969DA, 0x4493F8),
        Badge::Approved => (0x1A7F37, 0x3FB950),
        Badge::Changes => (0x9A6700, 0xD29922),
        Badge::Merged => (0x8250DF, 0xA371F7),
        Badge::Closed => (0xCF222E, 0xF85149),
    };
    rgb(if palette.dark { dark } else { light }).into()
}
