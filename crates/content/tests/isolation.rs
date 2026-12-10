//! Multi-process tests: a real sandboxed renderer process renders, is denied file access, and a
//! crash in one renderer leaves another working.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use aeris_content::{HostError, RendererHost};
use aeris_ipc::DocId;
use aeris_layout::Item;
use aeris_text::{FontSource, LocalFonts};
use std::path::Path;

fn exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_aeris-renderer"))
}

#[test]
fn sandboxed_renderer_renders_with_brokered_fonts() {
    let fonts = LocalFonts::load().expect("system fonts");
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).expect("spawn renderer");
    assert_ne!(h.pid, std::process::id());
    let f = h
        .render(
            &fonts,
            DocId(1),
            1,
            "<body style='background:#eee'><h1>Hello</h1><p>isolated <b>renderer</b></p>",
            640,
            480,
        )
        .expect("frame");
    let glyphs: usize = f
        .list
        .items
        .iter()
        .map(|i| {
            if let Item::Glyphs { glyphs, .. } = i {
                glyphs.len()
            } else {
                0
            }
        })
        .sum();
    assert!(glyphs >= 20, "glyphs {glyphs}");
    assert_eq!(f.list.background, aeris_layout::Rgba(0xee, 0xee, 0xee, 255));
    // The renderer cannot read files even though it runs as the same user.
    assert!(!h.probe().unwrap(), "renderer could read /etc/passwd");
    assert!(
        std::fs::read("/etc/passwd").is_ok(),
        "control: the test process itself can read it"
    );
}

#[test]
fn crash_is_contained_to_one_renderer() {
    let fonts = LocalFonts::load().unwrap();
    let mut a = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let mut b = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    a.crash_for_testing().unwrap();
    match a.render(&fonts, DocId(2), 1, "<p>x</p>", 100, 100) {
        // A Rust panic exits with status 101; a seccomp kill would report a signal instead.
        Err(HostError::Crashed(status)) => assert!(status.contains("101"), "{status}"),
        other => panic!("expected crash, got {other:?}"),
    }
    assert!(!a.is_alive());
    let f = b
        .render(&fonts, DocId(3), 1, "<p>still alive</p>", 300, 100)
        .expect("other renderer unaffected");
    assert!(!f.list.items.is_empty());
}

#[test]
fn unsupported_content_reports_load_error() {
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let deep = "<div>".repeat(600);
    match h.render(&fonts, DocId(4), 7, &deep, 100, 100) {
        Err(HostError::Load(m)) => assert!(m.contains("LimitExceeded"), "{m}"),
        other => panic!("{other:?}"),
    }
    // Grid containers lay out as blocks and are reported as unsupported.
    let f = h
        .render(
            &fonts,
            DocId(4),
            9,
            "<div style='display:grid'>x</div>",
            100,
            100,
        )
        .unwrap();
    assert!(
        f.unsupported.iter().any(|u| u.contains("grid layout")),
        "{:?}",
        f.unsupported
    );
    // The renderer survives a load error and keeps serving.
    assert!(h.render(&fonts, DocId(4), 8, "<p>ok</p>", 100, 100).is_ok());
}

#[test]
fn scripts_run_inside_the_sandboxed_renderer() {
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let html = "<body><p id=p>static</p><script>
        document.body.style.backgroundColor = 'rgb(10, 20, 30)';
        document.getElementById('p').textContent = 'changed by script';
        console.log('hello from page', 1 + 1);
        let fsOk = typeof require === 'undefined' && typeof process === 'undefined';
        console.log('no fs/network APIs:', fsOk);
        null.boom;
    </script><noscript>hidden when scripting</noscript>";
    let f = h
        .render(&fonts, DocId(5), 1, html, 400, 300)
        .expect("frame");
    assert_eq!(f.list.background, aeris_layout::Rgba(10, 20, 30, 255));
    assert_eq!(f.console[0], "hello from page 2");
    assert_eq!(f.console[1], "no fs/network APIs: true");
    assert!(
        f.console[2].starts_with("Uncaught TypeError: Cannot read properties of null"),
        "{:?}",
        f.console
    );
    // "changed by script" is 17 characters; the static text was 6 and noscript is not rendered.
    let glyphs: usize = f
        .list
        .items
        .iter()
        .map(|i| {
            if let Item::Glyphs { glyphs, .. } = i {
                glyphs.len()
            } else {
                0
            }
        })
        .sum();
    assert_eq!(glyphs, 17, "{glyphs}");
}

