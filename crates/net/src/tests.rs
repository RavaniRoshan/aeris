use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::Arc;

/// Serves canned responses on a loopback port: each connection reads one request head and
/// answers with `handler(path)` (raw bytes).
fn serve(handler: fn(&str) -> Vec<u8>, conns: usize) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(conns) {
            let mut s = s.unwrap();
            let path = read_request_path(&mut BufReader::new(&mut s));
            let _ = s.write_all(&handler(&path));
        }
    });
    port
}

fn read_request_path(r: &mut impl BufRead) -> String {
    let mut first = String::new();
    r.read_line(&mut first).unwrap();
    loop {
        let mut l = String::new();
        if r.read_line(&mut l).unwrap() == 0 || l == "\r\n" {
            break;
        }
    }
    first.split(' ').nth(1).unwrap_or("").to_string()
}

fn gzip(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    e.write_all(b).unwrap();
    e.finish().unwrap()
}

fn routes(path: &str) -> Vec<u8> {
    match path {
        "/plain" => b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=UTF-8\r\nContent-Length: 5\r\n\r\nhello".to_vec(),
        "/chunked" => b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n4;ext=1\r\ndefg\r\n0\r\nX-Trailer: 1\r\n\r\n".to_vec(),
        "/gzip" => {
            let body = gzip(b"compressed body");
            let mut r = format!("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
            r.extend(body);
            r
        }
        "/bomb" => {
            let body = gzip(&vec![0u8; 2 << 20]);
            let mut r = format!("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
            r.extend(body);
            r
        }
        "/redirect" => b"HTTP/1.1 302 Found\r\nLocation: /plain\r\nContent-Length: 0\r\n\r\n".to_vec(),
        "/loop" => b"HTTP/1.1 301 Moved\r\nLocation: /loop\r\nContent-Length: 0\r\n\r\n".to_vec(),
        "/to-file" => b"HTTP/1.1 302 Found\r\nLocation: file:///etc/passwd\r\nContent-Length: 0\r\n\r\n".to_vec(),
        "/close" => b"HTTP/1.1 404 Not Found\r\n\r\nuntil close".to_vec(),
        "/continue" => b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
        "/huge-header" => {
            let mut r = b"HTTP/1.1 200 OK\r\nX-Big: ".to_vec();
            r.extend(vec![b'a'; 100_000]);
            r.extend(b"\r\n\r\n");
            r
        }
        "/short" => b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc".to_vec(),
        _ => b"HTTP/1.1 500 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
    }
}

fn get(port: u16, path: &str, policy: &Policy) -> Result<Response, NetError> {
    fetch(
        &parse_url(&format!("http://127.0.0.1:{port}{path}"), None)?,
        policy,
    )
}

#[test]
fn http_bodies_encodings_and_redirects() {
    let p = Policy {
        max_body_bytes: 1 << 20,
        ..Policy::default()
    };
    let port = serve(routes, 15);
    let r = get(port, "/plain", &p).unwrap();
    assert_eq!((r.status, &r.body[..]), (200, &b"hello"[..]));
    assert_eq!(r.mime(), ("text/html".into(), Some("utf-8".into())));
    assert_eq!(get(port, "/chunked", &p).unwrap().body, b"abcdefg");
    assert_eq!(get(port, "/gzip", &p).unwrap().body, b"compressed body");
    assert_eq!(
        get(port, "/bomb", &p),
        Err(NetError::TooLarge("decoded response body"))
    );
    let r = get(port, "/redirect", &p).unwrap();
    assert!(r.redirected);
    assert_eq!(r.url.path(), "/plain");
    assert_eq!(r.body, b"hello");
    let small = Policy {
        max_redirects: 3,
        ..p.clone()
    };
    assert_eq!(get(port, "/loop", &small), Err(NetError::TooManyRedirects));
    assert!(matches!(
        get(port, "/to-file", &p),
        Err(NetError::Blocked(_))
    ));
    let r = get(port, "/close", &p).unwrap();
    assert_eq!((r.status, &r.body[..]), (404, &b"until close"[..]));
    assert_eq!(get(port, "/continue", &p).unwrap().body, b"ok");
    assert_eq!(
        get(port, "/huge-header", &p),
        Err(NetError::TooLarge("response headers"))
    );
    assert!(matches!(
        get(port, "/short", &p),
        Err(NetError::Protocol(_))
    ));
}

#[test]
fn internet_hosts_are_blocked_without_dns() {
    let p = Policy::default();
    for u in [
        "http://example.com/",
        "https://93.184.216.34/",
        "http://[2606:2800:220:1::]/",
        "http://10.0.0.1/",
        "http://192.168.1.1:8080/",
        "http://0.0.0.0/",
    ] {
        match fetch(&parse_url(u, None).unwrap(), &p) {
            Err(NetError::Blocked(_)) => {}
            r => panic!("{u}: {r:?}"),
        }
    }
    assert!(matches!(
        fetch(&parse_url("ftp://127.0.0.1/", None).unwrap(), &p),
        Err(NetError::UnsupportedScheme(_))
    ));
}

#[test]
fn timeouts_apply() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        std::thread::sleep(Duration::from_secs(3));
        drop(s);
    });
    let p = Policy {
        timeout: Duration::from_millis(300),
        ..Policy::default()
    };
    assert_eq!(get(port, "/", &p), Err(NetError::Timeout));
}

