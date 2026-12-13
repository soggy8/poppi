//! Typed web addresses: `google.com`, `github.com/foo`, `https://…`,
//! `localhost:3000`. Only a single word that reads as an address counts,
//! so searches, app names and commands with a dot in them stay what they
//! were (`node.js`, `main.rs`, `1.5`, `./run.sh`, `python3 -m http.server`).

/// An address typed in the bar, ready for the browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebUrl {
    /// What to open, with a scheme (`https://google.com`).
    pub url: String,
    /// Clearly an address (a scheme, `www.`, `localhost`, a common
    /// domain ending): offered first. Otherwise the ending is also a file
    /// extension (`docs.rs`, `notes.md`) and the row follows the others.
    pub sure: bool,
}

/// Domain endings that are only ever domains.
const COMMON_TLDS: &[&str] = &[
    "com", "org", "net", "edu", "gov", "mil", "int", "io", "dev", "app", "ai", "co", "me", "tv",
    "fm", "gg", "xyz", "info", "biz", "site", "online", "store", "shop", "tech", "blog", "page",
    "cloud", "news", "wiki", "live", "art", "design", "studio", "world", "space", "website",
    "email", "social", "games", "chat", "tools", "today", "fyi", "lol", "one", "top", "pro", "uk",
    "us", "de", "fr", "it", "es", "nl", "be", "ch", "at", "se", "no", "dk", "fi", "pl", "cz", "sk",
    "hu", "ro", "bg", "gr", "rs", "hr", "si", "ba", "mk", "al", "tr", "ru", "ua", "eu", "ca", "au",
    "nz", "jp", "cn", "kr", "in", "br", "ar", "mx", "za", "ie", "pt", "is", "ly", "to", "cc", "ws",
    "sh", "so", "ps", "md", "py", "pm",
];

/// Endings that are also common file extensions or words: still offered
/// (`docs.rs`, `crates.io` style sites exist) but after everything else.
const FILE_LIKE_TLDS: &[&str] = &[
    "rs", "py", "md", "sh", "so", "ps", "pm", "pl", "is", "it", "in", "me", "to", "al", "app",
];

/// Reads `query` as a web address, or `None` when it is something else.
pub fn detect(query: &str) -> Option<WebUrl> {
    let query = query.trim();
    if query.is_empty() || query.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = query.to_ascii_lowercase();
    for scheme in ["http://", "https://"] {
        if let Some(rest) = lower.strip_prefix(scheme) {
            return (!rest.is_empty() && host_of(rest).is_some_and(|h| !h.is_empty())).then(|| {
                WebUrl {
                    url: query.to_string(),
                    sure: true,
                }
            });
        }
    }
    // Other schemes (`mailto:`, `file:`, `ftp://`) are not ours to guess.
    if lower.contains("://") {
        return None;
    }

    let host = host_of(query)?;
    let host_lower = host.to_ascii_lowercase();
    let (name, port) = match host_lower.rsplit_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host_lower.as_str(), None),
    };
    if let Some(port) = port {
        if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    let has_path = query.len() > host.len();
    let local = name == "localhost" || name.ends_with(".localhost") || is_ipv4(name);
    if local {
        // A bare number like `1.2.3.4` is an address only with all four parts;
        // `is_ipv4` checks that.
        return Some(WebUrl {
            url: format!("http://{}", query),
            sure: true,
        });
    }

    let labels: Vec<&str> = name.split('.').collect();
    if labels.len() < 2 || !labels.iter().all(|l| valid_label(l)) {
        return None;
    }
    let tld = *labels.last()?;
    if !COMMON_TLDS.contains(&tld) {
        return None;
    }
    let file_like = FILE_LIKE_TLDS.contains(&tld);
    let sure = !file_like || labels[0] == "www" || port.is_some() || has_path;
    Some(WebUrl {
        url: format!("https://{}", query),
        sure,
    })
}

/// The `host[:port]` part before any path, query or fragment; `None` when
/// it holds characters a host cannot (`me@x.com`, `a,b.com`).
fn host_of(rest: &str) -> Option<&str> {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    host.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
        .then_some(host)
}

fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn is_ipv4(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(q: &str) -> Option<String> {
        detect(q).map(|w| w.url)
    }

    fn sure(q: &str) -> bool {
        detect(q).is_some_and(|w| w.sure)
    }

    #[test]
    fn addresses_open_with_a_scheme() {
        assert_eq!(url("google.com").as_deref(), Some("https://google.com"));
        assert_eq!(
            url("github.com/foo").as_deref(),
            Some("https://github.com/foo")
        );
        assert_eq!(
            url("https://example.org/a?b=c#d").as_deref(),
            Some("https://example.org/a?b=c#d")
        );
        assert_eq!(url("http://x.dev").as_deref(), Some("http://x.dev"));
        assert_eq!(
            url("HTTPS://Example.com").as_deref(),
            Some("HTTPS://Example.com")
        );
        assert_eq!(
            url("www.bbc.co.uk").as_deref(),
            Some("https://www.bbc.co.uk")
        );
        assert_eq!(
            url("  vegetile.com  ").as_deref(),
            Some("https://vegetile.com")
        );
        assert_eq!(url("vegetile.mk").as_deref(), Some("https://vegetile.mk"));
        assert_eq!(
            url("example.com:8443/x").as_deref(),
            Some("https://example.com:8443/x")
        );
    }

    #[test]
    fn local_addresses_use_http() {
        assert_eq!(
            url("localhost:3000").as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(url("localhost").as_deref(), Some("http://localhost"));
        assert_eq!(
            url("localhost:8080/api").as_deref(),
            Some("http://localhost:8080/api")
        );
        assert_eq!(
            url("127.0.0.1:8080").as_deref(),
            Some("http://127.0.0.1:8080")
        );
        assert_eq!(url("192.168.1.1").as_deref(), Some("http://192.168.1.1"));
        assert_eq!(
            url("app.localhost:5173").as_deref(),
            Some("http://app.localhost:5173")
        );
    }

    #[test]
    fn dotted_words_that_are_not_addresses() {
        for q in [
            "1.5",
            "3.14",
            "v1.2.3",
            "1.2.3",
            "256.1.1.1",
            "e.g.",
            "i.e",
            "foo.bar",
            "file.txt",
            "report.pdf",
            "./run.sh",
            "../x.com",
            ".com",
            "com.",
            "google.",
            "me@example.com",
            "python3 -m http.server",
            "open google.com",
            "ftp://x.com",
            "mailto:a@b.com",
            "file:///etc/hosts",
            "https://",
            "localhost:",
            "localhost:abc",
            "a..com",
            "-a.com",
            "localhost:3000:1",
        ] {
            assert_eq!(detect(q), None, "{:?}", q);
        }
    }

    #[test]
    fn file_like_endings_are_offered_but_not_first() {
        // Apps, files and commands keep their place for these.
        for q in [
            "main.rs",
            "setup.py",
            "notes.md",
            "deploy.sh",
            "node.js",
            "docs.rs",
        ] {
            assert!(!sure(q), "{:?}", q);
        }
        assert!(detect("node.js").is_none());
        assert!(detect("docs.rs").is_some());
        // With a path, `www.` or a scheme they read as addresses again.
        assert!(sure("docs.rs/gtk4"));
        assert!(sure("www.example.it"));
        assert!(sure("https://docs.rs"));
        assert!(sure("google.com"));
        assert!(sure("localhost:3000"));
    }
}
