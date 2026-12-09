//! Character encodings (WHATWG Encoding Standard subset): UTF-8, windows-1252 (which the
//! standard also uses for the "us-ascii", "iso-8859-1" and "latin1" labels), UTF-16LE/BE,
//! label lookup, BOM sniffing, and the HTML encoding sniffing algorithm's prescan
//! (HTML 13.2.3.2) for `<meta charset>` / `<meta http-equiv=content-type>`.
//! Other encodings (Shift_JIS, GBK, EUC-KR, ISO-8859-x other than 1, KOI8, ...) are reported
//! as unsupported rather than mis-decoded.
#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Windows1252,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Windows1252 => "windows-1252",
            Encoding::Utf16Le => "UTF-16LE",
            Encoding::Utf16Be => "UTF-16BE",
        }
    }
}

/// Result of a label lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    Supported(Encoding),
    /// A valid WHATWG label for an encoding we do not implement (its canonical name).
    Unsupported(&'static str),
    Unknown,
}

const UNSUPPORTED: &[(&str, &[&str])] = &[
    (
        "Shift_JIS",
        &[
            "csshiftjis",
            "ms932",
            "ms_kanji",
            "shift-jis",
            "shift_jis",
            "sjis",
            "windows-31j",
            "x-sjis",
        ],
    ),
    ("EUC-JP", &["cseucpkdfmtjapanese", "euc-jp", "x-euc-jp"]),
    ("ISO-2022-JP", &["csiso2022jp", "iso-2022-jp"]),
    (
        "GBK",
        &[
            "chinese",
            "csgb2312",
            "csiso58gb231280",
            "gb2312",
            "gb_2312",
            "gb_2312-80",
            "gbk",
            "iso-ir-58",
            "x-gbk",
        ],
    ),
    ("gb18030", &["gb18030"]),
    (
        "Big5",
        &["big5", "big5-hkscs", "cn-big5", "csbig5", "x-x-big5"],
    ),
    (
        "EUC-KR",
        &[
            "cseuckr",
            "csksc56011987",
            "euc-kr",
            "iso-ir-149",
            "korean",
            "ks_c_5601-1987",
            "ks_c_5601-1989",
            "ksc5601",
            "ksc_5601",
            "windows-949",
        ],
    ),
    ("KOI8-R", &["cskoi8r", "koi", "koi8", "koi8-r", "koi8_r"]),
    ("windows-1251", &["cp1251", "windows-1251", "x-cp1251"]),
    (
        "ISO-8859-2",
        &[
            "csisolatin2",
            "iso-8859-2",
            "iso-ir-101",
            "iso8859-2",
            "iso88592",
            "iso_8859-2",
            "l2",
            "latin2",
        ],
    ),
    (
        "ISO-8859-15",
        &[
            "csisolatin9",
            "iso-8859-15",
            "iso8859-15",
            "iso885915",
            "iso_8859-15",
            "l9",
        ],
    ),
];

/// WHATWG "get an encoding" (labels are trimmed of ASCII whitespace and ASCII-lowercased).
pub fn lookup(label: &str) -> Label {
    let l = label
        .trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r'))
        .to_ascii_lowercase();
    match l.as_str() {
        "unicode-1-1-utf-8" | "unicode11utf8" | "unicode20utf8" | "utf-8" | "utf8"
        | "x-unicode20utf8" => Label::Supported(Encoding::Utf8),
        "ansi_x3.4-1968" | "ascii" | "cp1252" | "cp819" | "csisolatin1" | "ibm819"
        | "iso-8859-1" | "iso-ir-100" | "iso8859-1" | "iso88591" | "iso_8859-1"
        | "iso_8859-1:1987" | "l1" | "latin1" | "us-ascii" | "windows-1252" | "x-cp1252" => {
            Label::Supported(Encoding::Windows1252)
        }
        "csunicode" | "iso-10646-ucs-2" | "ucs-2" | "unicode" | "unicodefeff" | "utf-16"
        | "utf-16le" => Label::Supported(Encoding::Utf16Le),
        "unicodefffe" | "utf-16be" => Label::Supported(Encoding::Utf16Be),
        other => UNSUPPORTED
            .iter()
            .find(|(_, labels)| labels.contains(&other))
            .map(|(n, _)| Label::Unsupported(n))
            .unwrap_or(Label::Unknown),
    }
}

/// windows-1252 bytes 0x80..=0x9F (WHATWG index-windows-1252); other bytes map to U+00xx.
const W1252: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
];

/// BOM sniffing (WHATWG "BOM sniff"): the encoding and the BOM length.
pub fn bom(bytes: &[u8]) -> Option<(Encoding, usize)> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some((Encoding::Utf8, 3))
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        Some((Encoding::Utf16Be, 2))
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        Some((Encoding::Utf16Le, 2))
    } else {
        None
    }
}

