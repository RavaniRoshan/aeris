//! Browser UI helpers: key mapping, address input parsing, and the trusted chrome markup
//! (tab strip and toolbar), rendered by the engine in the browser process from escaped data.
use aeris_platform::Key;

/// Height of the browser chrome (tab strip + toolbar) in px.
pub const CHROME_H: u32 = 72;
const TAB_W: u32 = 180;

/// DOM `key`/`code` values (UI Events KeyboardEvent) for an X keysym; None if unmapped.
pub fn dom_key(k: Key) -> Option<(String, String)> {
    let sym = keysym(k);
    let named = |k: &str| Some((k.to_string(), k.to_string()));
    match sym {
        0xff0d => named("Enter"),
        0xff08 => named("Backspace"),
        0xff09 | 0xfe20 => named("Tab"),
        0xff1b => named("Escape"),
        0xffff => named("Delete"),
        0xff51 => named("ArrowLeft"),
        0xff52 => named("ArrowUp"),
        0xff53 => named("ArrowRight"),
        0xff54 => named("ArrowDown"),
        0xff50 => named("Home"),
        0xff57 => named("End"),
        0xff55 => named("PageUp"),
        0xff56 => named("PageDown"),
        0xffe1 => Some(("Shift".into(), "ShiftLeft".into())),
        0xffe2 => Some(("Shift".into(), "ShiftRight".into())),
        0xffe3 => Some(("Control".into(), "ControlLeft".into())),
        0xffe4 => Some(("Control".into(), "ControlRight".into())),
        0xffe9 => Some(("Alt".into(), "AltLeft".into())),
        0xffea => Some(("Alt".into(), "AltRight".into())),
        0xffbe..=0xffc9 => named(&format!("F{}", sym - 0xffbe + 1)),
        0x20 => Some((" ".into(), "Space".into())),
        0x21..=0xff => {
            let c = char::from_u32(sym)?;
            let code = if c.is_ascii_alphabetic() {
                format!("Key{}", c.to_ascii_uppercase())
            } else if c.is_ascii_digit() {
                format!("Digit{c}")
            } else {
                String::new()
            };
            Some((c.to_string(), code))
        }
        // Unicode keysyms (0x01000000 + code point).
        0x0100_0100..=0x0110_ffff => Some((
            char::from_u32(sym - 0x0100_0000)?.to_string(),
            String::new(),
        )),
        _ => None,
    }
}

pub fn keysym(k: Key) -> u32 {
    match k {
        Key::Escape => 0xff1b,
        Key::Up => 0xff52,
        Key::Down => 0xff54,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::Space => 0x20,
        Key::Q => 0x71,
        Key::R => 0x72,
        Key::Other(s) => s,
    }
}

/// A printable character typed (for text fields), if any.
pub fn typed_char(k: Key) -> Option<char> {
    match dom_key(k) {
        Some((key, _)) if key.chars().count() == 1 => {
            key.chars().next().filter(|c| !c.is_control())
        }
        _ => None,
    }
}

/// Interpret address bar input: URL, local path, or host[:port][/path] (http assumed).
pub fn resolve_input(text: &str) -> Result<aeris_net::Url, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("Type an address or a local file path.".into());
    }
    if t == "aeris:memory" {
        return aeris_net::parse_url(t, None).map_err(|e| e.to_string());
    }
    if let Ok(u) = aeris_net::parse_url(t, None) {
        if matches!(u.scheme(), "http" | "https" | "file" | "data") {
            return Ok(u);
        }
    }
    if t.starts_with('/') || t.starts_with("./") || t.starts_with("../") || t.starts_with("~/") {
        let p = match t.strip_prefix("~/") {
            Some(rest) => {
                std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest)
            }
            None => std::path::PathBuf::from(t),
        };
        return aeris_net::file_url_for(&p).map_err(|e| format!("Cannot open {t}: {e}"));
    }
    // An existing local path wins over a host name ("docs/a.html" is a file if it exists).
    if std::path::Path::new(t).exists() {
        return aeris_net::file_url_for(std::path::Path::new(t))
            .map_err(|e| format!("Cannot open {t}: {e}"));
    }
    let hostish = !t.contains(char::is_whitespace)
        && (t.contains('.') || t.starts_with("localhost") || t.contains(':'));
    if hostish {
        return aeris_net::parse_url(&format!("http://{t}"), None).map_err(|e| e.to_string());
    }
    Err("Searching is not available (Aeris has no search provider and is offline).".into())
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Security/origin label shown before the URL (online-gate requirement: UI origin display).
pub fn origin_label(u: Option<&aeris_net::Url>) -> (&'static str, &'static str) {
    match u.map(|u| u.scheme()) {
        Some("https") => ("Loopback (TLS)", "#176C65"),
        Some("http") => ("Not secure", "#A33"),
        Some("file") => ("Local file", "#555"),
        Some("data") => ("Data URL", "#555"),
        _ => ("Aeris", "#555"),
    }
}

