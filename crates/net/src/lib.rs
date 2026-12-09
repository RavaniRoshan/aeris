//! Aeris network stack (M6, ADR 0010): URL parsing (WHATWG, `url` crate), HTTP/1.1 over TCP
//! and TLS (rustls with the ring provider, Mozilla roots from `webpki-roots`), `data:` URLs and
//! `file:` URLs confined to a root directory.
//!
//! Security policy is enforced here, before any connection:
//! - [`HostPolicy::LoopbackOnly`] (the only policy available while the online gate in plan.md
//!   section 8 is closed): hosts are resolved once, every address must be loopback, and the
//!   connection goes to the checked address (no DNS rebinding between check and connect).
//! - Limits: response header bytes, body bytes (also after decompression), redirects, and an
//!   overall deadline per fetch.
//!
//! Not implemented (explicit errors or documented): cookies, caching, HTTP/2, proxies,
//! authentication, request bodies (GET/HEAD only), Brotli, connection reuse, CORS (no
//! cross-origin subresource fetches exist yet), mixed-content blocking beyond "no https->http
//! subresources" (no subresource fetching yet).
#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use url::Url;

pub mod cookies;
pub use cookies::CookieJar;

/// Request context: cookie jar, initiator (for SameSite) and request type.
#[derive(Clone, Copy, Default)]
pub struct RequestContext<'a> {
    pub jar: Option<&'a std::cell::RefCell<CookieJar>>,
    /// The document that initiated the request (None: user-initiated navigation).
    pub initiator: Option<&'a Url>,
    /// Top-level navigation (Lax cookies are sent cross-site).
    pub navigation: bool,
    /// Include cookies (fetch() credentials "same-origin" sets this only for same-origin).
    pub credentials: bool,
    /// HTTP method ("" means GET). Must be a token; CONNECT/TRACE/TRACK are forbidden.
    pub method: &'a str,
    /// Request body and its Content-Type ("" omits the header); only sent with methods other
    /// than GET/HEAD.
    pub body: Option<(&'a str, &'a [u8])>,
}

/// Fetch 2.2.1: a method is a token; CONNECT, TRACE and TRACK are forbidden methods.
fn check_method(m: &str) -> Result<String, NetError> {
    let tchar = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if m.is_empty() {
        return Ok("GET".into());
    }
    if !m.chars().all(tchar) || m.len() > 32 {
        return Err(NetError::Blocked(format!("invalid HTTP method {m:?}")));
    }
    // Normalize the standard methods (Fetch "normalize a method").
    let up = m.to_ascii_uppercase();
    if matches!(up.as_str(), "CONNECT" | "TRACE" | "TRACK") {
        return Err(NetError::Blocked(format!("forbidden HTTP method {up}")));
    }
    Ok(
        if matches!(
            up.as_str(),
            "DELETE" | "GET" | "HEAD" | "OPTIONS" | "POST" | "PUT"
        ) {
            up
        } else {
            m.to_string()
        },
    )
}

/// Which hosts may be contacted.
#[derive(Debug, Clone, PartialEq)]
pub enum HostPolicy {
    /// Only loopback addresses (127.0.0.0/8, ::1). The default while the online gate is closed.
    LoopbackOnly,
}