#[test]
fn runaway_script_does_not_hang_the_browser() {
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let t = std::time::Instant::now();
    let f = h
        .render(
            &fonts,
            DocId(6),
            1,
            "<script>for (;;) {}</script><p>x</p>",
            200,
            100,
        )
        .expect("frame after budget");
    assert!(
        f.console
            .iter()
            .any(|c| c.contains("execution budget exhausted")),
        "{:?}",
        f.console
    );
    assert!(t.elapsed().as_secs() < 20, "took {:?}", t.elapsed());
}

#[test]
fn input_events_reach_page_scripts_in_the_renderer() {
    use aeris_ipc::InputEvent;
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let html = "<body style='margin:0'><div id=box style='width:100px;height:50px;background:rgb(0,0,255)'></div>\
        <script>var b = document.getElementById('box');\
        console.log(b.getBoundingClientRect().width, b.offsetHeight, getComputedStyle(b).width, document.elementFromPoint(10, 10) === b);\
        b.addEventListener('mousedown', e => console.log('down', e.clientX, e.clientY));\
        b.addEventListener('click', e => { console.log('click', e.target.id); b.style.background = 'rgb(255,0,0)'; });\
        document.body.addEventListener('keydown', e => console.log('key', e.key));</script>";
    let f = h.render(&fonts, DocId(5), 1, html, 400, 300).unwrap();
    assert_eq!(f.console, vec!["100 50 100px true"]);
    let blue = |f: &aeris_content::Frame, c: (u8, u8, u8)| {
        f.list.items.iter().any(|i| {
            matches!(i, Item::Rect { color, w, .. } if (color.0, color.1, color.2) == c && *w == 100.0)
        })
    };
    assert!(blue(&f, (0, 0, 255)));
    let f = h
        .input(
            &fonts,
            DocId(5),
            1,
            400,
            InputEvent::MouseDown {
                x: 20.0,
                y: 10.0,
                button: 0,
            },
        )
        .unwrap();
    assert_eq!(f.console, vec!["down 20 10"]);
    let f = h
        .input(
            &fonts,
            DocId(5),
            1,
            400,
            InputEvent::MouseUp {
                x: 25.0,
                y: 12.0,
                button: 0,
            },
        )
        .unwrap();
    assert_eq!(f.console, vec!["click box"]);
    assert!(blue(&f, (255, 0, 0)), "click handler restyled the box");
    // Mouse up outside the element after a down inside: no click.
    h.input(
        &fonts,
        DocId(5),
        1,
        400,
        InputEvent::MouseDown {
            x: 20.0,
            y: 10.0,
            button: 0,
        },
    )
    .unwrap();
    let f = h
        .input(
            &fonts,
            DocId(5),
            1,
            400,
            InputEvent::MouseUp {
                x: 300.0,
                y: 200.0,
                button: 0,
            },
        )
        .unwrap();
    assert!(f.console.is_empty(), "{:?}", f.console);
    let f = h
        .input(
            &fonts,
            DocId(5),
            1,
            400,
            InputEvent::Key {
                down: true,
                key: "a".into(),
                code: "KeyA".into(),
            },
        )
        .unwrap();
    assert_eq!(f.console, vec!["key a"]);
    // Stale epoch: rejected with a load error, renderer keeps serving.
    match h.input(
        &fonts,
        DocId(5),
        2,
        400,
        InputEvent::MouseDown {
            x: 1.0,
            y: 1.0,
            button: 0,
        },
    ) {
        Err(HostError::Load(m)) => assert!(m.contains("stale"), "{m}"),
        other => panic!("{other:?}"),
    }
    assert!(h.render(&fonts, DocId(6), 1, "<p>ok</p>", 100, 100).is_ok());
}

