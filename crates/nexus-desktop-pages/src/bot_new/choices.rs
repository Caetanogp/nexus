//! What the New bot form says, as plain functions: a name already in use, and the labels of its selects. The model
//! chip's words are the bot chat's (`bots::model_words`).

use super::ProjectChoice;

/// Whether `name` is the name of a bot the person sees already, whatever its case and spaces.
pub fn name_taken<'a>(name: &str, names: impl IntoIterator<Item = &'a str>) -> bool {
    let name = name.trim();
    !name.is_empty() && names.into_iter().any(|other| other.trim().eq_ignore_ascii_case(name))
}

/// The Works in select's label: the projects picked, by name.
pub fn works_in_label(picked: &[String], projects: &[ProjectChoice]) -> String {
    let names: Vec<&str> = projects
        .iter()
        .filter(|project| picked.contains(&project.id))
        .map(|project| project.name.as_str())
        .collect();
    match names.as_slice() {
        [] => "Pick projects".into(),
        [one] => (*one).into(),
        [one, two] => format!("{one} and {two}"),
        [one, rest @ ..] => format!("{one} and {} more", rest.len()),
    }
}

/// The help under Owner: who the bot acts as and pays with, and how its work is signed.
pub fn owner_help(org: &str, admin: bool, company: bool, name: &str, first_name: Option<&str>) -> String {
    let name = name.trim();
    let signed = match (name.is_empty(), first_name) {
        (false, Some(first)) if !company => format!(" Its work says \"{name}, for {first}\"."),
        _ => String::new(),
    };
    match (admin, company) {
        (true, true) => format!("Runs on {org}'s budget as the GitHub App. Starts with an empty memory."),
        (false, _) => format!("Acts as you, on your plan.{signed} Only {org} admins can make company bots."),
        (true, false) => format!("Acts as you, on your plan.{signed}"),
    }
}

#[cfg(test)]
#[path = "choices_tests.rs"]
mod tests;