#[derive(Debug, Clone)]
pub struct Policy {
    pub hosts: HostPolicy,
    /// `file:` URLs are allowed only below this directory (None: file URLs are blocked).
    pub file_root: Option<PathBuf>,
    pub max_header_bytes: usize,
    pub max_body_bytes: usize,
    pub max_redirects: u32,
    /// Overall budget for one fetch including redirects.
    pub timeout: Duration,
    /// Extra trust anchors (DER), e.g. a local test CA. Mozilla roots are always included.
    pub extra_roots: Vec<Vec<u8>>,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            hosts: HostPolicy::LoopbackOnly,
            file_root: None,
            max_header_bytes: 64 * 1024,
            max_body_bytes: 32 << 20,
            max_redirects: 20,
            timeout: Duration::from_secs(30),
            extra_roots: vec![],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NetError {
    InvalidUrl(String),
    UnsupportedScheme(String),
    /// Blocked by policy (reason). Not a network failure.
    Blocked(String),
    Dns(String),
    Connect(String),
    Tls(String),
    Protocol(String),
    TooLarge(&'static str),
    Timeout,
    TooManyRedirects,
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::InvalidUrl(m) => write!(f, "invalid URL: {m}"),
            NetError::UnsupportedScheme(s) => write!(f, "unsupported URL scheme: {s}"),
            NetError::Blocked(m) => write!(f, "blocked: {m}"),
            NetError::Dns(m) => write!(f, "cannot resolve host: {m}"),
            NetError::Connect(m) => write!(f, "cannot connect: {m}"),
            NetError::Tls(m) => write!(f, "TLS error: {m}"),
            NetError::Protocol(m) => write!(f, "HTTP protocol error: {m}"),
            NetError::TooLarge(w) => write!(f, "{w} exceeds the size limit"),
            NetError::Timeout => write!(f, "timed out"),
            NetError::TooManyRedirects => write!(f, "too many redirects"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    /// Final URL after redirects.
    pub url: Url,
    pub status: u16,
    /// Header names lowercased, in received order.
    pub headers: Vec<(String, String)>,
    /// Decoded body (Content-Encoding removed).
    pub body: Vec<u8>,
    pub redirected: bool,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
    /// (essence, charset) of Content-Type, lowercased.
    pub fn mime(&self) -> (String, Option<String>) {
        parse_mime(self.header("content-type").unwrap_or(""))
    }
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

pub fn parse_mime(ct: &str) -> (String, Option<String>) {
    let mut parts = ct.split(';');
    let essence = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let charset = parts.find_map(|p| {
        let (k, v) = p.split_once('=')?;
        (k.trim().eq_ignore_ascii_case("charset"))
            .then(|| v.trim().trim_matches('"').to_ascii_lowercase())
    });
    (essence, charset)
}

/// Parse a URL string (WHATWG URL Standard), optionally against a base.
pub fn parse_url(s: &str, base: Option<&Url>) -> Result<Url, NetError> {
    match base {
        Some(b) => b.join(s),
        None => Url::parse(s),
    }
    .map_err(|e| NetError::InvalidUrl(e.to_string()))
}

/// Fetch a URL with GET, following redirects (no cookies).
pub fn fetch(url: &Url, policy: &Policy) -> Result<Response, NetError> {
    fetch_with(url, policy, &RequestContext::default())
}

/// Fetch with a request context: cookies are attached per hop (SameSite against the
/// initiator) and `Set-Cookie` headers of every response (including redirects) are stored.
pub fn fetch_with(url: &Url, policy: &Policy, ctx: &RequestContext) -> Result<Response, NetError> {
    let deadline = Instant::now() + policy.timeout;
    let mut url = url.clone();
    let mut redirected = false;
    let mut method = check_method(ctx.method)?;
    let mut body = ctx
        .body
        .filter(|_| !matches!(method.as_str(), "GET" | "HEAD"));
    if let Some((ct, _)) = body {
        if ct.contains(['\r', '\n']) || ct.len() > 1024 {
            return Err(NetError::Blocked("invalid Content-Type".into()));
        }
    }
    for _ in 0..=policy.max_redirects {
        let r = match url.scheme() {
            "http" | "https" => {
                let cookie = match (ctx.jar, ctx.credentials) {
                    (Some(j), true) => {
                        let c = match ctx.initiator {
                            None => cookies::Context::SameSite,
                            Some(i) if cookies::same_site(i, &url) => cookies::Context::SameSite,
                            Some(_) if ctx.navigation => cookies::Context::CrossSiteNavigation,
                            Some(_) => cookies::Context::CrossSite,
                        };
                        Some(j.borrow_mut().get(&url, c, false))
                    }
                    _ => None,
                };
                // Fetch 3.1 `Origin` header: sent for requests other than GET/HEAD (CSRF
                // defense); "null" when there is no initiator or it is opaque.
                let origin = (!matches!(method.as_str(), "GET" | "HEAD")).then(|| {
                    ctx.initiator
                        .map(|i| i.origin().ascii_serialization())
                        .unwrap_or_else(|| "null".into())
                });
                let r = http_request(
                    &url,
                    policy,
                    deadline,
                    cookie.filter(|c| !c.is_empty()).as_deref(),
                    &Req {
                        method: &method,
                        body,
                        origin: origin.as_deref(),
                    },
                )?;
                if let (Some(j), true) = (ctx.jar, ctx.credentials) {
                    for (k, v) in &r.headers {
                        if k == "set-cookie" {
                            j.borrow_mut().set(&url, v, false);
                        }
                    }
                }
                r
            }
            "data" => return data_url(&url),
            "file" => return file_url(&url, policy),
            s => return Err(NetError::UnsupportedScheme(s.to_string())),
        };
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = r.header("location") {
                let next = parse_url(loc, Some(&url))?;
                if !matches!(next.scheme(), "http" | "https") {
                    return Err(NetError::Blocked(format!(
                        "redirect to {} URL",
                        next.scheme()
                    )));
                }
                // Fetch 4.4 step 12: 301/302 with POST, and 303 except HEAD, become GET
                // without a body.
                if (matches!(r.status, 301 | 302) && method == "POST")
                    || (r.status == 303 && method != "HEAD")
                {
                    method = "GET".into();
                    body = None;
                }
                url = next;
                redirected = true;
                continue;
            }
        }
        return Ok(Response { redirected, ..r });
    }
    Err(NetError::TooManyRedirects)
}

// ---------- policy ----------

fn is_loopback(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback(),
        IpAddr::V6(v) => v.is_loopback() || v.to_ipv4_mapped().is_some_and(|m| m.is_loopback()),
    }
}

/// Resolve and check the host; returns the address to connect to.
fn resolve_checked(url: &Url, policy: &Policy) -> Result<SocketAddr, NetError> {
    let host = url
        .host()
        .ok_or_else(|| NetError::InvalidUrl("missing host".into()))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| NetError::InvalidUrl("missing port".into()))?;
    let addrs: Vec<SocketAddr> = match host {
        url::Host::Ipv4(a) => vec![SocketAddr::new(IpAddr::V4(a), port)],
        url::Host::Ipv6(a) => vec![SocketAddr::new(IpAddr::V6(a), port)],
        url::Host::Domain(d) => {
            // `localhost` names are loopback by definition (RFC 6761); do not ask DNS.
            if d == "localhost" || d.ends_with(".localhost") {
                vec![SocketAddr::new(IpAddr::from([127, 0, 0, 1]), port)]
            } else {
                match policy.hosts {
                    // Do not even resolve non-local names while the online gate is closed
                    // (DNS lookups leak browsing intent). A future online policy resolves
                    // with `ToSocketAddrs` here and checks the result like IP literals.
                    HostPolicy::LoopbackOnly => {
                        return Err(NetError::Blocked(format!(
                            "{d}: Internet access is disabled (online gate closed; loopback only)"
                        )))
                    }
                }
            }
        }
    };
    if addrs.is_empty() || !addrs.iter().all(|a| is_loopback(&a.ip())) {
        return Err(NetError::Blocked(format!(
            "{host}: only loopback addresses are allowed (online gate closed)"
        )));
    }
    Ok(addrs[0])
}

// ---------- HTTP/1.1 ----------

trait Conn: Read + Write {}
impl<T: Read + Write> Conn for T {}

fn remaining(deadline: Instant) -> Result<Duration, NetError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or(NetError::Timeout)
}

