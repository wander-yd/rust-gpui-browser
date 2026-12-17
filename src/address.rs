//! Turns what the user typed in the address bar into a URL to load.

const SEARCH_URL: &str = "https://duckduckgo.com/?q=";

/// Returns the URL to load for address-bar input, or `None` if the input is empty.
///
/// - Text with a scheme (`https://…`, `about:blank`, `file:///…`) is used as is.
/// - Text that looks like a host (`example.com/path`, `localhost:3000`) gets `https://`
///   (`http://` for localhost).
/// - Anything else becomes a web search.
pub fn url_for_input(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    if has_scheme(text) {
        return Some(text.to_string());
    }
    if !text.contains(char::is_whitespace) {
        let host = text.split(['/', '?', '#']).next().unwrap_or(text);
        let host_name = host.split(':').next().unwrap_or(host);
        if host_name.eq_ignore_ascii_case("localhost")
            || host_name.parse::<std::net::Ipv4Addr>().is_ok()
        {
            return Some(format!("http://{text}"));
        }
        if host_name.contains('.') && !host_name.starts_with('.') && !host_name.ends_with('.') {
            return Some(format!("https://{text}"));
        }
    }
    Some(format!("{SEARCH_URL}{}", percent_encode(text)))
}

fn has_scheme(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else {
        return false;
    };
    let valid_scheme = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !valid_scheme {
        return false;
    }
    // "localhost:3000" and "example.com:8080/x" are host:port, not scheme:rest.
    let port_like = rest
        .split('/')
        .next()
        .is_some_and(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()));
    rest.starts_with("//")
        || (!port_like
            && matches!(
                scheme,
                "about"
                    | "data"
                    | "file"
                    | "chrome"
                    | "view-source"
                    | "javascript"
                    | "blob"
                    | "mailto"
            ))
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::url_for_input;

    #[test]
    fn empty_input_loads_nothing() {
        assert_eq!(url_for_input("   "), None);
    }

    #[test]
    fn urls_with_a_scheme_are_kept() {
        assert_eq!(
            url_for_input(" https://example.com/a b ").as_deref(),
            Some("https://example.com/a b")
        );
        assert_eq!(url_for_input("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(
            url_for_input("file:///tmp/x.html").as_deref(),
            Some("file:///tmp/x.html")
        );
    }

    #[test]
    fn bare_hosts_get_https() {
        assert_eq!(
            url_for_input("example.com").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            url_for_input("example.com:8080/x?y=1").as_deref(),
            Some("https://example.com:8080/x?y=1")
        );
    }

    #[test]
    fn local_hosts_get_http() {
        assert_eq!(
            url_for_input("localhost:3000").as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(
            url_for_input("127.0.0.1:8000/a").as_deref(),
            Some("http://127.0.0.1:8000/a")
        );
    }

    #[test]
    fn everything_else_is_a_search() {
        assert_eq!(
            url_for_input("rust gpui").as_deref(),
            Some("https://duckduckgo.com/?q=rust+gpui")
        );
        assert_eq!(
            url_for_input("浏览器").as_deref(),
            Some("https://duckduckgo.com/?q=%E6%B5%8F%E8%A7%88%E5%99%A8")
        );
        assert_eq!(
            url_for_input("what is 1.5").as_deref(),
            Some("https://duckduckgo.com/?q=what+is+1.5")
        );
        assert_eq!(
            url_for_input("note: buy milk").as_deref(),
            Some("https://duckduckgo.com/?q=note%3A+buy+milk")
        );
    }
}