#[test]
fn subresources_are_fetched_by_the_browser_with_policy() {
    use std::io::{BufRead, BufReader, Write};
    // Loopback server: page, stylesheet, script, PNG.
    let png = png_2x2();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(3) {
            let mut s = s.unwrap();
            let mut first = String::new();
            let mut r = BufReader::new(s.try_clone().unwrap());
            r.read_line(&mut first).unwrap();
            loop {
                let mut x = String::new();
                if r.read_line(&mut x).unwrap() == 0 || x == "\r\n" {
                    break;
                }
            }
            let path = first.split(' ').nth(1).unwrap_or("").to_string();
            let (ct, body): (&str, Vec<u8>) = match path.as_str() {
                "/s.css" => (
                    "text/css",
                    b"#box{width:40px;height:30px;background:rgb(0,0,255)}".to_vec(),
                ),
                "/a.js" => (
                    "text/javascript",
                    b"console.log('ext', getComputedStyle(document.getElementById('box')).width)"
                        .to_vec(),
                ),
                "/i.png" => ("image/png", png.clone()),
                _ => ("text/plain", b"nope".to_vec()),
            };
            let _ = s.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .as_bytes(),
            );
            let _ = s.write_all(&body);
        }
    });
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let doc_url = format!("http://127.0.0.1:{port}/page.html");
    let fetcher = aeris_content::NetFetcher {
        policy: aeris_net::Policy::default(),
        document: aeris_net::parse_url(&doc_url, None).unwrap(),
        storage: None,
        cookies: None,
    };
    let html =
        "<link rel=stylesheet href=s.css><body style='margin:0'><div id=box></div><img src=i.png>\
        <script src=a.js></script><script src='http://example.com/x.js'></script>";
    let f = h
        .load_with(&fonts, &fetcher, DocId(9), 1, &doc_url, html, 300, 200)
        .unwrap();
    assert!(f.console.iter().any(|c| c == "ext 40px"), "{:?}", f.console);
    // The Internet script is blocked by policy (reported as a load failure, no DNS).
    assert!(
        f.console
            .iter()
            .any(|c| c.contains("x.js") && c.contains("blocked")),
        "{:?}",
        f.console
    );
    let has_blue = f.list.items.iter().any(|i| {
        matches!(i, Item::Rect { color, w, h, .. } if (color.0, color.1, color.2) == (0, 0, 255) && *w == 40.0 && *h == 30.0)
    });
    assert!(has_blue, "external stylesheet applied");
    assert!(
        f.list.items.iter().any(|i| matches!(i, Item::Image { .. })),
        "image fetched and decoded"
    );
}

fn png_2x2() -> Vec<u8> {
    let mut v = vec![];
    {
        let mut e = png::Encoder::new(&mut v, 2, 2);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[0, 200, 0, 255].repeat(4)).unwrap();
    }
    v
}

#[test]
fn link_activation_and_location_request_navigation() {
    use aeris_ipc::InputEvent;
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let html = "<body style='margin:0'><a id=l href='next.html?x=1' style='display:block;height:40px'>next</a>\
        <a id=p href='blocked.html' style='display:block;height:40px'>prevented</a><a id=f href='#top' style='display:block;height:40px'>frag</a>\
        <script>document.getElementById('p').addEventListener('click', e => e.preventDefault());\
        document.body.addEventListener('keydown', e => { if (e.key === 'g') location.assign('/go'); });</script>";
    let base = "http://127.0.0.1:9/dir/page.html";
    let f = h
        .load_with(
            &fonts,
            &aeris_content::NoFetch,
            DocId(2),
            1,
            base,
            html,
            300,
            300,
        )
        .unwrap();
    assert_eq!(f.navigate, None);
    let click = |h: &mut RendererHost, y: f32| {
        h.input(
            &fonts,
            DocId(2),
            1,
            300,
            InputEvent::MouseDown {
                x: 5.0,
                y,
                button: 0,
            },
        )
        .unwrap();
        h.input(
            &fonts,
            DocId(2),
            1,
            300,
            InputEvent::MouseUp {
                x: 5.0,
                y,
                button: 0,
            },
        )
        .unwrap()
    };
    assert_eq!(
        click(&mut h, 10.0).navigate.as_deref(),
        Some("http://127.0.0.1:9/dir/next.html?x=1")
    );
    assert_eq!(
        click(&mut h, 50.0).navigate,
        None,
        "preventDefault cancels link activation"
    );
    // Same-document fragment: no navigation (it scrolls; see
    // viewport_scrolling_fragments_and_scroll_events).
    let f = click(&mut h, 90.0);
    assert_eq!(f.navigate, None);
    assert!(!f.unsupported.iter().any(|u| u.contains("fragment")));
    let f = h
        .input(
            &fonts,
            DocId(2),
            1,
            300,
            InputEvent::Key {
                down: true,
                key: "g".into(),
                code: "KeyG".into(),
            },
        )
        .unwrap();
    assert_eq!(f.navigate.as_deref(), Some("http://127.0.0.1:9/go"));
    // Unscripted pages follow links too.
    let f = h
        .load_with(
            &fonts,
            &aeris_content::NoFetch,
            DocId(3),
            1,
            base,
            "<a href=x.html style='display:block;height:40px'>x</a>",
            300,
            300,
        )
        .unwrap();
    assert_eq!(f.navigate, None);
    h.input(
        &fonts,
        DocId(3),
        1,
        300,
        InputEvent::MouseDown {
            x: 15.0,
            y: 15.0,
            button: 0,
        },
    )
    .unwrap();
    let f = h
        .input(
            &fonts,
            DocId(3),
            1,
            300,
            InputEvent::MouseUp {
                x: 15.0,
                y: 15.0,
                button: 0,
            },
        )
        .unwrap();
    assert_eq!(
        f.navigate.as_deref(),
        Some("http://127.0.0.1:9/dir/x.html"),
        "{:?} {:?}",
        f.unsupported,
        f.console
    );
}