fn map_io(e: std::io::Error) -> NetError {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => NetError::Timeout,
        _ => NetError::Protocol(e.to_string()),
    }
}

fn tls_config(policy: &Policy) -> Result<Arc<rustls::ClientConfig>, NetError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    for der in &policy.extra_roots {
        roots
            .add(rustls::pki_types::CertificateDer::from(der.clone()))
            .map_err(|e| NetError::Tls(format!("bad extra root: {e}")))?;
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| NetError::Tls(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

/// Method, body and Origin of one HTTP request (already validated).
struct Req<'a> {
    method: &'a str,
    body: Option<(&'a str, &'a [u8])>,
    origin: Option<&'a str>,
}

fn http_request(
    url: &Url,
    policy: &Policy,
    deadline: Instant,
    cookie: Option<&str>,
    rq: &Req,
) -> Result<Response, NetError> {
    let addr = resolve_checked(url, policy)?;
    let tcp = TcpStream::connect_timeout(&addr, remaining(deadline)?)
        .map_err(|e| NetError::Connect(e.to_string()))?;
    let t = remaining(deadline)?;
    tcp.set_read_timeout(Some(t)).ok();
    tcp.set_write_timeout(Some(t)).ok();
    let mut conn: Box<dyn Conn> = if url.scheme() == "https" {
        let host = url
            .host_str()
            .unwrap_or("")
            .trim_matches(['[', ']'])
            .to_string();
        let name = rustls::pki_types::ServerName::try_from(host)
            .map_err(|e| NetError::Tls(e.to_string()))?;
        let c = rustls::ClientConnection::new(tls_config(policy)?, name)
            .map_err(|e| NetError::Tls(e.to_string()))?;
        Box::new(rustls::StreamOwned::new(c, tcp))
    } else {
        Box::new(tcp)
    };
    let mut target = url.path().to_string();
    if let Some(q) = url.query() {
        target.push('?');
        target.push_str(q);
    }
    let host = match (url.host_str(), url.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_string(),
        _ => String::new(),
    };
    let mut extra = String::new();
    if let Some(c) = cookie {
        // Cookie values cannot contain CR/LF (rejected when stored).
        extra.push_str(&format!("Cookie: {c}\r\n"));
    }
    if let Some(o) = rq.origin {
        extra.push_str(&format!("Origin: {o}\r\n"));
    }
    match rq.body {
        Some((ct, b)) => {
            if !ct.is_empty() {
                extra.push_str(&format!("Content-Type: {ct}\r\n"));
            }
            extra.push_str(&format!("Content-Length: {}\r\n", b.len()));
        }
        // A method that normally carries a body still states its length.
        None if !matches!(rq.method, "GET" | "HEAD") => extra.push_str("Content-Length: 0\r\n"),
        None => {}
    }
    let mut req = format!(
        "{} {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Aeris/{} (offline prototype)\r\n\
                  Accept: text/html,*/*;q=0.8\r\nAccept-Encoding: gzip, deflate\r\nConnection: close\r\n{extra}\r\n",
        rq.method,
        env!("CARGO_PKG_VERSION"),
    )
    .into_bytes();
    if let Some((_, b)) = rq.body {
        req.extend_from_slice(b);
    }
    conn.write_all(&req).map_err(|e| match e.kind() {
        std::io::ErrorKind::InvalidData => NetError::Tls(e.to_string()),
        _ => map_io(e),
    })?;
    conn.flush().map_err(map_io)?;
    let mut rd = Reader {
        conn,
        buf: vec![],
        pos: 0,
        deadline,
    };
    loop {
        let (status, headers) = read_head(&mut rd, policy.max_header_bytes)?;
        if (100..200).contains(&status) {
            continue; // interim responses (100 Continue, 103 Early Hints)
        }
        let hv = |n: &str| {
            headers
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, v)| v.to_ascii_lowercase())
        };
        let body = if status == 204 || status == 304 || rq.method == "HEAD" {
            vec![]
        } else if hv("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
            read_chunked(&mut rd, policy.max_body_bytes)?
        } else if let Some(len) = hv("content-length") {
            let n: usize = len
                .trim()
                .parse()
                .map_err(|_| NetError::Protocol("bad Content-Length".into()))?;
            if n > policy.max_body_bytes {
                return Err(NetError::TooLarge("response body"));
            }
            rd.exact(n)?
        } else {
            rd.read_to_end_limited(policy.max_body_bytes)?
        };
        let body = match hv("content-encoding").as_deref() {
            None | Some("identity") | Some("") => body,
            Some("gzip") | Some("x-gzip") => inflate(
                flate2::read::GzDecoder::new(&body[..]),
                policy.max_body_bytes,
            )?,
            Some("deflate") => {
                // RFC 9110 deflate is zlib-wrapped; some servers send raw deflate.
                match inflate(
                    flate2::read::ZlibDecoder::new(&body[..]),
                    policy.max_body_bytes,
                ) {
                    Ok(b) => b,
                    Err(NetError::TooLarge(w)) => return Err(NetError::TooLarge(w)),
                    Err(_) => inflate(
                        flate2::read::DeflateDecoder::new(&body[..]),
                        policy.max_body_bytes,
                    )?,
                }
            }
            Some(other) => {
                return Err(NetError::Protocol(format!(
                    "unsupported Content-Encoding {other}"
                )))
            }
        };
        return Ok(Response {
            url: url.clone(),
            status,
            headers,
            body,
            redirected: false,
        });
    }
}

