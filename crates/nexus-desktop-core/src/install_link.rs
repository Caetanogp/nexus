//! Install links (`nexus://install/<handle>/<item>?ref=<handle>`): an item from the catalog at `<site>/<handle>/<item>`,
//! opened in the app to add it to the signed-in account. The web page's "Open in desktop app" writes them. Reading a
//! link never installs anything: the person presses Add to Nexus first.

use crate::links::SCHEME;

/// An item to install, as its link names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallLink {
    /// The publisher's handle.
    pub handle: String,
    /// The item's slug under that handle.
    pub item: String,
    /// The handle of the person who shared the link, for their referral credit.
    pub referrer: Option<String>,
}

impl InstallLink {
    /// `maya/review-kit`, as the item is named in the app.
    pub fn name(&self) -> String {
        format!("{}/{}", self.handle, self.item)
    }

    /// The item's page on the web, under Nexus UI's `site`.
    pub fn web_url(&self, site: &str) -> String {
        format!("{}/{}/{}", site.trim_end_matches('/'), self.handle, self.item)
    }
}

/// Whether `url` is an install link at all, good or not: it then opens the install view, which says what is wrong.
pub fn is_install(url: &str) -> bool {
    url::Url::parse(url.trim())
        .ok()
        .is_some_and(|url| url.scheme() == SCHEME && url.host_str() == Some("install"))
}

/// The item an install link names. The error is a sentence for the person.
pub fn read(text: &str) -> Result<InstallLink, String> {
    let url = url::Url::parse(text.trim()).map_err(|_| "This link could not be read.".to_string())?;
    if url.scheme() != SCHEME || url.host_str() != Some("install") {
        return Err("This isn't a Nexus install link.".into());
    }
    let parts: Vec<&str> = url.path().trim_matches('/').split('/').collect();
    let [handle, item] = parts.as_slice() else {
        return Err("An install link names one item: nexus://install/<handle>/<item>.".into());
    };
    let (Some(handle), Some(item)) = (ident(handle), ident(item)) else {
        return Err("This install link names no item Nexus can look up.".into());
    };
    // A bad `ref` still installs, as on the web: it is only dropped.
    let referrer = url
        .query_pairs()
        .find(|(key, _)| key == "ref")
        .and_then(|(_, value)| ident(&value));
    Ok(InstallLink { handle, item, referrer })
}

/// A handle or slug as the catalog keeps it: 1 to 64 of `a-z`, `0-9`, `-`, `_` and `.`, read case-insensitively.
fn ident(text: &str) -> Option<String> {
    let text = text.trim().to_ascii_lowercase();
    let ok = !text.is_empty()
        && text.len() <= 64
        && text != "."
        && text != ".."
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
    ok.then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_item_and_who_shared_it() {
        let link = read("nexus://install/maya/review-kit?ref=Sam").expect("test value");
        assert_eq!(link.handle, "maya");
        assert_eq!(link.item, "review-kit");
        assert_eq!(link.referrer.as_deref(), Some("sam"));
        assert_eq!(link.name(), "maya/review-kit");
        assert_eq!(link.web_url("https://nexus.inc/"), "https://nexus.inc/maya/review-kit");
        assert_eq!(
            read("NEXUS://install/Maya/Review-Kit/").expect("test value").item,
            "review-kit"
        );
    }

    #[test]
    fn a_bad_ref_is_dropped_not_refused() {
        let link = read("nexus://install/maya/kit?ref=%2F..%2Fx").expect("test value");
        assert_eq!(link.referrer, None);
    }

    #[test]
    fn refuses_links_that_name_no_single_item() {
        for url in [
            "https://nexus.inc/maya/kit",
            "nexus://new?prompt=x",
            "nexus://install/maya",
            "nexus://install/maya/kit/extra",
            "nexus://install/maya/..",
            "nexus://install/ma%20ya/kit",
            "nexus://install//kit",
        ] {
            assert!(read(url).is_err(), "{url}");
        }
        let long = format!("nexus://install/maya/{}", "a".repeat(65));
        assert!(read(&long).is_err());
    }

    #[test]
    fn knows_an_install_link_before_reading_it() {
        assert!(is_install("nexus://install/maya/kit"));
        assert!(is_install("nexus://install/bad"));
        assert!(!is_install("nexus://new?prompt=x"));
        assert!(!is_install("https://install/maya/kit"));
    }
}