pub struct TabView<'a> {
    pub title: &'a str,
    pub active: bool,
}

pub struct ChromeView<'a> {
    pub tabs: Vec<TabView<'a>>,
    pub url: Option<&'a aeris_net::Url>,
    /// Address bar text while editing (caret at the end).
    pub editing: Option<&'a str>,
    pub can_back: bool,
    pub can_forward: bool,
    pub loading_error: bool,
    pub bookmarked: bool,
    pub zoom: f32,
}

/// Trusted chrome markup. Every untrusted string (titles, URLs, typed text) is escaped.
pub fn chrome_html(v: &ChromeView, width: u32) -> String {
    let mut tabs = String::new();
    let max_tabs = ((width.saturating_sub(40)) / (TAB_W + 6)).max(1) as usize;
    for (i, t) in v.tabs.iter().enumerate().take(max_tabs) {
        let title = if t.title.is_empty() {
            "Untitled"
        } else {
            t.title
        };
        tabs.push_str(&format!(
            "<span id=tab-{i} style='display:inline-block;width:{w}px;height:20px;margin:6px 0 0 6px;\
             padding:3px 8px;white-space:nowrap;overflow:hidden;background:{bg};color:#17212B'>{}</span>",
            escape(title),
            w = TAB_W - 16,
            bg = if t.active { "#FFFFFF" } else { "#CDD1D6" }
        ));
    }
    let (label, color) = origin_label(v.url);
    let star = if v.bookmarked {
        "<span id=bookmark style='color:#176C65;font-weight:bold'>&#9733;</span>"
    } else {
        "<span id=bookmark style='color:#AAA'>&#9734;</span>"
    };
    let zoom_s = if (v.zoom - 1.0).abs() > f32::EPSILON {
        format!(
            " <span style='color:#555'>{}%</span>",
            (v.zoom * 100.0).round() as u32
        )
    } else {
        String::new()
    };
    let addr = match v.editing {
        Some(text) => format!("{}<span style='color:#176C65'>|</span>", escape(text)),
        None => match v.url {
            Some(u) => escape(u.as_str()),
            None => {
                "<span style='color:#777'>Type a local file path or a loopback URL</span>".into()
            }
        },
    };
    let btn = |id: &str, text: &str, enabled: bool| {
        format!(
            "<span id={id} style='display:inline-block;padding:4px 8px;margin-left:6px;color:{}'>{text}</span>",
            if enabled { "#17212B" } else { "#A0A4A8" }
        )
    };
    format!(
        "<body style='margin:0;font:13px/1.2 sans-serif;background:#DEE1E6'>\
         <div style='height:32px;white-space:nowrap;overflow:hidden'>{tabs}\
         <span id=newtab style='display:inline-block;padding:4px 10px;margin-left:6px'>+</span></div>\
         <div style='height:40px;background:#FFFFFF;display:flex;align-items:center'>\
         {}{}{}\
         <div id=addr style='flex:1;margin:0 10px;height:26px;line-height:26px;padding:0 12px;\
         background:{};white-space:nowrap;overflow:hidden'>\
         <span style='color:{color};font-weight:bold'>{label}</span>&nbsp;&nbsp;{addr}{zoom_s}</div>{star}</div></body>",
        btn("back", "Back", v.can_back),
        btn("fwd", "Forward", v.can_forward),
        btn("reload", "Reload", true),
        if v.editing.is_some() { "#E8F0FE" } else if v.loading_error { "#FCE8E6" } else { "#F1F3F4" },
    )
}

