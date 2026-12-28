//! Links that open the right place already filled in. Checks that a link only opens something, and makes
//! its text safe to hand to the system.

use anyhow::{bail, ensure, Result};

/// Windows cuts or refuses longer ones.
const MOST_CHARS: usize = 2000;
const ALWAYS: &[&str] = &["http", "https", "mailto", "tel", "sms"];
/// These can run code, open local files or install something, also when the PC has them registered.
const REFUSED: &[&str] = &[
    "javascript", "data", "vbscript", "file", "blob", "about", "view-source", "ms-msdt", "search-ms", "search",
    "shell", "ms-officecmd", "ms-appinstaller", "ms-cxh", "ms-cxh-full", "ms-its", "its", "mk", "mhtml", "res",
    "jar", "hcp", "ldap", "telnet", "rlogin", "tn3270", "shortcuts", "applescript",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Ready to open, always with its scheme.
    pub url: String,
    /// In small letters.
    pub scheme: String,
    /// http or https, so it opens in a browser tab.
    pub is_web: bool,
}

/// The errors are written for the AI.
pub fn check(link: &str) -> Result<Link> {
    check_with(link, registered)
}

fn check_with(link: &str, registered: impl Fn(&str) -> bool) -> Result<Link> {
    let link = link.trim();
    ensure!(!link.is_empty(), "The link is empty.");
    let head = link.split([':', '/', '?', '#']).next().unwrap_or("");
    ensure!(!head.chars().any(char::is_control), "The link starts with characters that do not belong there.");

    let (scheme, rest) = match split_scheme(link) {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest.to_string()),
        None => ("https".to_string(), format!("//{}", link.trim_start_matches("//"))),
    };
    ensure!(scheme.len() > 1, "That is a file path, not a link. Use open_path.");
    ensure!(scheme != "file", "File links are not opened. Use open_path with the path.");
    ensure!(!REFUSED.contains(&scheme.as_str()), "Links with {scheme}: are not opened, they can run things.");
    ensure!(
        ALWAYS.contains(&scheme.as_str()) || registered(&scheme),
        "No app here opens {scheme}: links. Use the web page or open_app instead."
    );

    let is_web = matches!(scheme.as_str(), "http" | "https");
    let line_break = if scheme == "mailto" { "%0D%0A" } else { "%0A" };
    let rest = if is_web {
        let Some(after) = rest.strip_prefix("//") else { bail!("A web link starts with {scheme}://") };
        // The site name stays as it is.
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        let (site, tail) = after.split_at(end);
        let odd = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '"' | '<' | '>');
        ensure!(!site.is_empty() && !site.contains(odd), "The link has no proper site name.");
        format!("//{site}{}", encode(tail, line_break))
    } else {
        encode(&rest, line_break)
    };
    let url = format!("{scheme}:{rest}");
    // Counted after encoding, which makes other alphabets several times longer.
    let chars = url.chars().count();
    ensure!(
        chars <= MOST_CHARS,
        "The link has {chars} characters, the limit is {MOST_CHARS}. Open it without the long text and paste that after."
    );
    Ok(Link { url, scheme, is_web })
}

fn is_scheme(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `None` for an address without one, such as `example.com` or `localhost:3000`.
fn split_scheme(link: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = link.split_once(':')?;
    let port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let is_site = (scheme.contains('.') || scheme.eq_ignore_ascii_case("localhost"))
        && !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit());
    (is_scheme(scheme) && !is_site).then_some((scheme, rest))
}

/// Encodes what may not stand raw in a link. What is encoded already stays. A raw quote could end the
/// link early and hand the rest to the app as its own options.
fn encode(text: &str, line_break: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    for (i, &b) in bytes.iter().enumerate() {
        let encoded_already = || bytes.get(i + 1..i + 3).is_some_and(|two| two.iter().all(u8::is_ascii_hexdigit));
        match b {
            b'\n' => out.push_str(line_break),
            b'%' if encoded_already() => out.push('%'),
            b'%' | b'"' | b'<' | b'>' | b'`' | b'\\' | 0..=b' ' | 0x7f..=0xff => {
                out.push('%');
                out.push(HEX[usize::from(b >> 4)] as char);
                out.push(HEX[usize::from(b & 15)] as char);
            }
            _ => out.push(b as char),
        }
    }
    out
}

/// Whether an app on this PC opens links with this scheme.
#[cfg(windows)]
pub fn registered(scheme: &str) -> bool {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CLASSES_ROOT, KEY_QUERY_VALUE,
    };
    if !is_scheme(scheme) {
        return false;
    }
    let key: Vec<u16> = scheme.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = HKEY::default();
    // The value is usually empty, it only has to be there.
    unsafe {
        if RegOpenKeyExW(HKEY_CLASSES_ROOT, PCWSTR(key.as_ptr()), 0, KEY_QUERY_VALUE, &mut hkey).is_err() {
            return false;
        }
        let found = RegQueryValueExW(hkey, w!("URL Protocol"), None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        found
    }
}

