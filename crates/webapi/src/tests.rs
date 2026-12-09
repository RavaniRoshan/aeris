use super::*;

/// Runs normally and in GC stress mode; both must agree on console, errors and final DOM.
fn page(html: &str) -> (aeris_dom::Document, ScriptRun) {
    let doc = aeris_dom::parse(html, aeris_html::Limits::default()).unwrap();
    let (d, r) = run_page_scripts(doc, aeris_js::Limits::default());
    let (d2, r2) = page_stress(html);
    assert_eq!(r, r2, "GC stress changed script results");
    assert_eq!(d.snapshot(), d2.snapshot(), "GC stress changed the DOM");
    (d, r)
}
fn page_stress(html: &str) -> (aeris_dom::Document, ScriptRun) {
    let doc = aeris_dom::parse(html, aeris_html::Limits::default()).unwrap();
    run_page_scripts(
        doc,
        aeris_js::Limits {
            gc_interval: Some(5),
            ..aeris_js::Limits::default()
        },
    )
}
fn body_html(d: &aeris_dom::Document) -> String {
    d.inner_html(d.find_first("body").unwrap())
}

#[test]
fn dom_reads_and_mutations() {
    let html = "<p id=a class='x y'>hi</p><script>
        const p = document.getElementById('a');
        console.log(p.tagName, p.id, p.className, p.textContent, p.nodeType, p.parentNode === document.body);
        const s = document.createElement('span');
        s.textContent = 'new';
        s.setAttribute('data-k', 'v');
        p.appendChild(s);
        document.body.insertBefore(document.createTextNode('T'), p);
        console.log(p.childNodes.length, s.getAttribute('data-k'), document.querySelectorAll('span').length, document.querySelector('.y') === p);
        p.firstChild.remove ? 0 : 0;
        document.body.removeChild(document.querySelector('script'));
    </script>";
    let (d, run) = page(html);
    assert_eq!(run.errors, Vec::<String>::new());
    assert_eq!(run.console, vec!["P a x y hi 1 true", "2 v 1 true"]);
    assert_eq!(
        body_html(&d),
        "T<p id=\"a\" class=\"x y\">hi<span data-k=\"v\">new</span></p>"
    );
}

#[test]
fn wrapper_identity_and_expandos_survive_gc() {
    let html = "<div id=d></div><script>
        const d = document.getElementById('d');
        d.myData = {n: 42};
        for (let i = 0; i < 2000; i++) ({});
        console.log(document.getElementById('d') === d, document.getElementById('d').myData.n);
    </script>";
    let (_, run) = page_stress(html);
    assert_eq!(run.console, vec!["true 42"]);
}

#[test]
fn inner_html_and_style() {
    let html = "<div id=d></div><script>
        const d = document.getElementById('d');
        d.innerHTML = '<b>bold</b> &amp; <i>it</i>';
        d.style.color = 'red';
        d.style.marginTop = '4px';
        console.log(d.innerHTML, d.children.length, d.style.color, d.getAttribute('style'));
        d.style.color = '';
        console.log(d.getAttribute('style'));
    </script>";
    let (d, run) = page(html);
    assert_eq!(run.errors, Vec::<String>::new());
    assert_eq!(
        run.console,
        vec![
            "<b>bold</b> &amp; <i>it</i> 2 red color: red; margin-top: 4px;",
            "margin-top: 4px;"
        ]
    );
    assert!(body_html(&d).contains("<div id=\"d\" style=\"margin-top: 4px;\"><b>bold</b>"));
}

#[test]
fn events_capture_bubble_and_default_prevented() {
    let html = "<div id=o><span id=i></span></div><script>
        const log = [];
        const o = document.getElementById('o'), i = document.getElementById('i');
        o.addEventListener('ping', e => log.push('o-capture:' + e.eventPhase), true);
        o.addEventListener('ping', e => log.push('o-bubble:' + e.eventPhase));
        i.addEventListener('ping', function (e) { log.push('i:' + e.eventPhase + ':' + (this === i) + ':' + (e.target === i)); e.preventDefault() });
        document.addEventListener('ping', e => { log.push('doc'); e.stopPropagation() });
        window.addEventListener('ping', () => log.push('window-never'));
        const ev = new Event('ping', {bubbles: true, cancelable: true});
        const r = i.dispatchEvent(ev);
        console.log(log.join(' '), r, ev.defaultPrevented);
        const nb = new Event('ping');
        log.length = 0; i.dispatchEvent(nb); console.log(log.join(' '));
    </script>";
    let (_, run) = page(html);
    assert_eq!(run.errors, Vec::<String>::new());
    assert_eq!(
        run.console,
        vec![
            "o-capture:1 i:2:true:true o-bubble:3 doc false true",
            "o-capture:1 i:2:true:true"
        ]
    );
}

