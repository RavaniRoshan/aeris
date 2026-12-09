//! HTTP cookies (RFC 6265bis subset): parsing `Set-Cookie`, storage with Domain/Path/
//! Secure/HttpOnly/SameSite/Expires/Max-Age, retrieval for requests and `document.cookie`.
//!
//! Deviations (documented in implementation-status):
//! - No Public Suffix List (not available offline): a `Domain` attribute is accepted only if
//!   it domain-matches the request host and is not a single label (other than `localhost`);
//!   for IP-address hosts only host-only cookies are stored. "Same site" is approximated as
//!   same scheme and host (stricter than registrable-domain matching).
//! - Limits: 4096 bytes per name+value, 50 cookies per host, 3000 total (oldest evicted).
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Lowercase host (host-only) or domain (without a leading dot).
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    /// Unix seconds; None for session cookies.
    pub expires: Option<i64>,
    pub created: u64,
}

/// The request's context for SameSite enforcement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// Same-site request (or no initiator, e.g. typed navigation).
    SameSite,
    /// Cross-site top-level navigation with a safe method (Lax cookies are sent).
    CrossSiteNavigation,
    /// Cross-site subresource request (only SameSite=None cookies are sent).
    CrossSite,
}

pub const MAX_COOKIE_BYTES: usize = 4096;
pub const MAX_PER_HOST: usize = 50;
pub const MAX_TOTAL: usize = 3000;

#[derive(Debug, Default)]
pub struct CookieJar {
    pub cookies: Vec<Cookie>,
    seq: u64,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn is_ip(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[')
}

fn domain_match(host: &str, domain: &str) -> bool {
    host == domain || (!is_ip(host) && host.ends_with(&format!(".{domain}")))
}

/// RFC 6265 5.1.4 default-path.
fn default_path(url: &Url) -> String {
    let p = url.path();
    match p.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => p[..i].to_string(),
    }
}

fn path_match(req: &str, cookie: &str) -> bool {
    req == cookie
        || (req.starts_with(cookie)
            && (cookie.ends_with('/') || req[cookie.len()..].starts_with('/')))
}

/// Same-site approximation: same scheme and host.
pub fn same_site(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme() && a.host_str() == b.host_str()
}

/// Parse an HTTP date (IMF-fixdate and the RFC 6265 lenient algorithm's common forms).
fn parse_date(s: &str) -> Option<i64> {
    let months = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let (mut day, mut month, mut year, mut time) = (None, None, None, None);
    for tok in s.split(|c: char| !c.is_ascii_alphanumeric() && c != ':') {
        if tok.is_empty() {
            continue;
        }
        if time.is_none() && tok.contains(':') {
            let p: Vec<i64> = tok.split(':').filter_map(|x| x.parse().ok()).collect();
            if p.len() == 3 {
                time = Some((p[0], p[1], p[2]));
                continue;
            }
        }
        let lower = tok.to_ascii_lowercase();
        if month.is_none() {
            if let Some(m) = months.iter().position(|m| lower.starts_with(m)) {
                month = Some(m as i64 + 1);
                continue;
            }
        }
        if let Ok(n) = tok.parse::<i64>() {
            if day.is_none() && tok.len() <= 2 {
                day = Some(n);
            } else if year.is_none() {
                year = Some(match n {
                    0..=69 => n + 2000,
                    70..=99 => n + 1900,
                    n => n,
                });
            }
        }
    }
    let (d, m, y, (hh, mm, ss)) = (day?, month?, year?, time?);
    if !(1..=31).contains(&d) || y < 1601 || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hh * 3600 + mm * 60 + ss)
}

impl CookieJar {
    pub fn new() -> CookieJar {
        CookieJar::default()
    }

    fn purge(&mut self) {
        let t = now();
        self.cookies.retain(|c| c.expires.is_none_or(|e| e > t));
    }

