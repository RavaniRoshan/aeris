p = 'crates/html/src/lib.rs'
s = open(p).read()

def rep(old, new):
    global s
    assert old in s, old[:60]
    s = s.replace(old, new)

rep('const RAW: &[&str] = &["script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes", "noscript", "plaintext"];', r'''mod entities;

/// Elements whose content the tree builder switches to a non-data tokenizer state.
/// Deviation: decided by tag name in the tokenizer, which is only correct in the HTML namespace
/// (foreign content is unsupported). `noscript` is not listed because scripting is disabled.
const RCDATA: &[&str] = &["title", "textarea"];
const RAWTEXT: &[&str] = &["style", "xmp", "iframe", "noembed", "noframes"];

const C1: [(u32, u32); 27] = [
    (0x80, 0x20AC), (0x82, 0x201A), (0x83, 0x0192), (0x84, 0x201E), (0x85, 0x2026), (0x86, 0x2020), (0x87, 0x2021),
    (0x88, 0x02C6), (0x89, 0x2030), (0x8A, 0x0160), (0x8B, 0x2039), (0x8C, 0x0152), (0x8E, 0x017D), (0x91, 0x2018),
    (0x92, 0x2019), (0x93, 0x201C), (0x94, 0x201D), (0x95, 0x2022), (0x96, 0x2013), (0x97, 0x2014), (0x98, 0x02DC),
    (0x99, 0x2122), (0x9A, 0x0161), (0x9B, 0x203A), (0x9C, 0x0153), (0x9E, 0x017E), (0x9F, 0x0178),
];

/// Decode a character reference starting at `c[i] == '&'`. Returns (decoded text, next index).
fn charref(c: &[char], i: usize, in_attr: bool) -> (String, usize) {
    let n = c.len();
    match c.get(i + 1).copied() {
        Some('#') => {
            let mut j = i + 2;
            let hex = matches!(c.get(j), Some('x' | 'X'));
            if hex {
                j += 1;
            }
            let start = j;
            let mut v: u32 = 0;
            while j < n && (if hex { c[j].is_ascii_hexdigit() } else { c[j].is_ascii_digit() }) {
                let d = c[j].to_digit(16).unwrap_or(0);
                v = v.saturating_mul(if hex { 16 } else { 10 }).saturating_add(d).min(0x11_0000);
                j += 1;
            }
            if j == start {
                return (c[i..j].iter().collect(), j);
            }
            if c.get(j) == Some(&';') {
                j += 1;
            }
            let v = if let Some((_, r)) = C1.iter().find(|(k, _)| *k == v) { *r } else { v };
            let ch = if v == 0 { '\u{FFFD}' } else { char::from_u32(v).unwrap_or('\u{FFFD}') };
            (ch.to_string(), j)
        }
        Some(a) if a.is_ascii_alphanumeric() => {
            let mut end = i + 1;
            while end < n && end - i <= 32 && c[end].is_ascii_alphanumeric() {
                end += 1;
            }
            if end < n && c[end] == ';' {
                end += 1;
            }
            let cand: String = c[i + 1..end].iter().collect();
            for len in (1..=cand.len()).rev() {
                let name = &cand[..len];
                if let Ok(k) = entities::ENTITIES.binary_search_by(|(e, _)| (*e).cmp(name)) {
                    let next = i + 1 + len;
                    let semi = name.ends_with(';');
                    if in_attr && !semi && c.get(next).is_some_and(|x| *x == '=' || x.is_ascii_alphanumeric()) {
                        return (c[i..next].iter().collect(), next);
                    }
                    return (entities::ENTITIES[k].1.to_string(), next);
                }
            }
            ("&".into(), i + 1)
        }
        _ => ("&".into(), i + 1),
    }
}

/// Does `c[i..]` start with `</name` (ASCII case-insensitive) followed by whitespace, '/' or '>'?
fn end_tag_at(c: &[char], i: usize, name: &str) -> bool {
    if c.get(i) != Some(&'<') || c.get(i + 1) != Some(&'/') {
        return false;
    }
    let k = name.len();
    if c.len() < i + 2 + k + 1 {
        return false;
    }
    starts_ci(c, i + 2, name) && matches!(c[i + 2 + k], '\t' | '\n' | '\x0c' | ' ' | '/' | '>')
}

fn starts_ci(c: &[char], i: usize, s: &str) -> bool {
    let k = s.chars().count();
    i + k <= c.len() && c[i..i + k].iter().zip(s.chars()).all(|(a, b)| a.eq_ignore_ascii_case(&b))
}

/// Scan raw content starting at `i` for element `name`. Returns (text, index of the end tag or EOF).
fn raw_content(c: &[char], mut i: usize, name: &str) -> (String, usize) {
    let mut s = String::new();
    let n = c.len();
    if name == "plaintext" {
        return (c[i..].iter().map(|x| fix(*x)).collect(), n);
    }
    let rc = RCDATA.contains(&name);
    // Script data escape states (WHATWG 13.2.5.15-13.2.5.31), collapsed into three.
    #[derive(PartialEq)]
    enum Sc {
        Normal,
        Esc,
        Dbl,
    }
    let mut sc = Sc::Normal;
    while i < n {
        if name == "script" {
            match sc {
                Sc::Normal | Sc::Esc if end_tag_at(c, i, "script") => return (s, i),
                Sc::Normal if c[i..].starts_with(&['<', '!', '-', '-']) => {
                    s.push_str("<!");
                    i += 2;
                    sc = Sc::Esc;
                    continue;
                }
                Sc::Esc | Sc::Dbl if c[i..].starts_with(&['-', '-', '>']) => {
                    s.push_str("-->");
                    i += 3;
                    sc = Sc::Normal;
                    continue;
                }
                Sc::Esc
                    if c[i] == '<'
                        && starts_ci(c, i + 1, "script")
                        && c.get(i + 7).is_some_and(|x| is_ws(*x) || *x == '/' || *x == '>') =>
                {
                    s.extend(c[i..i + 7].iter());
                    i += 7;
                    sc = Sc::Dbl;
                    continue;
                }
                Sc::Dbl if end_tag_at(c, i, "script") => {
                    s.extend(c[i..i + 8].iter());
                    i += 8;
                    sc = Sc::Esc;
                    continue;
                }
                _ => {}
            }
        } else if end_tag_at(c, i, name) {
            return (s, i);
        }
        if rc && c[i] == '&' {
            let (d, ni) = charref(c, i, false);
            s.push_str(&d);
            i = ni;
            continue;
        }
        s.push(fix(c[i]));
        i += 1;
    }
    (s, n)
}''')

