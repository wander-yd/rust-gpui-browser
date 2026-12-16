//! Command-line options. Unknown `--switches` are left alone: Chromium reads the same
//! command line, so e.g. `--disable-gpu` reaches it untouched.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Pages to open at startup, one tab each (`--url=<address>`, repeatable).
    pub urls: Vec<String>,
    /// Print `READY` on stdout once every startup tab has finished loading.
    pub report_ready: bool,
    /// Discard all background tabs once every startup tab has finished loading, then print
    /// `DISCARDED`. Used by the memory benchmark.
    pub discard_background_when_loaded: bool,
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut options = Self::default();
        for arg in args {
            if let Some(url) = arg.strip_prefix("--url=") {
                options.urls.push(url.to_string());
            } else if arg == "--report-ready" {
                options.report_ready = true;
            } else if arg == "--discard-background-when-loaded" {
                options.discard_background_when_loaded = true;
            }
        }
        options
    }
}

#[cfg(test)]
mod tests {
    use super::Options;

    #[test]
    fn parses_urls_and_flags_and_ignores_chromium_switches() {
        let options = Options::parse(
            [
                "--url=https://a.example",
                "--disable-gpu",
                "--report-ready",
                "--url=about:blank",
            ]
            .map(String::from),
        );
        assert_eq!(options.urls, ["https://a.example", "about:blank"]);
        assert!(options.report_ready);
        assert!(!options.discard_background_when_loaded);
    }
}