    /// Store a cookie from a `Set-Cookie` header (or a `document.cookie` assignment when
    /// `from_script`, which cannot set or overwrite HttpOnly cookies). Returns true if stored
    /// (or deleted by an expired cookie).
    pub fn set(&mut self, url: &Url, header: &str, from_script: bool) -> bool {
        let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
            return false;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        let mut parts = header.split(';');
        let pair = parts.next().unwrap_or("");
        let (name, value) = match pair.split_once('=') {
            Some((n, v)) => (n.trim(), v.trim()),
            None => ("", pair.trim()),
        };
        if name.is_empty() && value.is_empty() {
            return false;
        }
        if name.len() + value.len() > MAX_COOKIE_BYTES
            || name.chars().chain(value.chars()).any(|c| c.is_control())
        {
            return false;
        }
        let mut c = Cookie {
            name: name.to_string(),
            value: value.to_string(),
            domain: host.clone(),
            host_only: true,
            path: default_path(url),
            secure: false,
            http_only: false,
            same_site: SameSite::Lax,
            expires: None,
            created: 0,
        };
        let mut max_age: Option<i64> = None;
        let mut expires: Option<i64> = None;
        let mut same_site_set = false;
        for attr in parts {
            let (k, v) = match attr.split_once('=') {
                Some((k, v)) => (k.trim().to_ascii_lowercase(), v.trim()),
                None => (attr.trim().to_ascii_lowercase(), ""),
            };
            match k.as_str() {
                "expires" => expires = parse_date(v).or(expires),
                "max-age" => {
                    if let Ok(n) = v.parse::<i64>() {
                        max_age = Some(n);
                    }
                }
                "domain" => {
                    let d = v.trim_start_matches('.').to_ascii_lowercase();
                    if d.is_empty() {
                        continue;
                    }
                    if !domain_match(&host, &d) {
                        return false;
                    }
                    // Without a PSL: refuse single-label domains (e.g. "com") and IP hosts.
                    if is_ip(&host) && d != host {
                        return false;
                    }
                    if !d.contains('.') && d != "localhost" && d != host {
                        return false;
                    }
                    if d != host || !is_ip(&host) {
                        c.domain = d;
                        c.host_only = false;
                    }
                }
                "path" => {
                    if v.starts_with('/') {
                        c.path = v.to_string();
                    }
                }
                "secure" => c.secure = true,
                "httponly" => c.http_only = true,
                "samesite" => {
                    same_site_set = true;
                    c.same_site = match v.to_ascii_lowercase().as_str() {
                        "strict" => SameSite::Strict,
                        "none" => SameSite::None,
                        _ => SameSite::Lax,
                    }
                }
                _ => {}
            }
        }
        let _ = same_site_set;
        // Secure cookies only from secure origins (loopback http counts as potentially
        // trustworthy per Secure Contexts, so it may set them too).
        let trustworthy = url.scheme() == "https"
            || matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
            || host.ends_with(".localhost");
        if c.secure && !trustworthy {
            return false;
        }
        // SameSite=None requires Secure (RFC 6265bis 5.5).
        if c.same_site == SameSite::None && !c.secure {
            return false;
        }
        // Cookie prefixes.
        if c.name.starts_with("__Secure-") && !c.secure {
            return false;
        }
        if c.name.starts_with("__Host-") && (!c.secure || !c.host_only || c.path != "/") {
            return false;
        }
        if from_script && c.http_only {
            return false;
        }
        c.expires = match max_age {
            Some(n) if n <= 0 => Some(i64::MIN),
            Some(n) => Some(now().saturating_add(n)),
            None => expires,
        };
        let existing = self
            .cookies
            .iter()
            .position(|o| o.name == c.name && o.domain == c.domain && o.path == c.path);
        if let Some(i) = existing {
            if from_script && self.cookies[i].http_only {
                return false;
            }
            c.created = self.cookies[i].created;
            self.cookies.remove(i);
        } else {
            self.seq += 1;
            c.created = self.seq;
        }
        if c.expires.is_some_and(|e| e <= now()) {
            return true; // deletion
        }
        self.cookies.push(c);
        // Limits: evict the oldest per host, then globally.
        let host_count =
            |j: &CookieJar, d: &str| j.cookies.iter().filter(|x| x.domain == d).count();
        let d = self.cookies.last().unwrap().domain.clone();
        while host_count(self, &d) > MAX_PER_HOST {
            let i = self
                .cookies
                .iter()
                .enumerate()
                .filter(|(_, x)| x.domain == d)
                .min_by_key(|(_, x)| x.created)
                .map(|(i, _)| i)
                .unwrap();
            self.cookies.remove(i);
        }
        while self.cookies.len() > MAX_TOTAL {
            let i = (0..self.cookies.len())
                .min_by_key(|i| self.cookies[*i].created)
                .unwrap();
            self.cookies.remove(i);
        }
        true
    }