fn inflate(mut r: impl Read, max: usize) -> Result<Vec<u8>, NetError> {
    let mut out = vec![];
    (&mut r)
        .take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| NetError::Protocol(format!("content decoding: {e}")))?;
    if out.len() > max {
        return Err(NetError::TooLarge("decoded response body"));
    }
    Ok(out)
}

struct Reader {
    conn: Box<dyn Conn>,
    buf: Vec<u8>,
    pos: usize,
    deadline: Instant,
}

impl Reader {
    /// Read more bytes; false at EOF.
    fn fill(&mut self) -> Result<bool, NetError> {
        remaining(self.deadline)?;
        if self.pos > 0 && self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        }
        let mut tmp = [0u8; 16 * 1024];
        match self.conn.read(&mut tmp) {
            Ok(0) => Ok(false),
            Ok(n) => {
                self.buf.extend_from_slice(&tmp[..n]);
                Ok(true)
            }
            // A TLS close_notify omission at EOF is reported as UnexpectedEof by rustls;
            // treat it as EOF only for close-delimited bodies (handled by callers' lengths).
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                Err(NetError::Tls(e.to_string()))
            }
            Err(e) => Err(map_io(e)),
        }
    }
    fn avail(&self) -> &[u8] {
        &self.buf[self.pos..]
    }
    fn exact(&mut self, n: usize) -> Result<Vec<u8>, NetError> {
        while self.avail().len() < n {
            if !self.fill()? {
                return Err(NetError::Protocol(
                    "connection closed before end of body".into(),
                ));
            }
        }
        let v = self.avail()[..n].to_vec();
        self.pos += n;
        Ok(v)
    }
    fn line(&mut self, max: usize) -> Result<Vec<u8>, NetError> {
        loop {
            if let Some(i) = self.avail().windows(2).position(|w| w == b"\r\n") {
                let v = self.avail()[..i].to_vec();
                self.pos += i + 2;
                return Ok(v);
            }
            if self.avail().len() > max {
                return Err(NetError::TooLarge("chunk size line"));
            }
            if !self.fill()? {
                return Err(NetError::Protocol("unexpected end of chunked body".into()));
            }
        }
    }
    fn read_to_end_limited(&mut self, max: usize) -> Result<Vec<u8>, NetError> {
        while self.fill()? {
            if self.avail().len() > max {
                return Err(NetError::TooLarge("response body"));
            }
        }
        let v = self.avail().to_vec();
        self.pos = self.buf.len();
        Ok(v)
    }
}

