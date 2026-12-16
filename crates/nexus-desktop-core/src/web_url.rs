//! URLs for the web app and its organization pages.

use nexus_client::url::enc;

/// Nexus UI's site: its URL without a trailing `/` or `/app`, as `desktopLinkOrigins` makes `ui`.
pub fn site(ui_url: &str) -> String {
    let ui = ui_url.trim_end_matches('/');
    ui.strip_suffix("/app").unwrap_or(ui).to_string()
}

/// The organization's pages in Nexus UI: `<site>/app/<org>`, as `appPath(org)`.
pub fn org_base(ui_url: &str, org: &str) -> String {
    format!("{}/app/{}", site(ui_url), enc(org))
}

/// Nexus UI's page `path` of the organization `org`: `<site>/app/<org>/<path>`. `ui` may be the site or Nexus UI's URL,
/// with or without a trailing `/`; `/app` is never doubled.
pub fn org_url(ui: &str, org: &str, path: &str) -> String {
    format!("{}/{}", org_base(ui, org), path.trim_start_matches('/'))
}

/// The sign-in methods on Nexus UI's account page: `<site>/app/settings/account#account-methods`. The account page
/// belongs to the person, not to an organization, so the URL has no `<org>`. The web page connects and removes Google,
/// Apple and the email code, because the apps sign in through the web.
pub fn sign_in_methods(ui_url: &str) -> String {
    format!("{}/app/settings/account#account-methods", site(ui_url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_methods_is_the_account_page_on_the_site() {
        let want = "https://nexus.inc/app/settings/account#account-methods";
        for ui in [
            "https://nexus.inc",
            "https://nexus.inc/",
            "https://nexus.inc/app",
            "https://nexus.inc/app/",
        ] {
            assert_eq!(sign_in_methods(ui), want, "{ui}");
        }
    }

    #[test]
    fn org_url_joins_the_site_the_org_and_the_path_once() {
        for ui in ["https://nexus.inc", "https://nexus.inc/", "https://nexus.inc/app/"] {
            assert_eq!(
                org_url(ui, "acme", "/settings"),
                "https://nexus.inc/app/acme/settings",
                "{ui}"
            );
            assert_eq!(org_url(ui, "acme", "usage"), "https://nexus.inc/app/acme/usage", "{ui}");
        }
    }
}