    /// The `Cookie` header value (or `document.cookie` string when `for_script`).
    pub fn get(&mut self, url: &Url, ctx: Context, for_script: bool) -> String {
        self.purge();
        let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
            return String::new();
        };
        let secure_ok = url.scheme() == "https"
            || matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
            || host.ends_with(".localhost");
        let mut list: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| {
                (if c.host_only {
                    host == c.domain
                } else {
                    domain_match(&host, &c.domain)
                }) && path_match(url.path(), &c.path)
                    && (!c.secure || secure_ok)
                    && !(for_script && c.http_only)
                    && match ctx {
                        Context::SameSite => true,
                        Context::CrossSiteNavigation => c.same_site != SameSite::Strict,
                        Context::CrossSite => c.same_site == SameSite::None,
                    }
            })
            .collect();
        // Longer paths first, then earlier creation (RFC 6265 5.4 step 2).
        list.sort_by(|a, b| {
            b.path
                .len()
                .cmp(&a.path.len())
                .then(a.created.cmp(&b.created))
        });
        list.iter()
            .map(|c| {
                if c.name.is_empty() {
                    c.value.clone()
                } else {
                    format!("{}={}", c.name, c.value)
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Persistent (non-session) cookies serialized one per line (tab-separated fields).
    pub fn serialize(&mut self) -> String {
        self.purge();
        let mut out = String::new();
        for c in self.cookies.iter().filter(|c| c.expires.is_some()) {
            let ss = match c.same_site {
                SameSite::Strict => "strict",
                SameSite::Lax => "lax",
                SameSite::None => "none",
            };
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                c.domain,
                c.host_only as u8,
                c.path,
                c.secure as u8,
                c.http_only as u8,
                ss,
                c.expires.unwrap(),
                c.name,
                c.value
            ));
        }
        out
    }

    pub fn deserialize(s: &str) -> CookieJar {
        let mut j = CookieJar::new();
        for line in s.lines() {
            let f: Vec<&str> = line.splitn(9, '\t').collect();
            if f.len() != 9 {
                continue;
            }
            j.seq += 1;
            let ss = match f[5] {
                "strict" => SameSite::Strict,
                "none" => SameSite::None,
                _ => SameSite::Lax,
            };
            if let Ok(exp) = f[6].parse::<i64>() {
                j.cookies.push(Cookie {
                    domain: f[0].into(),
                    host_only: f[1] == "1",
                    path: f[2].into(),
                    secure: f[3] == "1",
                    http_only: f[4] == "1",
                    same_site: ss,
                    expires: Some(exp),
                    name: f[7].into(),
                    value: f[8].into(),
                    created: j.seq,
                });
            }
        }
        j.purge();
        j
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn set_get_attributes() {
        let mut j = CookieJar::new();
        let a = u("http://localhost:8000/app/page");
        assert!(j.set(&a, "sid=1; Path=/; HttpOnly", false));
        assert!(j.set(&a, "theme=dark", false)); // default path /app
        assert!(j.set(&a, "x=1; Max-Age=0", false)); // immediately expired
        assert!(
            !j.set(&a, "h=1; HttpOnly", true),
            "script cannot set HttpOnly"
        );
        assert!(
            !j.set(&a, "sid=2; Path=/", true),
            "script cannot overwrite an HttpOnly cookie"
        );
        assert_eq!(j.get(&a, Context::SameSite, false), "theme=dark; sid=1");
        assert_eq!(j.get(&a, Context::SameSite, true), "theme=dark");
        assert_eq!(
            j.get(&u("http://localhost:8000/other"), Context::SameSite, false),
            "sid=1"
        );
        // Cross-site: Lax cookies only on navigation, never on subresources.
        assert_eq!(j.get(&a, Context::CrossSite, false), "");
        assert_eq!(
            j.get(&a, Context::CrossSiteNavigation, false),
            "theme=dark; sid=1"
        );
        // Domain rules without a PSL.
        let ip = u("http://127.0.0.1/");
        assert!(!j.set(&ip, "d=1; Domain=0.0.1", false));
        assert!(!j.set(&u("http://a.example.test/"), "d=1; Domain=test", false));
        assert!(j.set(
            &u("http://a.example.test/"),
            "d=1; Domain=example.test",
            false
        ));
        assert_eq!(
            j.get(&u("http://b.example.test/"), Context::SameSite, false),
            "d=1"
        );
        assert!(!j.set(
            &u("http://a.example.test/"),
            "d=1; Domain=other.test",
            false
        ));
        // SameSite=None requires Secure; __Host- prefix rules.
        assert!(!j.set(&a, "n=1; SameSite=None", false));
        assert!(j.set(&a, "n=1; SameSite=None; Secure", false));
        assert!(!j.set(&a, "__Host-x=1; Secure; Path=/app", false));
        assert!(j.set(&a, "__Host-x=1; Secure; Path=/", false));
        // Expires.
        assert!(j.set(&a, "old=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT", false));
        assert!(!j.get(&a, Context::SameSite, false).contains("old="));
        assert!(j.set(&a, "keep=1; Expires=Fri, 01 Jan 2100 00:00:00 GMT", false));
        let s = j.serialize();
        let mut k = CookieJar::deserialize(&s);
        assert_eq!(
            k.get(&a, Context::SameSite, false),
            "keep=1",
            "only persistent cookies persist"
        );
        assert_eq!(parse_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
    }
}