/// WHATWG "decode": a BOM overrides `enc`; errors become U+FFFD.
pub fn decode(bytes: &[u8], enc: Encoding) -> String {
    let (enc, skip) = bom(bytes).unwrap_or((enc, 0));
    let b = &bytes[skip..];
    match enc {
        Encoding::Utf8 => String::from_utf8_lossy(b).into_owned(),
        Encoding::Windows1252 => b
            .iter()
            .map(|&x| match x {
                0x80..=0x9F => char::from_u32(W1252[(x - 0x80) as usize] as u32).unwrap(),
                _ => x as char,
            })
            .collect(),
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let units: Vec<u16> = b
                .chunks(2)
                .map(|c| match (c, enc) {
                    ([a, b], Encoding::Utf16Le) => u16::from_le_bytes([*a, *b]),
                    ([a, b], _) => u16::from_be_bytes([*a, *b]),
                    _ => 0xFFFD, // trailing odd byte
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
    }
}

/// HTML encoding sniffing (HTML 13.2.3.2, subset): BOM, then the transport-layer charset,
/// then the `<meta>` prescan of the first 1024 bytes, then a default. The default is UTF-8
/// when the bytes are valid UTF-8, else windows-1252 (the standard leaves the default to
/// the user agent; this mirrors common detector behavior without locale data).
/// Err(name) for a declared encoding we do not support.
pub fn sniff_html(bytes: &[u8], transport: Option<&str>) -> Result<Encoding, String> {
    if let Some((e, _)) = bom(bytes) {
        return Ok(e);
    }
    let check = |label: &str| -> Option<Result<Encoding, String>> {
        match lookup(label) {
            // A meta-declared UTF-16 means UTF-8 (HTML prescan rule).
            Label::Supported(Encoding::Utf16Le | Encoding::Utf16Be) => Some(Ok(Encoding::Utf8)),
            Label::Supported(e) => Some(Ok(e)),
            Label::Unsupported(n) => Some(Err(n.to_string())),
            Label::Unknown => None,
        }
    };
    if let Some(t) = transport {
        match lookup(t) {
            Label::Supported(e) => return Ok(e),
            Label::Unsupported(n) => return Err(n.to_string()),
            Label::Unknown => {}
        }
    }
    if let Some(label) = prescan(&bytes[..bytes.len().min(1024)]) {
        if let Some(r) = check(&label) {
            return r;
        }
    }
    Ok(if std::str::from_utf8(bytes).is_ok() {
        Encoding::Utf8
    } else {
        Encoding::Windows1252
    })
}

/// CSS Syntax 3 "decode bytes": BOM, then `@charset "label";` (UTF-16 labels mean UTF-8),
/// then the environment (referring document) encoding, else UTF-8. Unsupported declared
/// encodings fall back to the environment encoding.
pub fn decode_css(bytes: &[u8], env: Option<Encoding>) -> String {
    if bom(bytes).is_some() {
        return decode(bytes, Encoding::Utf8);
    }
    let mut enc = env.unwrap_or(Encoding::Utf8);
    if let Some(rest) = bytes.strip_prefix(b"@charset \"") {
        if let Some(end) = rest.iter().take(64).position(|c| *c == b'"') {
            if rest.get(end + 1) == Some(&b';') {
                if let Label::Supported(e) = lookup(&String::from_utf8_lossy(&rest[..end])) {
                    enc = match e {
                        Encoding::Utf16Le | Encoding::Utf16Be => Encoding::Utf8,
                        e => e,
                    };
                }
            }
        }
    }
    decode(bytes, enc)
}

/// Encoding from an XML declaration (`<?xml ... encoding="..."?>`), if present.
pub fn xml_declared(bytes: &[u8]) -> Option<Label> {
    let head = &bytes[..bytes.len().min(256)];
    if !head.starts_with(b"<?xml") {
        return None;
    }
    let end = head.windows(2).position(|w| w == b"?>")?;
    let decl = String::from_utf8_lossy(&head[..end]);
    let p = decl.find("encoding")?;
    let rest = decl[p + 8..].trim_start().strip_prefix('=')?.trim_start();
    let q = rest.chars().next()?;
    let v = rest[1..].split(q).next()?;
    Some(lookup(v))
}

/// The `<meta>` prescan (HTML 13.2.3.2 "prescan a byte stream", simplified): returns the
/// declared charset label.
pub fn prescan(b: &[u8]) -> Option<String> {
    let lower: Vec<u8> = b.iter().map(|c| c.to_ascii_lowercase()).collect();
    let mut i = 0;
    while i < lower.len() {
        if lower[i..].starts_with(b"<!--") {
            i = find(&lower, i + 4, b"-->").map_or(lower.len(), |j| j + 3);
            continue;
        }
        if lower[i..].starts_with(b"<meta")
            && lower
                .get(i + 5)
                .is_some_and(|c| c.is_ascii_whitespace() || *c == b'/')
        {
            let end = find(&lower, i, b">").unwrap_or(lower.len());
            let attrs = parse_attrs(&b[i + 5..end]);
            let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
            if let Some(cs) = get("charset") {
                return Some(cs);
            }
            if get("http-equiv").is_some_and(|h| h.eq_ignore_ascii_case("content-type")) {
                if let Some(c) = get("content").and_then(|c| charset_from_content(&c)) {
                    return Some(c);
                }
            }
            i = end;
            continue;
        }
        i += 1;
    }
    None
}

fn find(h: &[u8], from: usize, n: &[u8]) -> Option<usize> {
    h.get(from..)?
        .windows(n.len())
        .position(|w| w == n)
        .map(|p| p + from)
}

fn parse_attrs(b: &[u8]) -> Vec<(String, String)> {
    let s = String::from_utf8_lossy(b);
    let c: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < c.len() {
        while i < c.len() && (c[i].is_whitespace() || c[i] == '/') {
            i += 1;
        }
        let ns = i;
        while i < c.len() && !c[i].is_whitespace() && c[i] != '=' && c[i] != '/' {
            i += 1;
        }
        let name: String = c[ns..i].iter().collect::<String>().to_ascii_lowercase();
        while i < c.len() && c[i].is_whitespace() {
            i += 1;
        }
        let mut val = String::new();
        if i < c.len() && c[i] == '=' {
            i += 1;
            while i < c.len() && c[i].is_whitespace() {
                i += 1;
            }
            if i < c.len() && (c[i] == '"' || c[i] == '\'') {
                let q = c[i];
                i += 1;
                while i < c.len() && c[i] != q {
                    val.push(c[i]);
                    i += 1;
                }
                i += 1;
            } else {
                while i < c.len() && !c[i].is_whitespace() {
                    val.push(c[i]);
                    i += 1;
                }
            }
        }
        if !name.is_empty() && !out.iter().any(|(n, _): &(String, String)| *n == name) {
            out.push((name, val));
        }
    }
    out
}

/// "Algorithm for extracting a character encoding from a meta element" (HTML 2.4.x).
fn charset_from_content(s: &str) -> Option<String> {
    let l = s.to_ascii_lowercase();
    let p = l.find("charset")?;
    let rest = l[p + 7..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let v: String = match rest.chars().next()? {
        q @ ('"' | '\'') => rest[1..].split(q).next()?.to_string(),
        _ => rest
            .split(|c: char| c.is_whitespace() || c == ';')
            .next()?
            .to_string(),
    };
    (!v.is_empty()).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_decoding() {
        assert_eq!(lookup(" Latin1 "), Label::Supported(Encoding::Windows1252));
        assert_eq!(lookup("sjis"), Label::Unsupported("Shift_JIS"));
        assert_eq!(lookup("bogus"), Label::Unknown);
        assert_eq!(
            decode(b"caf\xe9 \x80\x93", Encoding::Windows1252),
            "caf\u{e9} \u{20ac}\u{201c}"
        );
        assert_eq!(decode(b"a\xffb", Encoding::Utf8), "a\u{fffd}b");
        assert_eq!(
            decode(&[0xFF, 0xFE, b'h', 0, b'i', 0], Encoding::Windows1252),
            "hi"
        );
        assert_eq!(
            decode(&[0, b'h', 0xD8, 0x3D, 0xDE, 0x00], Encoding::Utf16Be),
            "h\u{1F600}"
        );
    }

    #[test]
    fn html_sniffing() {
        assert_eq!(
            sniff_html(b"\xEF\xBB\xBFx", Some("windows-1252")),
            Ok(Encoding::Utf8)
        );
        assert_eq!(
            sniff_html(b"x", Some("ISO-8859-1")),
            Ok(Encoding::Windows1252)
        );
        assert_eq!(
            sniff_html(b"<!-- <meta charset=sjis> --><meta charset='latin1'>", None),
            Ok(Encoding::Windows1252)
        );
        assert_eq!(
            sniff_html(
                b"<META HTTP-EQUIV=Content-Type CONTENT=\"text/html; charset=windows-1252\">",
                None
            ),
            Ok(Encoding::Windows1252)
        );
        assert_eq!(
            sniff_html(b"<meta charset=utf-16>", None),
            Ok(Encoding::Utf8)
        );
        assert_eq!(
            sniff_html(b"<meta charset=gb2312>", None),
            Err("GBK".into())
        );
        assert_eq!(sniff_html("caf\u{e9}".as_bytes(), None), Ok(Encoding::Utf8));
        assert_eq!(sniff_html(b"caf\xe9", None), Ok(Encoding::Windows1252));
        assert_eq!(
            decode_css(b"@charset \"latin1\"; a{content:'\xe9'}", None),
            "@charset \"latin1\"; a{content:'\u{e9}'}"
        );
        assert_eq!(decode_css(b"a{}", Some(Encoding::Windows1252)), "a{}");
        assert_eq!(
            xml_declared(b"<?xml version=\"1.0\" encoding='ISO-8859-1'?><a/>"),
            Some(Label::Supported(Encoding::Windows1252))
        );
    }
}