#[test]
fn lifecycle_events_and_timers() {
    let html = "<script>
        const order = [];
        document.addEventListener('DOMContentLoaded', () => order.push('dcl'));
        window.addEventListener('load', () => order.push('load'));
        setTimeout(() => { order.push('t20'); console.log(order.join()) }, 20);
        const id = setTimeout(() => order.push('cancelled'), 5);
        clearTimeout(id);
        setTimeout((a, b) => order.push('t0:' + a + b), 0, 'x', 'y');
        queueMicrotask(() => order.push('micro'));
        order.push('script');
        let n = 0; const iv = setInterval(() => { if (++n == 3) clearInterval(iv) }, 1);
    </script>";
    let (_, run) = page(html);
    assert_eq!(run.errors, Vec::<String>::new());
    assert_eq!(run.console, vec!["script,micro,dcl,load,t0:xy,t20"]);
}

#[test]
fn errors_are_reported_and_later_scripts_still_run() {
    let html = "<script>null.x</script><script src=a.js></script><script type=module>1</script>
        <script type='text/template'>not js</script><script>console.log('second'); document.body.appendChild(5)</script>
        <script>try { document.querySelector('a:has(b)') } catch (e) { console.log(e.name) }</script>";
    let (_, run) = page(html);
    assert_eq!(run.console, vec!["second", "TypeError"]);
    assert_eq!(run.errors.len(), 2, "{:?}", run.errors);
    assert!(
        run.errors[0].contains("Cannot read properties of null"),
        "{:?}",
        run.errors
    );
    assert!(run.errors[1].contains("TypeError"), "{:?}", run.errors);
    assert!(run
        .unsupported
        .contains(&"external scripts (no network)".to_string()));
    assert!(run.unsupported.contains(&"module scripts".to_string()));
}

#[test]
fn hierarchy_errors_throw_dom_exceptions() {
    let html = "<div id=a><div id=b></div></div><script>
        const a = document.getElementById('a'), b = document.getElementById('b');
        try { b.appendChild(a) } catch (e) { console.log(e.name) }
        try { a.removeChild(document.body) } catch (e) { console.log(e.name) }
        try { document.createElement('1bad') } catch (e) { console.log(e.name) }
    </script>";
    let (_, run) = page(html);
    assert_eq!(
        run.console,
        vec![
            "HierarchyRequestError",
            "NotFoundError",
            "InvalidCharacterError"
        ]
    );
}

#[test]
fn runaway_scripts_are_terminated() {
    let doc = aeris_dom::parse(
        "<script>while (true) {}</script><p>after</p>",
        aeris_html::Limits::default(),
    )
    .unwrap();
    let (d, run) = run_page_scripts(
        doc,
        aeris_js::Limits {
            max_steps: 100_000,
            ..aeris_js::Limits::default()
        },
    );
    assert!(
        run.errors
            .iter()
            .any(|e| e.contains("execution budget exhausted")),
        "{:?}",
        run.errors
    );
    assert!(body_html(&d).contains("after"));
}

/// Fake layout: every element with an id "bN" is a 10*N px square at (N, 2N); others have no box.
struct FakeLayout;
impl LayoutQueries for FakeLayout {
    fn boxes(&mut self, doc: &Document, node: NodeId) -> Vec<BoxGeom> {
        let n: f32 = match doc.attr(node, "id").and_then(|i| i.strip_prefix('b')) {
            Some(v) => v.parse().unwrap_or(0.0),
            None => return vec![],
        };
        vec![BoxGeom {
            border: [n, 2.0 * n, 10.0 * n, 10.0 * n],
            border_widths: [1.0; 4],
            inline: false,
        }]
    }
    fn computed_style(&mut self, doc: &Document, node: NodeId) -> Option<Vec<(String, String)>> {
        doc.name(node)?;
        Some(vec![
            ("display".into(), "block".into()),
            ("background-color".into(), "rgb(0, 128, 0)".into()),
        ])
    }
    fn element_at(&mut self, doc: &Document, _: f32, _: f32) -> Option<NodeId> {
        doc.descendants(doc.root)
            .into_iter()
            .find(|n| doc.attr(*n, "id") == Some("b3"))
    }
    fn viewport(&self) -> (f32, f32) {
        (800.0, 600.0)
    }
}