#[test]
fn data_and_file_urls() {
    let p = Policy::default();
    let r = fetch(
        &parse_url("data:text/html;base64,PGI+aGk8L2I+", None).unwrap(),
        &p,
    )
    .unwrap();
    assert_eq!(
        (r.mime().0, &r.body[..]),
        ("text/html".into(), &b"<b>hi</b>"[..])
    );
    let r = fetch(&parse_url("data:,a%20b", None).unwrap(), &p).unwrap();
    assert_eq!(r.body, b"a b");
    assert_eq!(r.mime().0, "text/plain");
    assert_eq!(base64_decode(b"YW Jj\nZA"), Some(b"abcd".to_vec()));
    assert_eq!(base64_decode(b"a"), None);
    // file: requires an allowed root and stays inside it.
    let dir = std::env::temp_dir().join(format!("aeris-net-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.html"), "<p>x</p>").unwrap();
    let u = file_url_for(&dir.join("a.html")).unwrap();
    assert!(matches!(fetch(&u, &p), Err(NetError::Blocked(_))));
    let fp = Policy {
        file_root: Some(dir.clone()),
        ..Policy::default()
    };
    let r = fetch(&u, &fp).unwrap();
    assert_eq!(
        (r.mime().0, &r.body[..]),
        ("text/html".into(), &b"<p>x</p>"[..])
    );
    let outside = Url::from_file_path("/etc/hostname").unwrap();
    assert!(matches!(
        fetch(&outside, &fp),
        Err(NetError::Blocked(_)) | Err(NetError::Connect(_))
    ));
    let dotdot = Url::parse(&format!("{}/../", u.as_str().rsplit_once('/').unwrap().0)).unwrap();
    assert!(fetch(&dotdot, &fp).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

fn pem_der(pem: &str) -> Vec<u8> {
    let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    base64_decode(b64.as_bytes()).unwrap()
}

fn tls_server(conns: usize) -> u16 {
    let cert = pem_der(include_str!("testdata/server.pem"));
    let key_pem = include_str!("testdata/server.key");
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(pem_der(key_pem).into());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.into()], key)
        .unwrap();
    let cfg = Arc::new(cfg);
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(conns) {
            let s = s.unwrap();
            let c = rustls::ServerConnection::new(cfg.clone()).unwrap();
            let mut t = rustls::StreamOwned::new(c, s);
            let path = {
                let mut r = BufReader::new(&mut t);
                let mut first = String::new();
                if r.read_line(&mut first).is_err() {
                    continue;
                }
                loop {
                    let mut l = String::new();
                    match r.read_line(&mut l) {
                        Ok(0) | Err(_) => break,
                        Ok(_) if l == "\r\n" => break,
                        _ => {}
                    }
                }
                first.split(' ').nth(1).unwrap_or("").to_string()
            };
            let _ = t.write_all(&routes(&path));
            t.conn.send_close_notify();
            let _ = t.flush();
        }
    });
    port
}

#[test]
fn https_with_trusted_and_untrusted_roots() {
    let port = tls_server(3);
    let ca = pem_der(include_str!("testdata/ca.pem"));
    let trusted = Policy {
        extra_roots: vec![ca],
        ..Policy::default()
    };
    for host in ["localhost", "127.0.0.1"] {
        let u = parse_url(&format!("https://{host}:{port}/chunked"), None).unwrap();
        let r = fetch(&u, &trusted).unwrap();
        assert_eq!(r.body, b"abcdefg", "{host}");
    }
    // Without the test CA the certificate is rejected.
    let u = parse_url(&format!("https://localhost:{port}/plain"), None).unwrap();
    match fetch(&u, &Policy::default()) {
        Err(NetError::Tls(m)) => assert!(m.to_lowercase().contains("certificate"), "{m}"),
        r => panic!("{r:?}"),
    }
}

