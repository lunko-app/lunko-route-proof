//! Where a fetch may go: `https://` to one of the permit's recipients on port 443, named by a plain host
//! name. An address the person did not agree to is refused before any lookup or connection, so a refused
//! request leaves nothing behind on the network.

use crate::protocol::Why;

/// A request's destination, checked.
#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    /// The host, lower case, as the permit names it.
    pub host: String,
    /// The path and query, starting with `/`.
    pub path: String,
}

/// The destination of `url` if it is one of `recipients`; otherwise why not.
pub fn target(url: &str, recipients: &[String]) -> Result<Target, Why> {
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(Why::NotHttps);
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') || authority.starts_with('[') {
        return Err(Why::RecipientRefused);
    }
    let host = match authority.rsplit_once(':') {
        Some((host, "443")) => host,
        Some(_) => return Err(Why::NotHttps),
        None => authority,
    };
    let host = host.to_ascii_lowercase();
    if !plain_name(&host) {
        return Err(Why::RecipientRefused);
    }
    if !recipients
        .iter()
        .any(|allowed| allowed.to_ascii_lowercase() == host)
    {
        return Err(Why::RecipientRefused);
    }
    let tail = tail.split('#').next().unwrap_or("");
    if !tail.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err(Why::BadAsk);
    }
    let path = if tail.starts_with('/') {
        tail.to_string()
    } else {
        format!("/{tail}")
    };
    Ok(Target { host, path })
}

/// A DNS host name of two labels or more, letters, digits and inner hyphens; never an IP address.
fn plain_name(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
        && !labels
            .last()
            .is_some_and(|top| top.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed() -> Vec<String> {
        vec!["api.example.com".into(), "Rpc.Example.org".into()]
    }

    #[test]
    fn an_agreed_host_is_taken_with_its_path() {
        assert_eq!(
            target("https://api.example.com/v1/models?x=1", &allowed()),
            Ok(Target {
                host: "api.example.com".into(),
                path: "/v1/models?x=1".into()
            })
        );
        assert_eq!(
            target("https://API.example.com:443", &allowed()),
            Ok(Target {
                host: "api.example.com".into(),
                path: "/".into()
            })
        );
        assert_eq!(
            target("https://rpc.example.org?q#frag", &allowed()),
            Ok(Target {
                host: "rpc.example.org".into(),
                path: "/?q".into()
            })
        );
    }

    #[test]
    fn a_host_the_person_did_not_agree_to_is_refused() {
        for url in [
            "https://other.example.com/",
            "https://api.example.com.evil.test/",
            "https://example.com/",
            "https://api.example.com@evil.test/",
            "https://user:pw@api.example.com/",
            "https://1.1.1.1/",
            "https://[::1]/",
            "https://api.example.com./",
            "https://-api.example.com/",
            "https://localhost/",
            "https://api_x.example.com/",
        ] {
            assert_eq!(target(url, &allowed()), Err(Why::RecipientRefused), "{url}");
        }
    }

    #[test]
    fn only_https_on_443() {
        for url in [
            "http://api.example.com/",
            "HTTPS://api.example.com/",
            "ftp://api.example.com/",
            "https://api.example.com:8443/",
            "https://api.example.com:/",
            "api.example.com/",
        ] {
            assert_eq!(target(url, &allowed()), Err(Why::NotHttps), "{url}");
        }
    }

    #[test]
    fn a_path_with_spaces_or_controls_is_refused() {
        for url in [
            "https://api.example.com/a b",
            "https://api.example.com/a\r\nHost: evil",
            "https://api.example.com/\u{7f}",
        ] {
            assert_eq!(target(url, &allowed()), Err(Why::BadAsk), "{url:?}");
        }
    }
}