/// Whether an app on this computer opens links with this scheme.
#[cfg(not(windows))]
pub fn registered(scheme: &str) -> bool {
    const KNOWN: &[&str] = &["http", "https", "mailto", "tel", "sms", "facetime", "maps", "x-apple.systempreferences"];
    KNOWN.iter().any(|known| known.eq_ignore_ascii_case(scheme))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(link: &str) -> String {
        check_with(link, |s| matches!(s, "ms-settings" | "spotify" | "com.example.app")).unwrap().url
    }

    /// Everything counts as registered, so only the refusals are tested.
    fn error(link: &str) -> String {
        check_with(link, |_| true).unwrap_err().to_string()
    }

    #[test]
    fn good_links_pass_unchanged() {
        for link in [
            "https://example.com/a?b=c%20d&e=f+g#h",
            "http://localhost:3000/",
            "mailto:a@example.com?subject=Hi",
            "tel:+4912345",
            "sms:12345",
            "ms-settings:bluetooth",
            "spotify:track:1a2b",
            "com.example.app://open",
        ] {
            assert_eq!(url(link), link);
        }
    }

    #[test]
    fn scheme_and_web_are_told() {
        let link = check(" HTTPS://Example.com ").unwrap();
        assert_eq!(link, Link { url: "https://Example.com".into(), scheme: "https".into(), is_web: true });
        assert!(!check("mailto:a@example.com").unwrap().is_web);
    }

    #[test]
    fn addresses_without_a_scheme_are_web_pages() {
        assert_eq!(url("example.com/a?t=1:2"), "https://example.com/a?t=1:2");
        assert_eq!(url("example.com:8080/a"), "https://example.com:8080/a");
        assert_eq!(url("localhost:3000"), "https://localhost:3000");
        assert_eq!(url("//example.com"), "https://example.com");
    }

    #[test]
    fn text_is_encoded_once() {
        assert_eq!(url("https://a.com/?q=é b"), "https://a.com/?q=%C3%A9%20b");
        assert_eq!(url("https://a.com/?q=%C3%A9%20b"), "https://a.com/?q=%C3%A9%20b");
        assert_eq!(url("https://a.com/?q=50% off%"), "https://a.com/?q=50%25%20off%25");
        assert_eq!(url("https://a.com/?q=%é"), "https://a.com/?q=%25%C3%A9");
        assert_eq!(url("https://a.com/?q=a\r\nb\nc"), "https://a.com/?q=a%0Ab%0Ac");
        assert_eq!(url("mailto:a@b.com?body=Hi\nyou"), "mailto:a@b.com?body=Hi%0D%0Ayou");
        assert_eq!(url("spotify:search:a\" --b \\"), "spotify:search:a%22%20--b%20%5C");
        let once = url("mailto:a@b.com?body=ä \"x\"\n100%");
        assert_eq!(url(&once), once);
    }

    #[test]
    fn site_names_in_other_alphabets_stay() {
        assert_eq!(url("https://münchen.de/straße"), "https://münchen.de/stra%C3%9Fe");
    }

    #[test]
    fn links_that_run_things_are_refused() {
        for link in ["javascript:alert(1)", "JavaScript:alert(1)", "data:text/html,a", "vbscript:a", "ms-msdt:/id", "search-ms:query=a", "shell:startup"] {
            assert!(error(link).contains("can run things"), "{link}");
        }
        assert!(error("file:///C:/a.exe").contains("open_path"));
        assert!(error("C:\\a.exe").contains("open_path"));
        assert!(error("java\nscript:alert(1)").contains("do not belong"));
        assert!(error("\u{1}javascript:alert(1)").contains("do not belong"));
    }

    #[test]
    fn broken_links_are_refused() {
        assert!(check("  ").is_err());
        for link in ["https:example.com", "https://", "hello world", "\\\\server\\share", "https://a.com\\@b.com/", "/etc/hosts"] {
            assert!(check_with(link, |_| true).is_err(), "{link}");
        }
        assert!(check_with("nosuchapp:a", |_| false).unwrap_err().to_string().contains("nosuchapp"));
    }

    #[test]
    fn long_links_are_refused_with_a_way_out() {
        assert!(check(&format!("https://a.com/?q={}", "a".repeat(1983))).is_ok());
        assert!(error(&format!("https://a.com/?q={}", "a".repeat(1984))).contains("paste"));
        assert!(error(&format!("https://a.com/?q={}", "é".repeat(400))).contains("paste"));
    }

    #[test]
    fn registered_takes_only_real_scheme_names() {
        assert!(!registered("") && !registered("a\\b") && !registered("no-such-scheme-here"));
    }
}