#[test]
fn cookies_round_trip_over_http() {
    use std::io::Read;
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(3) {
            let mut s = s.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let cookie = req
                .lines()
                .find_map(|l| l.strip_prefix("Cookie: "))
                .unwrap_or("-")
                .to_string();
            let body = format!("got:{cookie}");
            let _ = s.write_all(
                format!("HTTP/1.1 200 OK\r\nSet-Cookie: a=1; Path=/\r\nSet-Cookie: b=2; HttpOnly\r\nContent-Length: {}\r\n\r\n{body}", body.len())
                    .as_bytes(),
            );
        }
    });
    let jar = std::cell::RefCell::new(CookieJar::new());
    let url = parse_url(&format!("http://127.0.0.1:{port}/x"), None).unwrap();
    let ctx = RequestContext {
        jar: Some(&jar),
        credentials: true,
        ..Default::default()
    };
    let p = Policy::default();
    assert_eq!(fetch_with(&url, &p, &ctx).unwrap().body, b"got:-");
    assert_eq!(fetch_with(&url, &p, &ctx).unwrap().body, b"got:a=1; b=2");
    let no_creds = RequestContext {
        credentials: false,
        ..ctx
    };
    assert_eq!(fetch_with(&url, &p, &no_creds).unwrap().body, b"got:-");
}

/// Echo server: answers each request with "METHOD path ct=<content-type> origin=<origin>
/// body=<body>"; `/r30N` paths redirect to /echo with status 30N.
fn serve_echo(conns: usize) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(conns) {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut headers = vec![];
            loop {
                let mut l = String::new();
                if r.read_line(&mut l).unwrap() == 0 || l == "\r\n" {
                    break;
                }
                let (k, v) = l.trim_end().split_once(": ").unwrap();
                headers.push((k.to_ascii_lowercase(), v.to_string()));
            }
            let h = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
            let n: usize = h("content-length").map(|v| v.parse().unwrap()).unwrap_or(0);
            let mut body = vec![0u8; n];
            std::io::Read::read_exact(&mut r, &mut body).unwrap();
            let mut parts = first.split(' ');
            let (m, path) = (
                parts.next().unwrap().to_string(),
                parts.next().unwrap().to_string(),
            );
            let resp = if let Some(code) = path.strip_prefix("/r") {
                format!("HTTP/1.1 {code} R\r\nLocation: /echo\r\nContent-Length: 0\r\n\r\n")
            } else {
                let b = format!(
                    "{m} {path} ct={} origin={} body={}",
                    h("content-type").unwrap_or("-".into()),
                    h("origin").unwrap_or("-".into()),
                    String::from_utf8_lossy(&body)
                );
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{b}", b.len())
            };
            let _ = s.write_all(resp.as_bytes());
        }
    });
    port
}

#[test]
fn request_bodies_methods_and_redirect_rewrites() {
    let port = serve_echo(12);
    let p = Policy::default();
    let url = |path: &str| parse_url(&format!("http://127.0.0.1:{port}{path}"), None).unwrap();
    let init = url("/page");
    let body = |path: &str, method: &str| {
        let ctx = RequestContext {
            initiator: Some(&init),
            method,
            body: Some(("application/x-www-form-urlencoded", b"a=1&b=%20")),
            ..Default::default()
        };
        String::from_utf8(fetch_with(&url(path), &p, &ctx).unwrap().body).unwrap()
    };
    let origin = format!("http://127.0.0.1:{port}");
    assert_eq!(
        body("/echo", "POST"),
        format!("POST /echo ct=application/x-www-form-urlencoded origin={origin} body=a=1&b=%20")
    );
    assert_eq!(
        body("/echo", "PUT"),
        format!("PUT /echo ct=application/x-www-form-urlencoded origin={origin} body=a=1&b=%20")
    );
    // Fetch 4.4 HTTP-redirect fetch: 301/302 POST and 303 non-HEAD become GET without a body;
    // 307/308 keep the method and body.
    for (code, rewritten) in [
        (301, true),
        (302, true),
        (303, true),
        (307, false),
        (308, false),
    ] {
        let got = body(&format!("/r{code}"), "POST");
        let want = if rewritten {
            "GET /echo ct=- origin=- body=".to_string()
        } else {
            format!(
                "POST /echo ct=application/x-www-form-urlencoded origin={origin} body=a=1&b=%20"
            )
        };
        assert_eq!(got, want, "redirect {code}");
    }
    // Invalid and forbidden methods are rejected before connecting.
    for m in ["CONNECT", "TRACE", "TRACK", "GE T", "G\r\nX"] {
        let ctx = RequestContext {
            method: m,
            ..Default::default()
        };
        assert!(
            matches!(
                fetch_with(&url("/echo"), &p, &ctx),
                Err(NetError::Blocked(_))
            ),
            "{m:?}"
        );
    }
}