rep('''        if ch == '&' {
            return Err(Error::Unsupported("character references"));
        }''', '''        if ch == '&' {
            let (d, ni) = charref(&c, i, false);
            text.push_str(&d);
            i = ni;
            continue;
        }''')

rep('''                        if let Token::StartTag { name, .. } = &tok {
                            if RAW.contains(&name.as_str()) {
                                return Err(Error::Unsupported("script/style/textarea/title raw text states"));
                            }
                        }
                        out.push(tok)?;
                        i = ni;''', '''                        let raw = match &tok {
                            Token::StartTag { name, .. }
                                if RCDATA.contains(&name.as_str())
                                    || RAWTEXT.contains(&name.as_str())
                                    || name == "script"
                                    || name == "plaintext" =>
                            {
                                Some(name.clone())
                            }
                            _ => None,
                        };
                        out.push(tok)?;
                        i = ni;
                        if let Some(name) = raw {
                            let (s, ni) = raw_content(&c, i, &name);
                            if s.len() > limits.max_token_len {
                                return Err(Error::LimitExceeded("token length"));
                            }
                            if !s.is_empty() {
                                out.push(Token::Text(s))?;
                            }
                            i = ni;
                        }''')

rep('''                let q = c[i];
                i += 1;
                while i < n && c[i] != q {
                    val.push(fix(c[i]));
                    i += 1;
                }''', '''                let q = c[i];
                i += 1;
                while i < n && c[i] != q {
                    if c[i] == '&' {
                        let (d, ni) = charref(c, i, true);
                        val.push_str(&d);
                        i = ni;
                        continue;
                    }
                    val.push(fix(c[i]));
                    i += 1;
                }''')

rep('''                while i < n && !is_ws(c[i]) && c[i] != '>' {
                    val.push(fix(c[i]));
                    i += 1;
                }
            }
            if val.contains('&') {
                return Err(Error::Unsupported("character references"));
            }''', '''                while i < n && !is_ws(c[i]) && c[i] != '>' {
                    if c[i] == '&' {
                        let (d, ni) = charref(c, i, true);
                        val.push_str(&d);
                        i = ni;
                        continue;
                    }
                    val.push(fix(c[i]));
                    i += 1;
                }
            }''')
open(p, 'w').write(s)