fn read_head(rd: &mut Reader, max: usize) -> Result<(u16, Vec<(String, String)>), NetError> {
    loop {
        let mut hs = [httparse::EMPTY_HEADER; 128];
        let mut r = httparse::Response::new(&mut hs);
        match r.parse(rd.avail()) {
            Ok(httparse::Status::Complete(n)) => {
                let status = r.code.unwrap_or(0);
                let headers = r
                    .headers
                    .iter()
                    .map(|h| {
                        (
                            h.name.to_ascii_lowercase(),
                            String::from_utf8_lossy(h.value).trim().to_string(),
                        )
                    })
                    .collect();
                rd.pos += n;
                return Ok((status, headers));
            }
            Ok(httparse::Status::Partial) => {
                if rd.avail().len() > max {
                    return Err(NetError::TooLarge("response headers"));
                }
                if !rd.fill()? {
                    return Err(NetError::Protocol("connection closed in headers".into()));
                }
            }
            Err(httparse::Error::TooManyHeaders) => {
                return Err(NetError::TooLarge("response header count"))
            }
            Err(e) => return Err(NetError::Protocol(e.to_string())),
        }
    }
}

fn read_chunked(rd: &mut Reader, max: usize) -> Result<Vec<u8>, NetError> {
    let mut out = vec![];
    loop {
        let line = rd.line(1024)?;
        let s = String::from_utf8_lossy(&line);
        let size = s.split(';').next().unwrap_or("").trim();
        let n = usize::from_str_radix(size, 16)
            .map_err(|_| NetError::Protocol("bad chunk size".into()))?;
        if n == 0 {
            // Trailer section until an empty line.
            loop {
                if rd.line(8192)?.is_empty() {
                    return Ok(out);
                }
            }
        }
        if out.len().saturating_add(n) > max {
            return Err(NetError::TooLarge("response body"));
        }
        out.extend(rd.exact(n)?);
        if !rd.line(2)?.is_empty() {
            return Err(NetError::Protocol("missing CRLF after chunk".into()));
        }
    }
}