/// Browser-internal page (fixed markup; untrusted data escaped).
pub fn internal_page(title: &str, detail: &str) -> String {
    format!(
        "<title>{}</title><body style='font-family:sans-serif;background:#F7F8FA;color:#17212B;margin:48px'>\
         <h1 style='color:#176C65'>{}</h1><p>{}</p>\
         <p style='color:#555'>F5 reloads. Ctrl+L edits the address. Ctrl+T opens a tab, Ctrl+W closes it, Ctrl+Q quits.</p></body>",
        escape(title),
        escape(title),
        escape(detail)
    )
}

pub fn new_tab_page() -> String {
    "<title>New tab</title><body style='font-family:sans-serif;background:#F7F8FA;color:#17212B;margin:48px'>\
     <h1 style='color:#176C65'>Aeris</h1>\
     <p>Type a local file path (for example <code>/home/me/page.html</code>) or a loopback URL \
     (<code>http://127.0.0.1:8000/</code>) and press Enter.</p>\
     <p style='color:#555'>Internet access is disabled until the online security gate is met.</p></body>"
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_input() {
        assert_eq!(
            resolve_input("http://127.0.0.1:8000/a").unwrap().as_str(),
            "http://127.0.0.1:8000/a"
        );
        assert_eq!(
            resolve_input("localhost:8000").unwrap().as_str(),
            "http://localhost:8000/"
        );
        assert_eq!(
            resolve_input(" example.com/x ").unwrap().as_str(),
            "http://example.com/x"
        );
        assert!(resolve_input("how to cook")
            .unwrap_err()
            .contains("Searching"));
        assert!(resolve_input("").is_err());
        assert!(resolve_input("javascript:alert(1)").is_err());
        let dir = std::env::temp_dir();
        let u = resolve_input(dir.to_str().unwrap()).unwrap();
        assert_eq!(u.scheme(), "file");
    }

    #[test]
    fn chrome_escapes_untrusted_text() {
        let u = aeris_net::parse_url("http://127.0.0.1/<x>", None).unwrap();
        let v = ChromeView {
            tabs: vec![TabView {
                title: "<script>alert(1)</script>",
                active: true,
            }],
            url: Some(&u),
            editing: None,
            can_back: false,
            can_forward: false,
            loading_error: false,
            bookmarked: true,
            zoom: 1.5,
        };
        let h = chrome_html(&v, 800);
        assert!(h.contains("&#9733;"), "bookmarked star shown");
        assert!(h.contains("150%"), "zoom shown");
        assert!(!h.contains("<script>"));
        assert!(h.contains("&lt;script&gt;"));
        assert!(h.contains("Not secure"));
        let v = ChromeView {
            editing: Some("a'b<"),
            ..v
        };
        assert!(chrome_html(&v, 800).contains("a&#39;b&lt;"));
        assert_eq!(typed_char(Key::Other(0x61)), Some('a'));
        assert_eq!(typed_char(Key::Other(0xff0d)), None);
    }
}

#[cfg(test)]
#[test]
fn dump_chrome_for_inspection() {
    if let Some(p) = std::env::var_os("AERIS_DUMP_CHROME") {
        let u = aeris_net::parse_url("http://127.0.0.1:8000/docs/index.html", None).unwrap();
        let v = ChromeView {
            tabs: vec![
                TabView {
                    title: "Aeris docs",
                    active: true,
                },
                TabView {
                    title: "New tab",
                    active: false,
                },
            ],
            url: Some(&u),
            editing: None,
            can_back: true,
            can_forward: false,
            loading_error: false,
            bookmarked: false,
            zoom: 1.0,
        };
        std::fs::write(p, chrome_html(&v, 800)).unwrap();
    }
}