#[test]
fn forms_focus_typing_toggles_and_get_submission() {
    use aeris_ipc::InputEvent;
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let html = "<style>input,button{box-sizing:border-box;margin:0}</style><body style='margin:0'><form action='/search' id=f>\
        <input id=q name=q style='display:block;width:200px;height:20px' value='x'>\
        <input id=c type=checkbox name=c style='display:block;width:20px;height:20px'>\
        <input type=radio name=r value=a checked style='display:block;width:20px;height:20px'>\
        <input id=rb type=radio name=r value=b style='display:block;width:20px;height:20px'>\
        <button name=go value=1 style='display:block;width:60px;height:20px'>Go</button></form>\
        <form method=post id=p><input name=z style='display:block;width:20px;height:20px'></form>\
        <script>var q = document.getElementById('q');\
        q.addEventListener('input', () => console.log('input', q.value));\
        q.addEventListener('focus', () => console.log('focus', document.activeElement === q));\
        document.getElementById('c').addEventListener('change', e => console.log('change', e.target.checked));</script>";
    let base = "http://127.0.0.1:9/page.html";
    h.load_with(
        &fonts,
        &aeris_content::NoFetch,
        DocId(4),
        1,
        base,
        html,
        400,
        400,
    )
    .unwrap();
    let click = |h: &mut RendererHost, y: f32| {
        h.input(
            &fonts,
            DocId(4),
            1,
            400,
            InputEvent::MouseDown {
                x: 5.0,
                y,
                button: 0,
            },
        )
        .unwrap();
        h.input(
            &fonts,
            DocId(4),
            1,
            400,
            InputEvent::MouseUp {
                x: 5.0,
                y,
                button: 0,
            },
        )
        .unwrap()
    };
    let key = |h: &mut RendererHost, k: &str| {
        h.input(
            &fonts,
            DocId(4),
            1,
            400,
            InputEvent::Key {
                down: true,
                key: k.into(),
                code: String::new(),
            },
        )
        .unwrap()
    };
    let f = h
        .input(
            &fonts,
            DocId(4),
            1,
            400,
            InputEvent::MouseDown {
                x: 5.0,
                y: 10.0,
                button: 0,
            },
        )
        .unwrap();
    assert_eq!(f.console, vec!["focus true"]);
    h.input(
        &fonts,
        DocId(4),
        1,
        400,
        InputEvent::MouseUp {
            x: 5.0,
            y: 10.0,
            button: 0,
        },
    )
    .unwrap();
    assert_eq!(key(&mut h, "a").console, vec!["input xa"]);
    assert_eq!(
        key(&mut h, "b c").console,
        Vec::<String>::new(),
        "multi-char keys are not text"
    );
    key(&mut h, " ");
    key(&mut h, "&");
    assert_eq!(key(&mut h, "Backspace").console, vec!["input xa "]);
    let f = key(&mut h, "Enter");
    assert_eq!(
        f.navigate.as_deref(),
        Some("http://127.0.0.1:9/search?q=xa+&r=a")
    );
    assert_eq!(click(&mut h, 30.0).console, vec!["change true"]);
    click(&mut h, 70.0); // radio b
    let f = click(&mut h, 90.0); // button
    assert_eq!(
        f.navigate.as_deref(),
        Some("http://127.0.0.1:9/search?q=xa+&c=on&r=b&go=1")
    );
    // Focus the POST form field (Tab, then click it); Enter submits it with a body.
    h.input(
        &fonts,
        DocId(4),
        1,
        400,
        InputEvent::Key {
            down: true,
            key: "Tab".into(),
            code: String::new(),
        },
    )
    .unwrap();
    let f = click(&mut h, 110.0);
    assert_eq!(f.navigate, None);
    key(&mut h, "é");
    let f = key(&mut h, "Enter");
    assert_eq!(f.navigate.as_deref(), Some("http://127.0.0.1:9/page.html"));
    assert_eq!(
        f.navigate_body,
        Some((
            "application/x-www-form-urlencoded".to_string(),
            b"z=%C3%A9".to_vec()
        ))
    );
}