#[test]
fn layout_queries_and_input_events() {
    let html = "<body><div id=b3></div><script>
        var d = document.getElementById('b3');
        var r = d.getBoundingClientRect();
        console.log(r.x, r.y, r.width, r.right, d.offsetWidth, d.clientWidth, d.clientTop, r instanceof DOMRect);
        var cs = getComputedStyle(d);
        console.log(cs.display, cs.backgroundColor, cs.getPropertyValue('background-color'), cs.length, innerWidth);
        console.log(document.elementFromPoint(5, 5) === d, document.elementFromPoint(-1, 5));
        d.addEventListener('click', function (e) {
            console.log(e.type, e.clientX, e.clientY, e.button, e.isTrusted, e instanceof MouseEvent, e.target === d);
            e.preventDefault();
            d.textContent = 'clicked';
        });
        document.body.addEventListener('keydown', function (e) { console.log(e.key, e.code, e instanceof KeyboardEvent); });
        var m = new MouseEvent('click', {clientX: 4, ctrlKey: 1});
        console.log(m.clientX, m.ctrlKey, m.button, new KeyboardEvent('keyup', {key: 'a'}).key);
        </script>";
    let doc = aeris_dom::parse(html, aeris_html::Limits::default()).unwrap();
    let (mut page, run) = Page::load(
        doc,
        aeris_js::Limits::default(),
        Box::new(FakeLayout),
        Box::new(NoScripts),
        "about:blank",
    );
    assert_eq!(run.errors, Vec::<String>::new());
    assert_eq!(
        run.console,
        vec![
            "3 6 30 33 30 28 1 true",
            "block rgb(0, 128, 0) rgb(0, 128, 0) 2 800",
            "true null",
            "4 true 0 a",
        ]
    );
    let target = page
        .document()
        .descendants(page.document().root)
        .into_iter()
        .find(|n| page.document().attr(*n, "id") == Some("b3"));
    let click = UiEvent::Mouse {
        kind: "click".into(),
        x: 7.0,
        y: 8.5,
        button: 0,
        buttons: 0,
    };
    let epoch = page.document().epoch;
    let (r, allowed) = page.dispatch_ui_event(&click, target);
    assert_eq!(r.console, vec!["click 7 8.5 0 true true true"]);
    assert!(!allowed, "preventDefault cancels the default action");
    assert!(page.document().epoch > epoch);
    let key = UiEvent::Key {
        kind: "keydown".into(),
        key: "Enter".into(),
        code: "Enter".into(),
    };
    let (r, allowed) = page.dispatch_ui_event(&key, None);
    assert_eq!(r.console, vec!["Enter Enter true"]);
    assert!(allowed);
    // Without layout, getComputedStyle reports NotSupportedError.
    let (_, run) = page_stress("<div></div><script>try { getComputedStyle(document.querySelector('div')); } catch (e) { console.log(e.name); }</script>");
    assert_eq!(run.console, vec!["NotSupportedError"]);
}

#[test]
fn location_reports_url_and_records_navigation() {
    let html = "<script>console.log(location.href, location.protocol, location.host, location.pathname, location.search, location.hash, location.origin, document.URL === location.href, document.location === location);
        location.href = '../other.html';</script>";
    let doc = aeris_dom::parse(html, aeris_html::Limits::default()).unwrap();
    let (mut page, run) = Page::load(
        doc,
        aeris_js::Limits::default(),
        Box::new(NoLayout),
        Box::new(NoScripts),
        "http://127.0.0.1:8000/dir/page.html?q=1#frag",
    );
    assert_eq!(run.errors, Vec::<String>::new());
    assert_eq!(run.console, vec!["http://127.0.0.1:8000/dir/page.html?q=1#frag http: 127.0.0.1:8000 /dir/page.html ?q=1 #frag http://127.0.0.1:8000 true true"]);
    assert_eq!(
        page.take_navigation().map(|n| n.url).as_deref(),
        Some("http://127.0.0.1:8000/other.html")
    );
    assert_eq!(page.take_navigation(), None);
}