// ---------- data: and file: ----------

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Forgiving base64 decode (WHATWG Infra): ASCII whitespace removed, padding optional.
pub fn base64_decode(s: &[u8]) -> Option<Vec<u8>> {
    let mut v: Vec<u8> = s
        .iter()
        .copied()
        .filter(|c| !matches!(c, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r'))
        .collect();
    if v.len().is_multiple_of(4) && v.ends_with(b"==") {
        v.truncate(v.len() - 2);
    } else if v.len().is_multiple_of(4) && v.ends_with(b"=") {
        v.truncate(v.len() - 1);
    }
    if v.len() % 4 == 1 {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = vec![];
    let mut acc = 0u32;
    let mut bits = 0;
    for c in v {
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// `data:` URLs (Fetch Standard 4.2 data: URL processor).
fn data_url(url: &Url) -> Result<Response, NetError> {
    let s = &url.as_str()["data:".len()..];
    let s = s.split('#').next().unwrap_or("");
    let (meta, body) = s
        .split_once(',')
        .ok_or_else(|| NetError::InvalidUrl("data: URL without comma".into()))?;
    let meta = meta.trim();
    let (mime, b64) = match meta
        .strip_suffix(";base64")
        .or(meta.strip_suffix(";BASE64"))
    {
        Some(m) => (m, true),
        None => (meta, false),
    };
    let decoded = percent_decode(body);
    let data = if b64 {
        base64_decode(&decoded).ok_or_else(|| NetError::InvalidUrl("bad base64".into()))?
    } else {
        decoded
    };
    let mime = if mime.is_empty() || mime.starts_with(';') {
        format!(
            "text/plain{}",
            if mime.is_empty() {
                ";charset=US-ASCII"
            } else {
                mime
            }
        )
    } else {
        mime.to_string()
    };
    Ok(Response {
        url: url.clone(),
        status: 200,
        headers: vec![("content-type".into(), mime)],
        body: data,
        redirected: false,
    })
}

fn file_url(url: &Url, policy: &Policy) -> Result<Response, NetError> {
    let Some(root) = &policy.file_root else {
        return Err(NetError::Blocked("file: URLs are not allowed here".into()));
    };
    let path = url
        .to_file_path()
        .map_err(|_| NetError::InvalidUrl("not a local file URL".into()))?;
    let canon = path
        .canonicalize()
        .map_err(|e| NetError::Connect(format!("{}: {e}", path.display())))?;
    let root = root
        .canonicalize()
        .map_err(|e| NetError::Connect(e.to_string()))?;
    if !canon.starts_with(&root) {
        return Err(NetError::Blocked(format!(
            "{} is outside the allowed directory",
            canon.display()
        )));
    }
    let meta = std::fs::metadata(&canon).map_err(|e| NetError::Connect(e.to_string()))?;
    if meta.len() as usize > policy.max_body_bytes {
        return Err(NetError::TooLarge("file"));
    }
    let body = std::fs::read(&canon).map_err(|e| NetError::Connect(e.to_string()))?;
    let mime = match canon
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
    {
        Some(e) if e == "html" || e == "htm" => "text/html",
        Some(e) if e == "xhtml" || e == "xht" => "application/xhtml+xml",
        Some(e) if e == "css" => "text/css",
        Some(e) if e == "js" || e == "mjs" => "text/javascript",
        Some(e) if e == "png" => "image/png",
        Some(e) if e == "svg" => "image/svg+xml",
        Some(e) if e == "txt" => "text/plain",
        _ => "application/octet-stream",
    };
    Ok(Response {
        url: url.clone(),
        status: 200,
        headers: vec![("content-type".into(), mime.into())],
        body,
        redirected: false,
    })
}

/// Convert a local path to a `file:` URL.
pub fn file_url_for(p: &Path) -> Result<Url, NetError> {
    let abs = p
        .canonicalize()
        .map_err(|e| NetError::InvalidUrl(e.to_string()))?;
    Url::from_file_path(&abs).map_err(|_| NetError::InvalidUrl(abs.display().to_string()))
}

#[cfg(test)]
mod tests;
