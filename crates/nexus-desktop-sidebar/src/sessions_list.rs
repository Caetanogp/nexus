//! A list's limit, as the canon draws a project's and a section's sessions: five, then "Show N more" ([`limited`]).

use gpui_kit::SharedString;

use nexus_desktop_ui::i18n::tr;

/// The sessions a project lists before "Show N more".
pub const PER_PROJECT: usize = 5;

/// Which of a project's rows show, in their order, and how many wait behind "Show N more". `keep[i]`: row `i` needs
/// the person, runs or is open, so it always shows, past the five too. The rest fill what is left of the five in list
/// order. `expanded`: the person pressed "Show N more", and every row shows.
pub fn limited(keep: &[bool], expanded: bool) -> (Vec<bool>, usize) {
    if expanded || keep.len() <= PER_PROJECT {
        return (vec![true; keep.len()], 0);
    }
    let mut room = PER_PROJECT.saturating_sub(keep.iter().filter(|kept| **kept).count());
    let shown: Vec<bool> = keep
        .iter()
        .map(|kept| {
            *kept || {
                let fits = room > 0;
                room = room.saturating_sub(1);
                fits
            }
        })
        .collect();
    let hidden = shown.iter().filter(|shown| !**shown).count();
    (shown, hidden)
}

/// The link under a project's first five: "Show 18 more".
pub fn show_more_label(hidden: usize) -> SharedString {
    tr("Show {hidden} more").replace("{hidden}", &hidden.to_string()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_shows_five_then_the_rest_behind_show_more() {
        assert_eq!(limited(&[false; 5], false), (vec![true; 5], 0));
        let (shown, hidden) = limited(&[false; 23], false);
        assert_eq!((shown.iter().filter(|s| **s).count(), hidden), (5, 18));
        assert!(shown[..5].iter().all(|s| *s), "the first five in list order");
        assert_eq!(show_more_label(hidden).as_ref(), "Show 18 more");
        assert_eq!(limited(&[false; 23], true), (vec![true; 23], 0));
    }

    #[test]
    fn rows_that_need_you_or_run_always_show_past_five() {
        // Two kept rows deep in the list take two of the five; the first three others fill the rest.
        let mut keep = [false; 10];
        keep[7] = true;
        keep[9] = true;
        let (shown, hidden) = limited(&keep, false);
        assert_eq!(
            shown,
            vec![true, true, true, false, false, false, false, true, false, true]
        );
        assert_eq!(hidden, 5);
        // Seven kept rows all show, past the five, and nothing else does.
        let keep = [true, false, true, true, true, true, true, true];
        let (shown, hidden) = limited(&keep, false);
        assert_eq!(shown, keep.to_vec());
        assert_eq!(hidden, 1);
    }
}