struct FakeNet;
impl PageLoader for FakeNet {
    fn fetch_script(&mut self, _: &str) -> Result<String, String> {
        Err(String::new())
    }
    fn fetch(
        &mut self,
        url: &str,
        method: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<FetchResponse, String> {
        if url.ends_with("/down") {
            return Err("connection refused".into());
        }
        Ok(FetchResponse {
            url: url.to_string(),
            status: if url.ends_with("/missing") { 404 } else { 200 },
            status_text: "OK".into(),
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("x-a".into(), "1".into()),
                ("x-a".into(), "2".into()),
            ],
            body: format!(
                "{{\"m\":\"{method}\",\"n\":[1,2],\"b\":{:?}}}",
                body.map(|(ct, b)| format!("{ct}|{}", String::from_utf8_lossy(b)))
                    .unwrap_or_default()
            )
            .into_bytes(),
            redirected: false,
            kind: "basic",
        })
    }
}

#[test]
fn fetch_text_json_headers_and_errors() {
    let html = "<script>
        fetch('api').then(r => { console.log(r.status, r.ok, r.url, r.type, r.headers.get('content-type'), r.headers.get('X-A'), r.headers.has('nope'), r.bodyUsed); return r.json(); })
          .then(j => console.log('json', j.m, j.n.length));
        fetch('/missing', {method: 'head'}).then(r => r.text()).then(t => console.log('head', JSON.stringify(t)));
        fetch('/down').catch(e => console.log(e.name, e.message));
        fetch('/x', {method: 'post', body: 'hi'}).then(r => r.json()).then(j => console.log('post', j.m, j.b));
        fetch('/x', {method: 'PUT', body: '{}', headers: {'Content-Type': 'application/json'}}).then(r => r.json()).then(j => console.log('put', j.m, j.b));
        fetch('/x', {method: 'DELETE'}).then(r => r.json()).then(j => console.log('delete', j.m, JSON.stringify(j.b)));
        fetch('/x', {body: 'x'}).catch(e => console.log('getbody', e.name));
        fetch('/x', {method: 'TRACE'}).catch(e => console.log('trace', e.name));
        fetch('/x', {method: 'POST', body: 'x', headers: {'X-Custom': '1'}}).catch(e => console.log(e.name, e.message));
        fetch('/x', {method: 'POST', body: {}}).catch(e => console.log(e.name, e.message));
        fetch('api').then(r => { r.text(); return r.text(); }).catch(e => console.log('reuse', e.name));
        </script>";
    let doc = aeris_dom::parse(html, aeris_html::Limits::default()).unwrap();
    let (_, run) = Page::load(
        doc,
        aeris_js::Limits::default(),
        Box::new(NoLayout),
        Box::new(FakeNet),
        "http://127.0.0.1:8000/app/index.html",
    );
    assert_eq!(run.errors, Vec::<String>::new());
    let mut c = run.console.clone();
    c.sort();
    assert_eq!(
        c,
        vec![
            "200 true http://127.0.0.1:8000/app/api basic application/json 1, 2 false false",
            "TypeError Failed to fetch: connection refused",
            "TypeError fetch: body of this type is not supported (strings only)",
            "TypeError fetch: request header x-custom is not supported",
            "delete DELETE \"\"",
            "getbody TypeError",
            "head \"\"",
            "json GET 2",
            "post POST text/plain;charset=UTF-8|hi",
            "put PUT application/json|{}",
            "reuse TypeError",
            "trace TypeError",
        ]
    );
}

/// FakeLayout with a 2000 px tall document.
struct TallLayout;
impl LayoutQueries for TallLayout {
    fn boxes(&mut self, doc: &Document, node: NodeId) -> Vec<BoxGeom> {
        FakeLayout.boxes(doc, node)
    }
    fn computed_style(&mut self, doc: &Document, node: NodeId) -> Option<Vec<(String, String)>> {
        FakeLayout.computed_style(doc, node)
    }
    fn element_at(&mut self, doc: &Document, x: f32, y: f32) -> Option<NodeId> {
        FakeLayout.element_at(doc, x, y)
    }
    fn viewport(&self) -> (f32, f32) {
        (800.0, 600.0)
    }
    fn content_size(&mut self, _: &Document) -> (f32, f32) {
        (800.0, 2000.0)
    }
}

