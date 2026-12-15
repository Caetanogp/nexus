use super::{Binding, Definition, Endpoint, Error, REVIEW_LIMIT};

// The current card accepts printable ASCII only. Reject other text instead of
// losing argv boundaries or hiding direction changes during review.
pub(super) fn review(context: &Binding, definition: &Definition) -> Result<String, Error> {
    let quoted = |s: &str| {
        if s.len() > REVIEW_LIMIT || !s.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
            return Err(Error::Invalid);
        }
        serde_json::to_string(s).map_err(|_| Error::Invalid)
    };
    let list = |values: &[String]| {
        let mut result = String::from("[");
        for value in values {
            if result.len() > 1 {
                result.push_str(", ");
            }
            result.push_str(&quoted(value)?);
            if result.len() > REVIEW_LIMIT {
                return Err(Error::Invalid);
            }
        }
        result.push(']');
        Ok(result)
    };
    let endpoint = match &definition.endpoint {
        Endpoint::Stdio {
            command,
            args,
            cwd,
            env_names,
        } => format!(
            "Command {} Args {} Session folder {} Environment names {}",
            quoted(command)?,
            list(args)?,
            quoted(cwd)?,
            list(env_names)?
        ),
        Endpoint::Http { url, header_names } => {
            let display = quoted(url)?;
            let parsed = url::Url::parse(url).map_err(|_| Error::Invalid)?;
            let (scheme, rest) = url.split_once("://").ok_or(Error::Invalid)?;
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            // URL parsing normalizes encoded hosts and unusual IPv4 spellings.
            let canonical = &parsed[url::Position::BeforeHost..url::Position::AfterPort];
            let explicit_default = parsed.port().is_none()
                && parsed
                    .port_or_known_default()
                    .is_some_and(|port| authority.eq_ignore_ascii_case(&format!("{canonical}:{port}")));
            if !matches!(parsed.scheme(), "http" | "https")
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
                || !scheme.eq_ignore_ascii_case(parsed.scheme())
                || authority.contains('@')
                || (!authority.eq_ignore_ascii_case(canonical) && !explicit_default)
                || url.contains('\\')
                || url.bytes().any(|b| b.is_ascii_whitespace())
            {
                return Err(Error::Invalid);
            }
            format!("URL {} Header names {}", display, list(header_names)?)
        }
    };
    let detail = format!(
        "Server {} From session {} Device {} Scope {}. No agent access. {}",
        quoted(&definition.name)?,
        quoted(&context.labels.session)?,
        quoted(&context.labels.device)?,
        quoted(&context.labels.scope)?,
        endpoint
    );
    if detail.len() > REVIEW_LIMIT {
        return Err(Error::Invalid);
    }
    Ok(detail)
}