fn tiny_server(conns: usize, respond: fn(&str) -> String) -> u16 {
    use std::io::{BufRead, BufReader, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(conns) {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            loop {
                let mut x = String::new();
                if r.read_line(&mut x).unwrap() == 0 || x == "\r\n" {
                    break;
                }
            }
            let path = first.split(' ').nth(1).unwrap_or("").to_string();
            let _ = s.write_all(respond(&path).as_bytes());
        }
    });
    port
}

#[test]
fn fetch_same_origin_and_cors() {
    let a = tiny_server(1, |_| {
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Secret: 1\r\nSet-Cookie: s=1\r\nContent-Length: 9\r\n\r\n{\"v\":42}\n".into()
    });
    let b = tiny_server(2, |p| {
        if p == "/open" {
            "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Type: text/plain\r\nX-Hidden: 1\r\nContent-Length: 4\r\n\r\nopen".into()
        } else {
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 6\r\n\r\nsecret".into()
        }
    });
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let doc_url = format!("http://127.0.0.1:{a}/index.html");
    let fetcher = aeris_content::NetFetcher {
        policy: aeris_net::Policy::default(),
        document: aeris_net::parse_url(&doc_url, None).unwrap(),
        storage: None,
        cookies: None,
    };
    let html = format!(
        "<script>\
         fetch('/data.json').then(r => {{ console.log('same', r.type, r.headers.get('x-secret'), r.headers.get('set-cookie')); return r.json(); }}).then(j => console.log('v', j.v));\
         fetch('http://127.0.0.1:{b}/open').then(r => {{ console.log('cors', r.type, r.headers.get('content-type'), r.headers.get('x-hidden')); return r.text(); }}).then(t => console.log('text', t));\
         fetch('http://127.0.0.1:{b}/closed').then(r => r.text()).then(t => console.log('LEAK', t), e => console.log('blocked', e.name));\
         fetch('http://127.0.0.1:1/put', {{method: 'PUT', body: 'x'}}).catch(e => console.log('put', e.message.includes('preflight')));\
         fetch('http://127.0.0.1:1/json', {{method: 'POST', body: '{{}}', headers: {{'content-type': 'application/json'}}}}).catch(e => console.log('json', e.message.includes('preflight')));\
         fetch('http://127.0.0.1:1/plain', {{method: 'POST', body: 'x'}}).catch(e => console.log('plain', e.message.includes('preflight')));\
         </script>"
    );
    let f = h
        .load_with(&fonts, &fetcher, DocId(11), 1, &doc_url, &html, 200, 100)
        .unwrap();
    let mut c = f.console.clone();
    c.sort();
    assert_eq!(
        c,
        vec![
            "blocked TypeError",
            "cors cors text/plain null",
            // Not CORS-safelisted: refused before connecting. A text/plain POST is
            // safelisted and is sent (port 1 refuses the connection).
            "json true",
            "plain false",
            "put true",
            "same basic 1 null",
            "text open",
            "v 42",
        ]
    );
}

#[test]
fn local_storage_persists_per_origin() {
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let dir = std::env::temp_dir().join(format!("aeris-ls-{}", std::process::id()));
    let profile = std::rc::Rc::new(aeris_storage::Profile::open(&dir).unwrap());
    let run = |h: &mut RendererHost, url: &str, js: &str, epoch: u32| {
        let u = aeris_net::parse_url(url, None).unwrap();
        let fetcher = aeris_content::NetFetcher {
            policy: aeris_net::Policy::default(),
            storage: aeris_content::OriginStorage::for_document(profile.clone(), &u),
            cookies: None,
            document: u,
        };
        let html = format!("<script>{js}</script>");
        h.load_with(&fonts, &fetcher, DocId(20), epoch, url, &html, 100, 100)
            .unwrap()
            .console
    };
    let c = run(&mut h, "http://127.0.0.1:1/a", "localStorage.setItem('k', 'v1'); localStorage.setItem('n', 5); sessionStorage.setItem('s', 'x'); console.log(localStorage.length, localStorage.getItem('n'), localStorage.key(0), sessionStorage.getItem('s'))", 1);
    assert_eq!(c, vec!["2 5 k x"]);
    let c = run(&mut h, "http://127.0.0.1:1/other-page", "console.log(localStorage.getItem('k'), localStorage.getItem('missing'), sessionStorage.length); localStorage.removeItem('n')", 2);
    assert_eq!(
        c,
        vec!["v1 null 0"],
        "persisted for the same origin; sessionStorage is per page"
    );
    let c = run(
        &mut h,
        "http://127.0.0.1:2/",
        "console.log(localStorage.length)",
        3,
    );
    assert_eq!(c, vec!["0"], "different port = different origin");
    let c = run(
        &mut h,
        "http://127.0.0.1:1/",
        "console.log(localStorage.length); localStorage.clear()",
        4,
    );
    assert_eq!(c, vec!["1"]);
    let c = run(
        &mut h,
        "http://127.0.0.1:1/",
        "console.log(localStorage.length)",
        5,
    );
    assert_eq!(c, vec!["0"]);
    // Without storage for the document (e.g. opaque origin), access throws SecurityError.
    let f = h
        .render(
            &fonts,
            DocId(21),
            1,
            "<script>try { localStorage.getItem('x') } catch (e) { console.log(e.name) }</script>",
            100,
            100,
        )
        .unwrap();
    assert_eq!(f.console, vec!["SecurityError"]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cookies_document_cookie_and_fetch_credentials() {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(2) {
            let mut s = s.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let c = req
                .lines()
                .find_map(|l| l.strip_prefix("Cookie: "))
                .unwrap_or("-")
                .to_string();
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n{c}", c.len()).as_bytes());
        }
    });
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let doc_url = format!("http://127.0.0.1:{port}/page");
    let doc = aeris_net::parse_url(&doc_url, None).unwrap();
    let jar = std::rc::Rc::new(std::cell::RefCell::new(aeris_net::CookieJar::new()));
    assert!(jar
        .borrow_mut()
        .set(&doc, "session=s3cret; Path=/; HttpOnly", false));
    let fetcher = aeris_content::NetFetcher {
        policy: aeris_net::Policy::default(),
        document: doc.clone(),
        storage: None,
        cookies: Some(jar.clone()),
    };
    let other = port.wrapping_add(1); // nothing listens here: cross-origin fetch fails, but must carry no cookies
    let html = format!(
        "<script>document.cookie = 'theme=dark; Path=/'; document.cookie = 'session=stolen';\
         console.log('js', document.cookie);\
         fetch('/echo').then(r => r.text()).then(t => console.log('sent', t));\
         fetch('http://127.0.0.1:{other}/x').catch(e => console.log('cross', e.name));</script>"
    );
    let f = h
        .load_with(&fonts, &fetcher, DocId(30), 1, &doc_url, &html, 100, 100)
        .unwrap();
    let mut c = f.console.clone();
    c.sort();
    assert_eq!(
        c,
        vec![
            "cross TypeError",
            "js theme=dark",
            "sent session=s3cret; theme=dark"
        ]
    );
}

#[test]
fn module_scripts_load_through_the_browser() {
    let port = tiny_server(2, |p| {
        match p {
        "/lib.js" => "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: 47\r\n\r\nexport const greet = (n) => 'hello ' + n; //  \n".into(),
        "/main.js" => "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: 39\r\n\r\nimport { greet } from './lib.js'; // x\n".into(),
        _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".into(),
    }
    });
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let doc_url = format!("http://127.0.0.1:{port}/app/index.html");
    let fetcher = aeris_content::NetFetcher {
        policy: aeris_net::Policy::default(),
        document: aeris_net::parse_url(&doc_url, None).unwrap(),
        storage: None,
        cookies: None,
    };
    let html = "<script type=module>import { greet } from '/lib.js'; console.log(greet('module'), typeof window.greet);</script>\
        <script type=module src='/main.js'></script>\
        <script type=module>import x from 'bare-pkg';</script>\
        <script>console.log('classic first');</script>";
    let f = h
        .load_with(&fonts, &fetcher, DocId(40), 1, &doc_url, html, 100, 100)
        .unwrap();
    assert_eq!(f.console[0], "classic first");
    assert_eq!(f.console[1], "hello module undefined");
    assert!(f.console[2].contains("bare specifier"), "{:?}", f.console);
}

#[test]
fn pointer_motion_drives_hover_style_and_mouse_events() {
    use aeris_ipc::InputEvent;
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let html = "<style>#box{width:100px;height:50px;background:rgb(0,0,255)} #box:hover{background:rgb(0,128,0)}</style>\
        <body style='margin:0'><div id=box></div>\
        <script>var b = document.getElementById('box');\
        b.addEventListener('mouseover', e => console.log('over', e.target.id));\
        b.addEventListener('mouseenter', e => console.log('enter', e.bubbles));\
        b.addEventListener('mouseout', e => console.log('out', e.target.id));\
        b.addEventListener('mouseleave', e => console.log('leave'));\
        b.addEventListener('mousemove', e => console.log('move', e.clientX, e.clientY));</script>";
    let f = h.render(&fonts, DocId(9), 1, html, 400, 300).unwrap();
    let has = |f: &aeris_content::Frame, c: (u8, u8, u8)| {
        f.list.items.iter().any(|i| {
            matches!(i, Item::Rect { color, w, .. } if (color.0, color.1, color.2) == c && *w == 100.0)
        })
    };
    assert!(has(&f, (0, 0, 255)));
    let mv = |h: &mut RendererHost, x: f32, y: f32| {
        h.input(&fonts, DocId(9), 1, 400, InputEvent::MouseMove { x, y })
            .unwrap()
    };
    let f = mv(&mut h, 10.0, 10.0);
    assert_eq!(f.console, vec!["over box", "enter false", "move 10 10"]);
    assert!(has(&f, (0, 128, 0)), "hover restyled the box");
    let f = mv(&mut h, 12.0, 11.0);
    assert_eq!(f.console, vec!["move 12 11"]);
    let f = mv(&mut h, 300.0, 200.0);
    assert_eq!(f.console, vec!["out box", "leave"]);
    assert!(has(&f, (0, 0, 255)));
}

#[test]
fn viewport_scrolling_fragments_and_scroll_events() {
    use aeris_content::NoFetch;
    use aeris_ipc::InputEvent;
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let html = "<body style='margin:0'><a id=top href='#t' style='display:block;height:20px'>go</a>\
        <div style='height:1000px'></div><div id=t style='height:50px'>target</div><div style='height:1000px'></div>\
        <script>addEventListener('scroll', () => console.log('scroll', scrollY));\
        document.getElementById('t').addEventListener('click', e => console.log('t', e.clientY, e.pageY));</script>";
    // Initial fragment: the indicated element is scrolled into view.
    let f = h
        .load_with(
            &fonts,
            &NoFetch,
            DocId(11),
            1,
            "http://127.0.0.1/p.html#t",
            html,
            400,
            300,
        )
        .unwrap();
    assert_eq!(f.scroll_to, Some((0.0, 1020.0)));
    assert_eq!(f.console, vec!["scroll 1020"]);
    // User scroll back to the top, then a same-document fragment link click scrolls.
    let f = h
        .input(
            &fonts,
            DocId(11),
            1,
            400,
            InputEvent::Scroll { x: 0.0, y: 0.0 },
        )
        .unwrap();
    assert_eq!(f.console, vec!["scroll 0"]);
    assert_eq!(f.scroll_to, None);
    for (down, ev) in [(true, 0), (false, 0)] {
        let e = if down {
            InputEvent::MouseDown {
                x: 5.0,
                y: 5.0,
                button: ev,
            }
        } else {
            InputEvent::MouseUp {
                x: 5.0,
                y: 5.0,
                button: ev,
            }
        };
        let f = h.input(&fonts, DocId(11), 1, 400, e).unwrap();
        if !down {
            assert_eq!(f.navigate, None, "same-document fragment: no navigation");
            assert_eq!(f.scroll_to, Some((0.0, 1020.0)));
            assert_eq!(f.console, vec!["scroll 1020"]);
            assert!(
                !f.unsupported.iter().any(|u| u.contains("fragment")),
                "{:?}",
                f.unsupported
            );
        }
    }
    // Input coordinates are document coordinates; clientY is viewport-relative.
    for down in [true, false] {
        let (x, y) = (5.0, 1030.0);
        let e = if down {
            InputEvent::MouseDown { x, y, button: 0 }
        } else {
            InputEvent::MouseUp { x, y, button: 0 }
        };
        let f = h.input(&fonts, DocId(11), 1, 400, e).unwrap();
        if !down {
            assert_eq!(f.console, vec!["t 10 1030"]);
        }
    }
}

fn storage_fetcher(
    profile: &std::rc::Rc<aeris_storage::Profile>,
    url: &str,
) -> aeris_content::NetFetcher {
    let document = aeris_net::parse_url(url, None).unwrap();
    aeris_content::NetFetcher {
        storage: aeris_content::OriginStorage::for_document(profile.clone(), &document),
        policy: aeris_net::Policy::default(),
        cookies: None,
        document,
    }
}

#[test]
fn storage_two_documents_preserve_committed_keys() {
    use aeris_content::ResourceFetcher;
    let dir = std::env::temp_dir().join(format!("aeris-storage-tabs-{}", std::process::id()));
    let p = std::rc::Rc::new(aeris_storage::Profile::open(&dir).unwrap());
    let a = storage_fetcher(&p, "https://example.test/a");
    let b = storage_fetcher(&p, "https://example.test/b");
    assert!(a.storage_load().unwrap().is_empty());
    assert!(b.storage_set("b", Some("2")));
    assert!(a.storage_set("a", Some("1")));
    assert_eq!(
        storage_fetcher(&p, "https://example.test/c")
            .storage_load()
            .unwrap()
            .len(),
        2
    );
    assert!(b.storage_clear());
    assert!(a.storage_load().unwrap().is_empty());
    drop((a, b, p));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn storage_corrupt_legacy_record_is_preserved() {
    use aeris_content::ResourceFetcher;
    let dir = std::env::temp_dir().join(format!("aeris-storage-corrupt-{}", std::process::id()));
    let p = std::rc::Rc::new(aeris_storage::Profile::open(&dir).unwrap());
    let origin = "https://example.test";
    let filename: String = origin.bytes().map(|b| format!("{b:02x}")).collect();
    let path = dir.join("local-storage").join(filename);
    let a = storage_fetcher(&p, origin);
    for bytes in [
        b"ok\tx\nbroken\n".as_slice(),
        b"k\t\\q\n",
        b"k\tv",
        b"k\tx\nk\ty\n",
        b"k\t\xff\n",
        b"#aeris-local-storage 9\n",
    ] {
        std::fs::write(&path, bytes).unwrap();
        assert!(a.storage_load().is_none());
        assert!(!a.storage_set("k", Some("new")));
        assert!(!a.storage_clear());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
    drop((a, p));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn storage_local_files_lack_shared_authority() {
    let dir = std::env::temp_dir().join(format!("aeris-storage-file-{}", std::process::id()));
    let p = std::rc::Rc::new(aeris_storage::Profile::open(&dir).unwrap());
    assert!(storage_fetcher(&p, "file:///tmp/document.html")
        .storage
        .is_none());
    drop(p);
    std::fs::remove_dir_all(dir).unwrap();
}
