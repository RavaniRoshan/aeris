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
        <script>try { document.querySelector('a::before') } catch (e) { console.log(e.name) }</script>";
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