#[test]
fn window_scroll_position_requests_and_events() {
    let html = "<body><div id=b30></div><script>
        var de = document.documentElement;
        console.log(scrollY, de.scrollTop, document.scrollingElement === de, de.scrollHeight);
        addEventListener('scroll', function () { console.log('scroll', scrollX, scrollY); });
        scrollTo(0, 100);
        console.log(scrollY, pageYOffset, de.scrollTop, document.getElementById('b30').getBoundingClientRect().y);
        scrollBy({top: 5000});
        console.log(scrollY);
        window.scroll(0, -5);
        de.scrollTop = 40;
        console.log(scrollY);
        document.getElementById('b30').scrollIntoView();
        console.log(scrollY);
        </script>";
    let doc = aeris_dom::parse(html, aeris_html::Limits::default()).unwrap();
    let (mut page, run) = Page::load(
        doc,
        aeris_js::Limits::default(),
        Box::new(TallLayout),
        Box::new(NoScripts),
        "about:blank",
    );
    assert_eq!(run.errors, Vec::<String>::new());
    assert_eq!(
        run.console,
        vec!["0 0 true 2000", "100 100 100 -40", "1400", "40", "60"]
    );
    // The browser applies the final position; one scroll event fires for the batch.
    assert_eq!(page.take_scroll_request(), Some((0.0, 60.0)));
    assert_eq!(page.take_scroll_request(), None);
    let r = page.fire_scroll_event();
    assert_eq!(r.console, vec!["scroll 0 60"]);
    assert!(page.fire_scroll_event().console.is_empty());
    // User scrolling (from the browser) updates the position without a request.
    let r = page.set_scroll(0.0, 250.0);
    assert_eq!(r.console, vec!["scroll 0 250"]);
    assert_eq!(page.take_scroll_request(), None);
    let r = page.set_scroll(0.0, 250.0);
    assert!(r.console.is_empty());
}

#[test]
fn form_submission_methods_and_encodings() {
    use crate::forms::{submission, Submission};
    let html = "<form id=a action='/x?old=1'><input name='k' value='a b&c'><input name=n value=\"l1\nl2\"></form>\
        <form id=b method=POST action=/p><input name='q' value='a b'><input name=e value='é'></form>\
        <form id=c method=post enctype=text/plain action=/t><input name=a value='1 2'><input name=b value=x></form>\
        <form id=d method=post enctype=multipart/form-data action=/m><input name='f\"n' value='v'><textarea name=t>a\nb</textarea></form>\
        <form id=e method=dialog></form>\
        <form id=f action=/get><button id=s formmethod=post formaction=/over formenctype=text/plain name=s value=1>go</button></form>";
    let doc = aeris_dom::parse(html, aeris_html::Limits::default()).unwrap();
    let id = |i: &str| {
        doc.descendants(doc.root)
            .into_iter()
            .find(|n| doc.attr(*n, "id") == Some(i))
            .unwrap()
    };
    let base = "http://127.0.0.1:9/dir/page.html";
    let sub = |f: &str, s: Option<NodeId>| submission(&doc, id(f), s, base);
    // GET replaces the action's query.
    assert_eq!(
        sub("a", None).unwrap(),
        Submission {
            url: "http://127.0.0.1:9/x?k=a+b%26c&n=l1%0D%0Al2".into(),
            body: None
        }
    );
    assert_eq!(
        sub("b", None).unwrap(),
        Submission {
            url: "http://127.0.0.1:9/p".into(),
            body: Some((
                "application/x-www-form-urlencoded".into(),
                b"q=a+b&e=%C3%A9".to_vec()
            ))
        }
    );
    assert_eq!(
        sub("c", None).unwrap().body,
        Some(("text/plain".into(), b"a=1 2\r\nb=x\r\n".to_vec()))
    );
    let m = sub("d", None).unwrap();
    let (ct, body) = m.body.unwrap();
    let boundary = ct
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap()
        .to_string();
    let body = String::from_utf8(body).unwrap();
    assert_eq!(
        body,
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"f%22n\"\r\n\r\nv\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"t\"\r\n\r\na\r\nb\r\n--{boundary}--\r\n"
        )
    );
    assert!(sub("e", None).unwrap_err().contains("dialog"));
    // Submitter overrides (formmethod, formaction, formenctype).
    assert_eq!(
        sub("f", Some(id("s"))).unwrap(),
        Submission {
            url: "http://127.0.0.1:9/over".into(),
            body: Some(("text/plain".into(), b"s=1\r\n".to_vec()))
        }
    );
}
