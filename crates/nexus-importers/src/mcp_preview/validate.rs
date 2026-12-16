use super::Error;
use crate::mcp;

pub(super) fn variable(name: &str) -> bool {
    !name.is_empty()
        && !name.as_bytes()[0].is_ascii_digit()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn contains_reference(text: &str) -> bool {
    text.split('$').skip(1).any(|rest| {
        let name = rest.strip_prefix('{').unwrap_or(rest);
        matches!(name.as_bytes().first(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
    })
}

fn credential_header(part: &str, after_header_flag: bool) -> bool {
    let attached = part
        .strip_prefix("--header=")
        .or_else(|| part.strip_prefix("-H="))
        .or_else(|| part.strip_prefix("-H"));
    let header = attached.unwrap_or(part).trim_start();
    let Some((name, value)) = header.split_once(':') else {
        return false;
    };
    if name.contains('=') || (value.starts_with("//") && !after_header_flag && attached.is_none()) {
        return false;
    }
    name.eq_ignore_ascii_case("cookie") || mcp::looks_secret(&format!("{name}=x")) || mcp::looks_secret(value.trim())
}

fn credential_option(flag: &str) -> bool {
    let name = flag.trim_start_matches('-');
    if matches!(name.to_ascii_lowercase().as_str(), "no-auth" | "noauth" | "hotkey") {
        return false;
    }
    let suffix = name.rsplit(['-', '_']).next().unwrap_or_default();
    let lower = suffix.to_ascii_lowercase();
    let credential = |word: &str| {
        matches!(
            word,
            "token"
                | "key"
                | "secret"
                | "password"
                | "auth"
                | "authorization"
                | "apikey"
                | "cookie"
                | "accesstoken"
                | "authtoken"
                | "clientsecret"
                | "bearer"
        )
    };
    credential(&lower)
        || suffix
            .char_indices()
            .skip(1)
            .any(|(index, ch)| ch.is_ascii_uppercase() && credential(&lower[index..]))
}

pub(super) fn validate_command(command: &str, args: &[String]) -> Result<(), Error> {
    if command.trim().is_empty() {
        return Err(Error::InvalidCommand);
    }
    let parts = std::iter::once(command).chain(args.iter().map(String::as_str));
    // Classify a split flag and its reference before checking the flag for literals.
    if parts.clone().any(contains_reference) {
        return Err(Error::UnsupportedReference);
    }
    let mut after_header_flag = false;
    for part in parts {
        if part.chars().any(char::is_control) {
            return Err(Error::InvalidCommand);
        }
        if credential_header(part, after_header_flag) {
            return Err(Error::PossibleSecret);
        }
        after_header_flag = matches!(part, "--header" | "-H");
        for word in part.split_whitespace() {
            let (name, value) = word.split_once('=').unwrap_or((word, ""));
            let flag = name.starts_with('-');
            if flag && credential_option(name) {
                return Err(Error::PossibleSecret);
            }
            let argument = if flag && !value.is_empty() { value } else { word };
            if argument.contains("://") {
                validate_uri(argument)?;
                continue;
            }
            if (!flag && mcp::looks_secret(word))
                || word.eq_ignore_ascii_case("bearer")
                || mcp::looks_secret(value)
                || credential_header(word, false)
            {
                return Err(Error::PossibleSecret);
            }
        }
    }
    Ok(())
}

pub(super) fn validate_url(raw: &str) -> Result<(), Error> {
    if contains_reference(raw) {
        return Err(Error::UnsupportedReference);
    }
    let url = validate_uri(raw)?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
        return Err(Error::InvalidUrl);
    }
    Ok(())
}

fn validate_uri(raw: &str) -> Result<url::Url, Error> {
    let Some((scheme, rest)) = raw.split_once("://") else {
        return Err(Error::InvalidUrl);
    };
    if (matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") && rest.starts_with('/'))
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.contains('\\')
    {
        return Err(Error::InvalidUrl);
    }
    // The preview retains the original address. URL parsing removes dot segments.
    let location = rest.split(['?', '#']).next().unwrap_or_default();
    for segment in location.split('/').skip(1) {
        let decoded = percent_encoding::percent_decode_str(segment).decode_utf8_lossy();
        if mcp::looks_secret(segment) || decoded.split('/').any(mcp::looks_secret) {
            return Err(Error::PossibleSecret);
        }
    }
    let url = url::Url::parse(raw).map_err(|_| Error::InvalidUrl)?;
    if rest
        .split(['/', '?', '#'])
        .next()
        .is_some_and(|authority| authority.contains('@'))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query_pairs().any(|(key, value)| {
            mcp::looks_secret(&format!("{key}=x"))
                || mcp::looks_secret(&value)
                || matches!(
                    key.to_ascii_lowercase().as_str(),
                    "sig" | "signature" | "access_token" | "code" | "credential" | "x-amz-signature"
                )
        })
    {
        return Err(Error::PossibleSecret);
    }
    Ok(url)
}
