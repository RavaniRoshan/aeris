//! Renderer process and its browser-side host (M4).
//!
//! The renderer is treated as compromised: it receives HTML, sandboxes itself before reading
//! anything, and returns display lists. The host validates everything it receives, serves only
//! fonts from its own catalog, enforces timeouts and reports crashes without affecting other
//! renderers.
#![forbid(unsafe_code)]

use aeris_ipc::{
    read_frame, validate_frame, write_frame, DocId, IpcError, ToBrowser, ToRenderer,
    PROTOCOL_VERSION,
};
use aeris_layout::DisplayList;
use aeris_text::{FontCatalog, FontData, FontSource, Fonts, LocalFonts};
use std::cell::RefCell;
use std::collections::HashMap;
#[cfg(unix)]
use std::os::fd::AsFd;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(windows)]
use std::os::windows::io::{FromRawHandle, IntoRawHandle};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Bidirectional IPC channel: Unix socket pair on Unix; anonymous pipe pair on
/// Windows (parent writes, child reads via its stdin handle). All framing goes
/// through aeris-ipc's read_frame/write_frame over Read+Write.
#[cfg(unix)]
type Channel = UnixStream;
#[cfg(windows)]
struct Channel {
    read: std::fs::File,
    write: std::fs::File,
}
#[cfg(windows)]
impl Channel {
    fn pair() -> std::io::Result<(Channel, Channel)> {
        // SAFETY-critical FFI is avoided: std has no anonymous-pipe constructor,
        // so this Windows path is intentionally unsupported at runtime — the
        // sandbox already fails closed there (enter_renderer_sandbox returns
        // Unsupported before any channel use in renderer_loop on Windows...
        // except the pair is created by the *browser* host. Returning an error
        // here makes RendererHost::spawn fail with HostError::Spawn, which the
        // desktop reports as "cannot start renderer" — fail-closed, no panic.
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Windows renderer IPC channel not yet implemented (sandbox is Unsupported on Windows)",
        ))
    }
}
#[cfg(windows)]
impl std::io::Write for Channel {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        std::io::Write::write(&mut self.write, buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        std::io::Write::flush(&mut self.write)
    }
}
#[cfg(windows)]
impl std::io::Read for Channel {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        std::io::Read::read(&mut self.read, buf)
    }
}
#[cfg(windows)]
impl std::io::Read for &Channel {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut f = &self.read;
        std::io::Read::read(&mut f, buf)
    }
}
#[cfg(windows)]
impl std::io::Write for &Channel {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut f = &self.write;
        std::io::Write::write(&mut f, buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        let mut f = &self.write;
        std::io::Write::flush(&mut f)
    }
}

// ---------- renderer side ----------

fn send(s: &Channel, m: &ToBrowser) {
    if write_frame(&mut &*s, &m.encode()).is_err() {
        std::process::exit(0); // browser went away
    }
}

fn recv(s: &Channel) -> ToRenderer {
    match read_frame(&mut &*s).and_then(|b| ToRenderer::decode(&b)) {
        Ok(m) => m,
        Err(IpcError::Closed) => std::process::exit(0),
        Err(e) => panic!("renderer: protocol error from browser: {e:?}"),
    }
}

struct BrokeredFonts {
    chan: Rc<Channel>,
    catalog: FontCatalog,
    data: RefCell<HashMap<u32, Option<FontData>>>,
    fallback: RefCell<HashMap<char, Option<u32>>>,
}

impl FontSource for BrokeredFonts {
    fn catalog(&self) -> &FontCatalog {
        &self.catalog
    }
    fn load(&self, face: u32) -> Option<FontData> {
        if let Some(d) = self.data.borrow().get(&face) {
            return d.clone();
        }
        send(&self.chan, &ToBrowser::NeedFont { face });
        let r = match recv(&self.chan) {
            ToRenderer::FontData {
                face: f,
                file_index,
                data,
            } if f == face => Some((Arc::new(data), file_index)),
            ToRenderer::FontMissing { face: f } if f == face => None,
            m => panic!("renderer: unexpected reply to NeedFont: {m:?}"),
        };
        self.data.borrow_mut().insert(face, r.clone());
        r
    }
    fn fallback(&self, c: char) -> Option<u32> {
        if let Some(v) = self.fallback.borrow().get(&c) {
            return *v;
        }
        send(&self.chan, &ToBrowser::NeedFallback { ch: c as u32 });
        let r = match recv(&self.chan) {
            ToRenderer::FallbackReply { ch, face } if ch == c as u32 => face,
            m => panic!("renderer: unexpected reply to NeedFallback: {m:?}"),
        };
        self.fallback.borrow_mut().insert(c, r);
        r
    }
}

type RFonts = Fonts<BrokeredFonts>;

/// Maximum subresource requests per page load (stylesheets, images, scripts).
const MAX_RESOURCES: usize = 256;

type Fetched = Result<(String, String, Rc<Vec<u8>>), String>;

/// Subresources requested from the browser (the renderer has no network access). Results
/// are cached per page by absolute URL.
struct ResourceBroker {
    chan: Rc<Channel>,
    base: Option<url::Url>,
    next: std::cell::Cell<u32>,
    cache: RefCell<HashMap<String, Fetched>>,
    images: RefCell<HashMap<String, Option<aeris_layout::DecodedImage>>>,
}

impl ResourceBroker {
    fn resolve(&self, base: Option<&str>, href: &str) -> Option<url::Url> {
        let base = match base.and_then(|b| url::Url::parse(b).ok()) {
            Some(b) => Some(b),
            None => self.base.clone(),
        };
        match &base {
            Some(b) => b.join(href.trim()).ok(),
            None => url::Url::parse(href.trim()).ok(),
        }
    }

    fn get(&self, u: &url::Url, kind: aeris_ipc::ResourceKind) -> Fetched {
        let key = u.as_str().to_string();
        if let Some(r) = self.cache.borrow().get(&key) {
            return r.clone();
        }
        if self.cache.borrow().len() >= MAX_RESOURCES {
            return Err("too many subresources".into());
        }
        let req = self.next.get();
        self.next.set(req.wrapping_add(1));
        send(
            &self.chan,
            &ToBrowser::NeedResource {
                req,
                kind,
                url: key.clone(),
            },
        );
        let r = match recv(&self.chan) {
            ToRenderer::Resource { req: r, result } if r == req => {
                result.map(|(u, m, d)| (u, m, Rc::new(d)))
            }
            m => panic!("renderer: unexpected reply to NeedResource: {m:?}"),
        };
        self.cache.borrow_mut().insert(key, r.clone());
        r
    }
}

impl aeris_layout::ImageSource for ResourceBroker {
    fn image(&self, src: &str) -> Option<aeris_layout::DecodedImage> {
        let u = self.resolve(None, src)?;
        if let Some(i) = self.images.borrow().get(u.as_str()) {
            return i.clone();
        }
        let img = self
            .get(&u, aeris_ipc::ResourceKind::Image)
            .ok()
            .and_then(|(_, _, bytes)| aeris_image::decode(&bytes).ok())
            .map(|i| aeris_layout::DecodedImage {
                width: i.width,
                height: i.height,
                rgba: Rc::new(i.rgba),
            });
        self.images
            .borrow_mut()
            .insert(u.as_str().to_string(), img.clone());
        img
    }
}

/// Maximum fetch() calls per page.
const MAX_FETCHES: u32 = 1000;

/// External classic scripts and fetch() through the broker.
struct BrokerScripts(Rc<ResourceBroker>, u32);
impl BrokerScripts {
    fn req(&self) -> u32 {
        let r = self.0.next.get();
        self.0.next.set(r.wrapping_add(1));
        r
    }
    fn ack(&self, req: u32) -> bool {
        match recv(&self.0.chan) {
            ToRenderer::StorageAck { req: r, ok } if r == req => ok,
            _ => panic!("renderer: unexpected storage acknowledgement"),
        }
    }
}

/// Module loading through the broker: URL specifiers only (no import maps), JavaScript MIME
/// types required (HTML "fetch a single module script").
struct BrokerModules(Rc<ResourceBroker>);
impl aeris_js::modules::ModuleHost for BrokerModules {
    fn resolve(&mut self, referrer: &str, specifier: &str) -> Result<String, String> {
        let s = specifier.trim();
        let relative = s.starts_with('/') || s.starts_with("./") || s.starts_with("../");
        if let Ok(u) = url::Url::parse(s) {
            return Ok(u.to_string());
        }
        if !relative {
            return Err(format!(
                "bare specifier '{s}' (import maps are not supported)"
            ));
        }
        let base = url::Url::parse(referrer).map_err(|e| e.to_string())?;
        base.join(s)
            .map(|u| u.to_string())
            .map_err(|e| e.to_string())
    }
    fn load(&mut self, u: &str) -> Result<String, String> {
        let parsed = url::Url::parse(u).map_err(|e| e.to_string())?;
        let (_, mime, bytes) = self.0.get(&parsed, aeris_ipc::ResourceKind::Script)?;
        if !matches!(
            mime.as_str(),
            "text/javascript"
                | "application/javascript"
                | "application/x-javascript"
                | "text/ecmascript"
                | "application/ecmascript"
        ) {
            return Err(format!(
                "module script has non-JavaScript MIME type '{mime}'"
            ));
        }
        Ok(aeris_encoding::decode(
            &bytes,
            aeris_encoding::Encoding::Utf8,
        ))
    }
}

impl aeris_webapi::PageLoader for BrokerScripts {
    fn module_host(&mut self) -> Option<Box<dyn aeris_js::modules::ModuleHost>> {
        Some(Box::new(BrokerModules(self.0.clone())))
    }
    fn document_cookie(&mut self) -> String {
        let req = self.req();
        send(&self.0.chan, &ToBrowser::CookieGet { req });
        match recv(&self.0.chan) {
            ToRenderer::CookieValue { req: r, value } if r == req => value,
            m => panic!("renderer: unexpected reply to CookieGet: {m:?}"),
        }
    }
    fn set_document_cookie(&mut self, value: &str) {
        let req = self.req();
        send(
            &self.0.chan,
            &ToBrowser::CookieSet {
                req,
                value: value.chars().take(8192).collect(),
            },
        );
        match recv(&self.0.chan) {
            ToRenderer::CookieValue { req: r, .. } if r == req => {}
            m => panic!("renderer: unexpected reply to CookieSet: {m:?}"),
        }
    }
    fn local_storage(&mut self) -> Option<Vec<(String, String)>> {
        let req = self.req();
        send(&self.0.chan, &ToBrowser::StorageLoad { req });
        match recv(&self.0.chan) {
            ToRenderer::StorageItems { req: r, items } if r == req => items,
            _ => panic!("renderer: unexpected storage load reply"),
        }
    }
    fn local_storage_set(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        let req = self.req();
        send(
            &self.0.chan,
            &ToBrowser::StorageSet {
                req,
                key: key.to_string(),
                value: value.map(String::from),
            },
        );
        if self.ack(req) {
            Ok(())
        } else {
            Err("quota".into())
        }
    }
    fn local_storage_clear(&mut self) {
        let req = self.req();
        send(&self.0.chan, &ToBrowser::StorageClear { req });
        self.ack(req);
    }
    fn fetch(
        &mut self,
        url: &str,
        method: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<aeris_webapi::FetchResponse, String> {
        if self.1 >= MAX_FETCHES {
            return Err("too many fetch() requests".into());
        }
        self.1 += 1;
        let b = &self.0;
        let req = b.next.get();
        b.next.set(req.wrapping_add(1));
        send(
            &b.chan,
            &ToBrowser::Fetch {
                req,
                url: url.to_string(),
                method: method.to_string(),
                body: body.map(|(ct, b)| (ct.to_string(), b.to_vec())),
            },
        );
        let page_origin = b.base.as_ref().map(|u| u.origin());
        match recv(&b.chan) {
            ToRenderer::FetchResult { req: r, result } if r == req => result.map(|f| {
                let same = url::Url::parse(&f.url).ok().map(|u| u.origin()) == page_origin;
                aeris_webapi::FetchResponse {
                    url: f.url,
                    status: f.status,
                    status_text: f.status_text,
                    headers: f.headers,
                    body: f.body,
                    redirected: f.redirected,
                    kind: if same { "basic" } else { "cors" },
                }
            }),
            m => panic!("renderer: unexpected reply to Fetch: {m:?}"),
        }
    }
    fn fetch_script(&mut self, src: &str) -> Result<String, String> {
        let u = self.0.resolve(None, src).ok_or("invalid script URL")?;
        let (_, mime, bytes) = self.0.get(&u, aeris_ipc::ResourceKind::Script)?;
        // Fetch 'script' destination: reject types that are certainly not JavaScript
        // (HTML 4.12.1 / Fetch "should response to request be blocked due to its MIME type").
        if mime.starts_with("image/")
            || mime.starts_with("audio/")
            || mime.starts_with("video/")
            || mime == "text/csv"
        {
            return Err(format!("refused to execute script with MIME type {mime}"));
        }
        // Classic scripts: BOM, else UTF-8 with replacement (charset attribute not honored).
        Ok(aeris_encoding::decode(
            &bytes,
            aeris_encoding::Encoding::Utf8,
        ))
    }
}

struct Rendered {
    list: DisplayList,
    unsupported: Vec<String>,
    console: Vec<String>,
    title: String,
    navigate: Option<String>,
    /// POST body (Content-Type, bytes) of the navigation (form submission).
    navigate_body: Option<(String, Vec<u8>)>,
    edited_forms: bool,
    scroll_to: Option<(f32, f32)>,
}

/// The document title (HTML "document.title" getter: first <title>, whitespace collapsed),
/// with control characters removed and length capped for the browser UI.
fn document_title(doc: &aeris_dom::Document) -> String {
    let Some(t) = doc.find_first("title") else {
        return String::new();
    };
    let raw = doc.text_content(t);
    let collapsed: String = raw.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for c in collapsed.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > 200 {
            break;
        }
        out.push(c);
    }
    out
}

const MAX_CONSOLE_LINES: usize = 1000;
const MAX_CONSOLE_LINE: usize = 2000;
/// Live documents kept per renderer for input events (oldest evicted first).
const MAX_PAGES: usize = 8;

/// Style loader: external stylesheets through the broker, font metrics for ex/ch.
struct PageStyleLoader<'a>(&'a RFonts, &'a ResourceBroker);
impl aeris_style::StyleLoader for PageStyleLoader<'_> {
    fn load(&self, base: Option<&str>, href: &str) -> Option<(String, String)> {
        let u = self.1.resolve(base, href)?;
        let (final_url, mime, bytes) = self.1.get(&u, aeris_ipc::ResourceKind::Stylesheet).ok()?;
        // Stylesheets must be text/css (or untyped local files); others are ignored.
        if !(mime == "text/css" || mime.is_empty() || mime == "application/octet-stream") {
            return None;
        }
        Some((aeris_encoding::decode_css(&bytes, None), final_url))
    }
    fn resolve(&self, base: Option<&str>, href: &str) -> String {
        self.1
            .resolve(base, href)
            .map(|u| u.to_string())
            .unwrap_or_else(|| href.to_string())
    }
    fn font_ratios(&self, families: &[String], weight: u16, italic: bool) -> Option<(f32, f32)> {
        self.0.font_ratios(families, weight, italic)
    }
}

/// Style + layout of a document, recomputed when the document's epoch changes.
struct LayoutState {
    fonts: Rc<RFonts>,
    res: Rc<ResourceBroker>,
    w: u32,
    h: u32,
    cache: Option<Cached>,
}

struct Cached {
    epoch: u64,
    styles: aeris_style::Styles,
    layout: aeris_layout::Layout,
    boxes: HashMap<aeris_dom::NodeId, Vec<aeris_webapi::BoxGeom>>,
}

impl LayoutState {
    fn ctx(&self) -> aeris_style::Context {
        aeris_style::Context {
            viewport_w: self.w as f32,
            viewport_h: self.h as f32,
            scripting: true,
        }
    }
    fn ensure(&mut self, doc: &aeris_dom::Document) -> &Cached {
        if self.cache.as_ref().is_none_or(|c| c.epoch != doc.epoch) {
            let ctx = self.ctx();
            let styles =
                aeris_style::compute_with(doc, ctx, &PageStyleLoader(&self.fonts, &self.res));
            let layout = aeris_layout::layout_with(doc, &styles, &*self.fonts, ctx, &*self.res);
            let mut boxes = HashMap::new();
            if let Some(r) = &layout.root {
                collect_boxes(r, 0.0, 0.0, &mut boxes);
            }
            self.cache = Some(Cached {
                epoch: doc.epoch,
                styles,
                layout,
                boxes,
            });
        }
        self.cache.as_ref().unwrap()
    }
}

/// Border boxes of element fragments in document coordinates.
fn collect_boxes(
    f: &aeris_layout::Fragment,
    ox: f32,
    oy: f32,
    out: &mut HashMap<aeris_dom::NodeId, Vec<aeris_webapi::BoxGeom>>,
) {
    use aeris_layout::FragKind;
    let (x, y) = (ox + f.x, oy + f.y);
    let (node, style, inline) = match &f.kind {
        FragKind::Box { node, style, .. } => (*node, Some(style), false),
        FragKind::InlineBox { node, style, .. } => (*node, Some(style), true),
        _ => (None, None, false),
    };
    if let (Some(n), Some(s)) = (node, style) {
        let bw = s.border_width;
        out.entry(n).or_default().push(aeris_webapi::BoxGeom {
            border: [x, y, f.w, f.h],
            border_widths: bw,
            inline,
        });
    }
    for c in &f.children {
        collect_boxes(c, x, y, out);
    }
}

/// The layout state shared between the renderer loop and the page's script realm.
#[derive(Clone)]
struct SharedLayout(Rc<RefCell<LayoutState>>);

impl aeris_webapi::LayoutQueries for SharedLayout {
    fn boxes(
        &mut self,
        doc: &aeris_dom::Document,
        node: aeris_dom::NodeId,
    ) -> Vec<aeris_webapi::BoxGeom> {
        let mut st = self.0.borrow_mut();
        st.ensure(doc).boxes.get(&node).cloned().unwrap_or_default()
    }
    fn computed_style(
        &mut self,
        doc: &aeris_dom::Document,
        node: aeris_dom::NodeId,
    ) -> Option<Vec<(String, String)>> {
        let mut st = self.0.borrow_mut();
        let c = st.ensure(doc);
        let s = c.styles.get(node)?;
        let first = c.boxes.get(&node).and_then(|b| b.first()).copied();
        let mut out = vec![];
        for p in aeris_style::serialize::SERIALIZED_PROPERTIES {
            let mut v = s.serialize(p).unwrap_or_default();
            // Resolved values (CSSOM 9): width/height are used values for boxes that are not
            // inline (content box; percentages of padding resolve against the border box width).
            if let Some(b) = first.filter(|b| !b.inline) {
                let pad = |l: aeris_style::Lpa| l.resolve(Some(b.border[2])).unwrap_or(0.0);
                let bw = b.border_widths;
                if *p == "width" {
                    let w = if s.border_box_sizing {
                        b.border[2]
                    } else {
                        b.border[2] - bw[1] - bw[3] - pad(s.padding[1]) - pad(s.padding[3])
                    };
                    v = aeris_style::serialize::px(w.max(0.0));
                } else if *p == "height" {
                    let h = if s.border_box_sizing {
                        b.border[3]
                    } else {
                        b.border[3] - bw[0] - bw[2] - pad(s.padding[0]) - pad(s.padding[2])
                    };
                    v = aeris_style::serialize::px(h.max(0.0));
                }
            }
            out.push((p.to_string(), v));
        }
        Some(out)
    }
    fn element_at(
        &mut self,
        doc: &aeris_dom::Document,
        x: f32,
        y: f32,
    ) -> Option<aeris_dom::NodeId> {
        let mut st = self.0.borrow_mut();
        aeris_layout::hit_test(&st.ensure(doc).layout, x, y)
    }
    fn content_size(&mut self, doc: &aeris_dom::Document) -> (f32, f32) {
        let mut st = self.0.borrow_mut();
        let (w, h) = (st.w as f32, st.h as f32);
        let l = &st.ensure(doc).layout;
        (l.width.max(w), l.height.max(h))
    }
    fn viewport(&self) -> (f32, f32) {
        let st = self.0.borrow();
        (st.w as f32, st.h as f32)
    }
}

struct LivePage {
    epoch: u32,
    url: Option<url::Url>,
    page: aeris_webapi::Page,
    layout: SharedLayout,
    /// Pending mousedown (button, target) for click synthesis.
    down: Option<(u8, Option<aeris_dom::NodeId>)>,
    /// Value of the focused text control when it gained focus (for `change` on blur).
    focus_value: Option<String>,
    /// The user changed form state (typed text, toggled controls).
    edited: bool,
}

fn clip_console(lines: &[String]) -> Vec<String> {
    let mut console: Vec<String> = lines
        .iter()
        .take(MAX_CONSOLE_LINES)
        .map(|l| l.chars().take(MAX_CONSOLE_LINE).collect())
        .collect();
    if lines.len() > MAX_CONSOLE_LINES {
        console.push("(console output truncated)".into());
    }
    console
}

fn frame_of(p: &LivePage, extra_unsupported: Vec<String>, console: Vec<String>) -> Rendered {
    let mut st = p.layout.0.borrow_mut();
    let c = st.ensure(p.page.document());
    let mut unsupported = extra_unsupported;
    for u in c
        .styles
        .unsupported
        .iter()
        .chain(c.layout.unsupported.iter())
    {
        if !unsupported.contains(u) {
            unsupported.push(u.clone());
        }
    }
    Rendered {
        list: aeris_layout::display_list(&c.layout),
        unsupported,
        console,
        title: document_title(p.page.document()),
        navigate: None,
        navigate_body: None,
        edited_forms: p.edited,
        scroll_to: None,
    }
}

fn load_page(
    fonts: &Rc<RFonts>,
    chan: &Rc<Channel>,
    doc_url: &str,
    html: &str,
    w: u32,
    h: u32,
    epoch: u32,
) -> Result<(LivePage, Rendered), String> {
    let doc =
        aeris_dom::parse(html, aeris_html::Limits::default()).map_err(|e| format!("{e:?}"))?;
    // Scripts run inside the sandboxed renderer with step and heap budgets.
    let js_limits = aeris_js::Limits {
        max_duration: Some(std::time::Duration::from_secs(5)),
        max_heap_objects: 4_000_000,

        ..aeris_js::Limits::default()
    };
    let res = Rc::new(ResourceBroker {
        chan: chan.clone(),
        base: url::Url::parse(doc_url).ok(),
        next: std::cell::Cell::new(1),
        cache: RefCell::new(HashMap::new()),
        images: RefCell::new(HashMap::new()),
    });
    let layout = SharedLayout(Rc::new(RefCell::new(LayoutState {
        fonts: fonts.clone(),
        res: res.clone(),
        w,
        h,
        cache: None,
    })));
    let (page, run) = aeris_webapi::Page::load(
        doc,
        js_limits,
        Box::new(layout.clone()),
        Box::new(BrokerScripts(res, 0)),
        doc_url,
    );
    let lines: Vec<String> = run
        .console
        .iter()
        .chain(run.errors.iter())
        .cloned()
        .collect();
    let mut live = LivePage {
        epoch,
        url: url::Url::parse(doc_url).ok(),
        page,
        layout,
        down: None,
        focus_value: None,
        edited: false,
    };
    let mut lines = lines;
    let mut unsupported = run.unsupported;
    // Initial navigation to a URL with a fragment: scroll to the indicated element.
    if let Some(f) = live
        .url
        .as_ref()
        .and_then(|u| u.fragment())
        .map(str::to_string)
    {
        live.page.scroll_to_fragment(&f);
    }
    let sr = live.page.fire_scroll_event();
    lines.extend(sr.console.into_iter().chain(sr.errors));
    unsupported.extend(sr.unsupported);
    let mut r = frame_of(&live, unsupported, clip_console(&lines));
    if let Some(n) = live.page.take_navigation() {
        r.navigate = Some(n.url);
        r.navigate_body = n.body;
    }
    r.scroll_to = live.page.take_scroll_request();
    Ok((live, r))
}

/// Activation behavior of a click (HTML 4.6.1 follow the hyperlink, subset): the nearest
/// `a`/`area` ancestor with an `href`, resolved against the document URL. Same-document
/// fragment links do not navigate: they scroll to the fragment (`scroll_to_fragment`);
/// `javascript:` URLs are reported unsupported.
fn link_target(
    p: &LivePage,
    target: Option<aeris_dom::NodeId>,
    unsupported: &mut Vec<String>,
    fragment: &mut Option<String>,
) -> Option<String> {
    let doc = p.page.document();
    let mut n = target;
    while let Some(id) = n {
        if matches!(doc.name(id), Some("a") | Some("area")) {
            if let Some(href) = doc.attr(id, "href") {
                let base = p.url.as_ref()?;
                let u = base.join(href.trim()).ok()?;
                if u.scheme() == "javascript" {
                    unsupported.push("javascript: URLs".into());
                    return None;
                }
                let mut a = u.clone();
                a.set_fragment(None);
                let mut b = base.clone();
                b.set_fragment(None);
                if a == b && u.fragment().is_some() {
                    *fragment = u.fragment().map(str::to_string);
                    return None;
                }
                return Some(u.to_string());
            }
        }
        n = doc.node(id).and_then(|x| x.parent);
    }
    None
}

/// Follow the hyperlink at or above `target`: a cross-document URL becomes a navigation
/// request; a same-document fragment scrolls (no history entry or `hashchange` yet).
fn follow_link(p: &mut LivePage, target: Option<aeris_dom::NodeId>, fx: &mut Effects) {
    let mut u = vec![];
    let mut frag = None;
    if let Some(n) = link_target(p, target, &mut u, &mut frag) {
        fx.navigate = Some(n);
        fx.navigate_body = None;
    }
    fx.unsupported.extend(u);
    if let Some(f) = frag {
        p.page.scroll_to_fragment(&f);
    }
}

/// Collects script output and requests from the events a default action fires.
#[derive(Default)]
struct Effects {
    lines: Vec<String>,
    unsupported: Vec<String>,
    navigate: Option<String>,
    navigate_body: Option<(String, Vec<u8>)>,
}

impl Effects {
    fn fire(
        &mut self,
        p: &mut LivePage,
        ty: &str,
        target: aeris_dom::NodeId,
        bubbles: bool,
        cancelable: bool,
    ) -> bool {
        let (run, allowed) = p.page.fire_event(ty, target, bubbles, cancelable);
        self.absorb(run);
        allowed
    }
    fn ui(
        &mut self,
        p: &mut LivePage,
        e: &aeris_webapi::UiEvent,
        target: Option<aeris_dom::NodeId>,
    ) -> bool {
        let (run, allowed) = p.page.dispatch_ui_event(e, target);
        self.absorb(run);
        allowed
    }
    fn absorb(&mut self, run: aeris_webapi::ScriptRun) {
        self.lines.extend(run.console);
        self.lines.extend(run.errors);
        self.unsupported.extend(run.unsupported);
    }
}

/// Focus update steps (HTML 6.6.4, simplified): blur/focusout on the old element, `change`
/// for an edited text control, focus/focusin on the new one.
fn set_focus(p: &mut LivePage, new: Option<aeris_dom::NodeId>, fx: &mut Effects) {
    use aeris_webapi::forms;
    let old = p.page.document().focused;
    if old == new {
        return;
    }
    p.page.document_mut().set_focused(new);
    if let Some(o) = old {
        if forms::is_text_control(p.page.document(), o) {
            let now = p.page.document().control_value(o);
            if p.focus_value.as_ref().is_some_and(|v| *v != now) {
                fx.fire(p, "change", o, true, false);
            }
        }
        fx.fire(p, "blur", o, false, false);
        fx.fire(p, "focusout", o, true, false);
    }
    p.focus_value = new.map(|n| p.page.document().control_value(n));
    if let Some(n) = new {
        fx.fire(p, "focus", n, false, false);
        fx.fire(p, "focusin", n, true, false);
    }
}

/// Submit a form (HTML 4.10.21.3 subset): fire `submit` (cancelable), then request the
/// GET navigation; unsupported methods are reported.
fn submit_form(
    p: &mut LivePage,
    form: aeris_dom::NodeId,
    submitter: Option<aeris_dom::NodeId>,
    fx: &mut Effects,
) {
    if !fx.fire(p, "submit", form, true, true) {
        return;
    }
    let url = p.url.as_ref().map(|u| u.to_string()).unwrap_or_default();
    match aeris_webapi::forms::submission(p.page.document(), form, submitter, &url) {
        Ok(sub) => {
            fx.navigate = Some(sub.url);
            fx.navigate_body = sub.body;
        }
        Err(e) => fx.unsupported.push(e),
    }
}

/// Activation behavior of a clicked element (checkbox, radio, submit/reset buttons, labels).
/// Returns true if an activation behavior ran (links are handled by the caller).
fn activate(p: &mut LivePage, t: aeris_dom::NodeId, fx: &mut Effects, depth: u32) -> bool {
    use aeris_webapi::forms;
    let doc = p.page.document();
    let mut n = Some(t);
    while let Some(id) = n {
        let name = doc.name(id).unwrap_or("").to_string();
        if doc.attr(id, "disabled").is_some()
            && matches!(name.as_str(), "input" | "button" | "select" | "textarea")
        {
            return true;
        }
        match name.as_str() {
            "input" => {
                let ty = forms::input_type(doc, id);
                match ty.as_str() {
                    "checkbox" => {
                        p.edited = true;
                        let v = !doc.checkedness(id);
                        p.page.document_mut().set_checkedness(id, v);
                        fx.fire(p, "input", id, true, false);
                        fx.fire(p, "change", id, true, false);
                    }
                    "radio" => {
                        p.edited = true;
                        if !doc.checkedness(id) {
                            forms::check_radio(p.page.document_mut(), id);
                            fx.fire(p, "input", id, true, false);
                            fx.fire(p, "change", id, true, false);
                        }
                    }
                    "submit" | "image" => {
                        if let Some(f) = forms::form_owner(doc, id) {
                            submit_form(p, f, Some(id), fx);
                        }
                    }
                    "reset" => {
                        if let Some(f) = forms::form_owner(doc, id) {
                            if fx.fire(p, "reset", f, true, true) {
                                forms::reset(p.page.document_mut(), f);
                            }
                        }
                    }
                    _ => {}
                }
                return true;
            }
            "button" => {
                let ty = doc.attr(id, "type").map(|t| t.trim().to_ascii_lowercase());
                if let Some(f) = forms::form_owner(doc, id) {
                    match ty.as_deref() {
                        Some("reset") => {
                            if fx.fire(p, "reset", f, true, true) {
                                forms::reset(p.page.document_mut(), f);
                            }
                        }
                        Some("button") => {}
                        _ => submit_form(p, f, Some(id), fx),
                    }
                }
                return true;
            }
            "label" if depth == 0 => {
                // The labeled control: `for` target, else the first labelable descendant.
                let control = match doc.attr(id, "for") {
                    Some(f) => {
                        let f = f.to_string();
                        doc.descendants(doc.root)
                            .into_iter()
                            .find(|x| doc.attr(*x, "id") == Some(f.as_str()))
                    }
                    None => doc.descendants(id).into_iter().find(|x| {
                        matches!(
                            doc.name(*x),
                            Some("input" | "select" | "textarea" | "button")
                        )
                    }),
                };
                if let Some(c) = control.filter(|c| *c != t) {
                    if forms::is_focusable(p.page.document(), c) {
                        set_focus(p, Some(c), fx);
                    }
                    let click = aeris_webapi::UiEvent::Mouse {
                        kind: "click".into(),
                        x: 0.0,
                        y: 0.0,
                        button: 0,
                        buttons: 0,
                    };
                    if fx.ui(p, &click, Some(c)) {
                        activate(p, c, fx, depth + 1);
                    }
                }
                return true;
            }
            "a" | "area" => return false,
            _ => {}
        }
        n = doc.node(id).and_then(|x| x.parent);
    }
    false
}

/// Default action of a keydown at the focused element (text editing, implicit submission,
/// Space/Enter activation, Tab focus navigation).
fn key_default(p: &mut LivePage, key: &str, fx: &mut Effects) {
    use aeris_webapi::forms;
    let focused = p.page.document().focused;
    if key == "Tab" {
        let next = forms::next_focusable(p.page.document(), focused);
        set_focus(p, next, fx);
        return;
    }
    let Some(f) = focused else { return };
    let doc = p.page.document();
    if forms::is_text_control(doc, f) {
        let is_area = doc.name(f) == Some("textarea");
        let mut v = doc.control_value(f);
        let max = doc
            .attr(f, "maxlength")
            .and_then(|m| m.trim().parse::<usize>().ok());
        let changed = match key {
            "Backspace" => v.pop().is_some(),
            "Enter" if is_area => {
                v.push('\n');
                true
            }
            "Enter" => {
                // Implicit submission (HTML 4.10.21.2).
                if let Some(form) = forms::form_owner(doc, f) {
                    submit_form(p, form, None, fx);
                }
                false
            }
            k if k.chars().count() == 1 && max.is_none_or(|m| v.chars().count() < m) => {
                v.push_str(k);
                true
            }
            _ => false,
        };
        if changed {
            p.edited = true;
            p.page.document_mut().set_control_value(f, v);
            fx.fire(p, "input", f, true, false);
        }
        return;
    }
    let activates = match doc.name(f) {
        Some("input") => {
            matches!(
                forms::input_type(doc, f).as_str(),
                "checkbox" | "radio" | "submit" | "reset" | "button"
            ) && key == " "
                || (key == "Enter"
                    && matches!(
                        forms::input_type(doc, f).as_str(),
                        "submit" | "reset" | "button"
                    ))
        }
        Some("button") => key == " " || key == "Enter",
        Some("a" | "area") => key == "Enter",
        _ => false,
    };
    if activates {
        let click = aeris_webapi::UiEvent::Mouse {
            kind: "click".into(),
            x: 0.0,
            y: 0.0,
            button: 0,
            buttons: 0,
        };
        if fx.ui(p, &click, Some(f)) && !activate(p, f, fx, 0) {
            follow_link(p, Some(f), fx);
        }
    }
}

/// Apply one input event: hit test, dispatch, synthesize click (mousedown and mouseup on the
/// same element with the same button), run default actions, and render the resulting frame.
fn handle_input(p: &mut LivePage, ev: &aeris_ipc::InputEvent) -> Rendered {
    use aeris_ipc::InputEvent;
    use aeris_webapi::UiEvent;
    let mut fx = Effects::default();
    let hit = |p: &LivePage, x: f32, y: f32| {
        let mut st = p.layout.0.borrow_mut();
        aeris_layout::hit_test(&st.ensure(p.page.document()).layout, x, y)
    };
    match ev {
        InputEvent::MouseDown { x, y, button } => {
            let t = hit(p, *x, *y);
            p.down = Some((*button, t));
            let e = UiEvent::Mouse {
                kind: "mousedown".into(),
                x: *x,
                y: *y,
                button: *button as i16,
                buttons: 1 << button,
            };
            if fx.ui(p, &e, t) && *button == 0 {
                let ft = aeris_webapi::forms::focus_target(p.page.document(), t);
                set_focus(p, ft, &mut fx);
            }
        }
        InputEvent::MouseUp { x, y, button } => {
            let t = hit(p, *x, *y);
            let mk = |kind: &str| UiEvent::Mouse {
                kind: kind.into(),
                x: *x,
                y: *y,
                button: *button as i16,
                buttons: 0,
            };
            fx.ui(p, &mk("mouseup"), t);
            if let Some((b, dt)) = p.down.take() {
                // Click requires the same button and target (UI Events 3.4.3, simplified:
                // no common-ancestor retargeting).
                if b == *button && dt == t && t.is_some_and(|n| p.page.document().node(n).is_some())
                {
                    let kind = if *button == 0 { "click" } else { "auxclick" };
                    let allowed = fx.ui(p, &mk(kind), t);
                    if allowed && *button == 0 && !activate(p, t.unwrap(), &mut fx, 0) {
                        follow_link(p, t, &mut fx);
                    }
                }
            }
        }
        InputEvent::MouseMove { x, y } => {
            let t = hit(p, *x, *y);
            let mk = |kind: &str| UiEvent::Mouse {
                kind: kind.into(),
                x: *x,
                y: *y,
                button: 0,
                buttons: 0,
            };
            let old = p
                .page
                .document()
                .hovered
                .filter(|o| p.page.document().node(*o).is_some());
            if old != t {
                // UI Events 4.3.3 event order: mouseout, mouseleave (innermost first) on the
                // old chain; mouseover, mouseenter (outermost first) on the new chain.
                // Simplified: no relatedTarget.
                let chain = |p: &LivePage, n: Option<aeris_dom::NodeId>| {
                    let mut v = vec![];
                    let mut c = n;
                    while let Some(id) = c {
                        v.push(id);
                        c = p.page.document().node(id).and_then(|x| x.parent);
                    }
                    v
                };
                let (oc, nc) = (chain(p, old), chain(p, t));
                if let Some(o) = old {
                    fx.ui(p, &mk("mouseout"), Some(o));
                    for n in oc.iter().filter(|n| !nc.contains(n)) {
                        if p.page.document().name(*n).is_some() {
                            fx.ui(p, &mk("mouseleave"), Some(*n));
                        }
                    }
                }
                p.page.document_mut().set_hovered(t);
                if let Some(n) = t {
                    fx.ui(p, &mk("mouseover"), Some(n));
                    for n in nc.iter().rev().filter(|n| !oc.contains(n)) {
                        if p.page.document().name(*n).is_some() {
                            fx.ui(p, &mk("mouseenter"), Some(*n));
                        }
                    }
                }
            }
            if t.is_some() {
                fx.ui(p, &mk("mousemove"), t);
            }
        }
        InputEvent::Scroll { x, y } => {
            let run = p.page.set_scroll(*x, *y);
            fx.absorb(run);
        }
        InputEvent::Key { down, key, code } => {
            let e = UiEvent::Key {
                kind: if *down { "keydown" } else { "keyup" }.into(),
                key: key.clone(),
                code: code.clone(),
            };
            let target = p.page.document().focused;
            if fx.ui(p, &e, target) && *down {
                key_default(p, key, &mut fx);
            }
        }
    }
    // Scroll steps for positions changed by script during this input.
    let run = p.page.fire_scroll_event();
    fx.absorb(run);
    let mut r = frame_of(p, fx.unsupported, clip_console(&fx.lines));
    // Script-requested navigation (location, form.submit()) takes precedence.
    match p.page.take_navigation() {
        Some(n) => {
            r.navigate = Some(n.url);
            r.navigate_body = n.body;
        }
        None => {
            r.navigate = fx.navigate;
            r.navigate_body = fx.navigate_body;
        }
    }
    r.scroll_to = p.page.take_scroll_request();
    r
}

/// Entry point of a renderer process. The page loop runs on a thread with a large
/// stack (256 MiB virtual): the recursive-descent JS parser and tree walks use
/// native stack proportional to nesting depth, and the engine's own depth/stack
/// guards (crates/js parser) remain the fail-safe that turns exhaustion into a
/// page error instead of memory unsafety. The sandbox is entered on the main
/// thread first (seccomp/unshare apply per-thread-group state needed before any
/// thread parses untrusted input — actually seccomp filters and namespaces are
/// process-wide, and no_new_privs/rlimits likewise; entering here before spawning
/// guarantees the worker inherits the lockdown). The IPC channel fd is duplicated
/// before sandboxing because fcntl is denied afterwards.
pub fn renderer_main() -> ! {
    // The page loop runs on a thread with a large stack (256 MiB virtual): the
    // recursive-descent JS parser and tree walks use native stack proportional
    // to nesting depth, and the engine's own depth/stack guards remain the
    // fail-safe that turns exhaustion into a page error.
    //
    // Order matters: thread creation (clone) is denied by the seccomp filter as
    // soon as it is installed, so the worker is spawned first and the sandbox is
    // entered inside it. unshare(2) requires a single-threaded caller for
    // CLONE_NEWUSER safety in general, but here the caller thread is the only
    // thread that will ever parse untrusted input; the main thread merely joins
    // and exits without touching content. seccomp is installed with TSYNC, so
    // the filter applies to every thread in the process (including the joiner,
    // which then cannot spawn anything either — exactly what we want).
    #[cfg(unix)]
    let chan0 = match std::io::stdin().as_fd().try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => {
            eprintln!("renderer: no IPC channel on stdin: {e}");
            std::process::exit(2);
        }
    };
    #[cfg(windows)]
    let chan0 = {
        eprintln!("renderer: Windows IPC channel not implemented (sandbox Unsupported)");
        std::process::exit(3);
    };
    let worker = std::thread::Builder::new()
        .name("aeris-renderer".into())
        .stack_size(256 << 20);
    #[cfg(unix)]
    let spawned = worker.spawn(move || renderer_loop(chan0));
    #[cfg(windows)]
    let spawned = worker.spawn(move || renderer_loop(()));
    match spawned {
        Ok(h) => {
            // A panicking worker must surface as a crashed renderer (exit != 0),
            // exactly as a main-thread panic did before threading.
            match h.join() {
                Ok(()) => std::process::exit(0),
                Err(_) => std::process::exit(101),
            }
        }
        Err(e) => {
            eprintln!("renderer: cannot start worker thread: {e}");
            std::process::exit(4);
        }
    }
}

#[cfg(windows)]
fn renderer_loop(_chan0: ()) -> ! {
    // Unreachable in practice: renderer_main exits (3) before spawning on
    // Windows because the sandbox fails closed there. Kept so the crate
    // compiles; never processes content.
    eprintln!("renderer: Windows loop unimplemented (sandbox Unsupported)");
    std::process::exit(3);
}

#[cfg(unix)]
fn renderer_loop(chan0: std::os::fd::OwnedFd) -> ! {
    let report = match aeris_sandbox::enter_renderer_sandbox() {
        Ok(r) => r,
        Err(e) => {
            // Fail closed: never process content without the sandbox.
            eprintln!("renderer: sandbox unavailable: {e:?}");
            std::process::exit(3);
        }
    };
    #[cfg(unix)]
    let chan = Rc::new(Channel::from(chan0));
    #[cfg(windows)]
    let chan = Rc::new({
        eprintln!("renderer: unreachable on Windows (sandbox fails closed first)");
        std::process::exit(3);
    });
    send(
        &chan,
        &ToBrowser::Ready {
            version: PROTOCOL_VERSION,
            pid: std::process::id(),
            seccomp: report.seccomp,
            namespaces: report.namespaces,
        },
    );
    let catalog = match recv(&chan) {
        ToRenderer::Init { version, catalog } if version == PROTOCOL_VERSION => catalog,
        _ => panic!("renderer: expected Init message"),
    };
    let fonts = Rc::new(Fonts::new(BrokeredFonts {
        chan: chan.clone(),
        catalog,
        data: RefCell::new(HashMap::new()),
        fallback: RefCell::new(HashMap::new()),
    }));
    let mut pages: Vec<(DocId, LivePage)> = vec![];
    let reply = |doc: DocId, epoch: u32, r: Result<Rendered, String>| match r {
        Ok(r) => send(
            &chan,
            &ToBrowser::Frame {
                doc,
                epoch,
                list: r.list,
                unsupported: r.unsupported,
                console: r.console,
                title: r.title,
                navigate: r.navigate,
                navigate_body: r.navigate_body,
                edited_forms: r.edited_forms,
                scroll_to: r.scroll_to,
            },
        ),
        Err(message) => send(
            &chan,
            &ToBrowser::LoadError {
                doc,
                epoch,
                message,
            },
        ),
    };
    loop {
        match recv(&chan) {
            ToRenderer::Load {
                doc,
                epoch,
                width,
                height,
                url,
                html,
            } => {
                pages.retain(|(d, _)| *d != doc);
                match load_page(&fonts, &chan, &url, &html, width, height, epoch) {
                    Ok((live, r)) => {
                        if pages.len() >= MAX_PAGES {
                            pages.remove(0);
                        }
                        pages.push((doc, live));
                        reply(doc, epoch, Ok(r));
                    }
                    Err(e) => reply(doc, epoch, Err(e)),
                }
            }
            ToRenderer::Input { doc, epoch, event } => {
                match pages
                    .iter_mut()
                    .find(|(d, p)| *d == doc && p.epoch == epoch)
                {
                    Some((_, p)) => {
                        let r = handle_input(p, &event);
                        reply(doc, epoch, Ok(r));
                    }
                    None => reply(doc, epoch, Err("unknown document or stale epoch".into())),
                }
            }
            ToRenderer::Probe => {
                // `std::fs::read` is not reachable inside the sandbox (openat is denied);
                // attempting it exercises exactly the boundary this probe verifies.
                let allowed = std::fs::read("/etc/passwd").is_ok();
                send(
                    &chan,
                    &ToBrowser::ProbeResult {
                        file_read_allowed: allowed,
                    },
                );
            }
            ToRenderer::CrashForTesting => panic!("renderer: crash requested for testing"),
            ToRenderer::Shutdown => std::process::exit(0),
            m => panic!("renderer: unexpected message {m:?}"),
        }
    }
}

// ---------- browser side ----------

#[derive(Debug)]
pub enum HostError {
    Spawn(std::io::ErrorKind),
    /// Renderer refused to start because it could not sandbox itself.
    SandboxUnavailable,
    Crashed(String),
    Timeout,
    Protocol(IpcError),
    Load(String),
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub list: DisplayList,
    pub unsupported: Vec<String>,
    /// Page console output (page content: do not log unless the user enabled it).
    pub console: Vec<String>,
    /// Document title (untrusted page content: escape before display).
    pub title: String,
    /// Navigation requested by the page (absolute URL; untrusted: apply policy first).
    pub navigate: Option<String>,
    /// POST body (Content-Type, bytes) for `navigate` (form submission; untrusted).
    pub navigate_body: Option<(String, Vec<u8>)>,
    /// The user edited form controls on this page.
    pub edited_forms: bool,
    /// Viewport scroll position requested by script (validated: finite, non-negative).
    pub scroll_to: Option<(f32, f32)>,
}

/// Fetches subresources for a renderer, applying the browser's network policy.
/// Returns (final URL, MIME essence, bytes) or an error message.
pub trait ResourceFetcher {
    fn fetch(
        &self,
        kind: aeris_ipc::ResourceKind,
        url: &str,
    ) -> Result<(String, String, Vec<u8>), String>;
    /// `fetch()` from page script: policy, same-origin/CORS and header filtering applied.
    fn fetch_api(
        &self,
        url: &str,
        method: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<aeris_ipc::FetchResponse, String> {
        let _ = (url, method, body);
        Err("network access is not available".into())
    }
    /// localStorage of the document's origin (None: unavailable).
    fn storage_load(&self) -> Option<Vec<(String, String)>> {
        None
    }
    /// `document.cookie` for the document (non-HttpOnly cookies).
    fn cookie_get(&self) -> String {
        String::new()
    }
    fn cookie_set(&self, value: &str) {
        let _ = value;
    }
    fn storage_set(&self, key: &str, value: Option<&str>) -> bool {
        let _ = (key, value);
        false
    }
    fn storage_clear(&self) -> bool {
        false
    }
}

/// localStorage for one document origin, persisted in a profile.
pub struct OriginStorage {
    profile: Rc<aeris_storage::Profile>,
    origin: String,
}

impl OriginStorage {
    /// Only tuple origins have durable storage authority.
    pub fn for_document(
        profile: Rc<aeris_storage::Profile>,
        url: &aeris_net::Url,
    ) -> Option<OriginStorage> {
        let origin = match url.scheme() {
            "http" | "https" => url.origin().ascii_serialization(),
            _ => return None,
        };
        Some(OriginStorage { profile, origin })
    }
}

/// No network: every subresource request fails.
pub struct NoFetch;
impl ResourceFetcher for NoFetch {
    fn fetch(
        &self,
        _: aeris_ipc::ResourceKind,
        _: &str,
    ) -> Result<(String, String, Vec<u8>), String> {
        Err("network access is not available".into())
    }
}

pub struct RendererHost {
    child: Child,
    chan: Channel,
    n_faces: usize,
    pub pid: u32,
    pub namespaces: bool,
    dead: bool,
}

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_LOG_LINES: usize = 200;
const MAX_LOG_LINE: usize = 300;

/// Relay renderer diagnostics to the browser's stderr, bounded in line count and length.
/// Diagnostics stay local (never uploaded).
fn forward_stderr(pid: u32, err: std::process::ChildStderr) {
    use std::io::BufRead;
    let mut n = 0;
    for line in std::io::BufReader::new(err).split(b'\n') {
        let Ok(line) = line else { break };
        n += 1;
        if n > MAX_LOG_LINES {
            continue;
        }
        let text = String::from_utf8_lossy(&line[..line.len().min(MAX_LOG_LINE)]).to_string();
        eprintln!("[renderer {pid}] {text}");
        if n == MAX_LOG_LINES {
            eprintln!("[renderer {pid}] (further output suppressed)");
        }
    }
}

impl RendererHost {
    /// Spawn `exe args...` as a renderer and complete the handshake.
    pub fn spawn(exe: &Path, args: &[&str], catalog: &FontCatalog) -> Result<Self, HostError> {
        #[cfg(unix)]
        let (host, child_end) = Channel::pair().map_err(|e| HostError::Spawn(e.kind()))?;
        #[cfg(windows)]
        let (host, _child_end) = Channel::pair().map_err(|e| HostError::Spawn(e.kind()))?;
        let mut cmd = Command::new(exe);
        cmd.args(args);
        #[cfg(unix)]
        cmd.stdin(Stdio::from(std::os::fd::OwnedFd::from(child_end)));
        let child = cmd
            .stdout(Stdio::null())
            // Never inherit the browser's stderr: it may be a regular file, which the renderer's
            // RLIMIT_FSIZE=0 forbids writing (SIGXFSZ), and the renderer must not write into
            // browser-owned files. A bounded forwarder relays diagnostics instead.
            .stderr(Stdio::piped())
            .env_clear()
            .spawn()
            .map_err(|e| HostError::Spawn(e.kind()))?;
        #[cfg(unix)]
        host.set_read_timeout(Some(TIMEOUT))
            .map_err(|e| HostError::Spawn(e.kind()))?;
        let mut child = child;
        if let Some(err) = child.stderr.take() {
            let pid = child.id();
            std::thread::spawn(move || forward_stderr(pid, err));
        }
        let mut h = RendererHost {
            child,
            chan: host,
            n_faces: catalog.faces.len(),
            pid: 0,
            namespaces: false,
            dead: false,
        };
        match h.recv() {
            Ok(ToBrowser::Ready {
                version,
                pid,
                seccomp,
                namespaces,
            }) => {
                if version != PROTOCOL_VERSION || !seccomp {
                    h.kill();
                    return Err(HostError::SandboxUnavailable);
                }
                h.pid = pid;
                h.namespaces = namespaces;
            }
            Ok(m) => {
                h.kill();
                return Err(HostError::Protocol(IpcError::Invalid(format!(
                    "expected Ready, got {m:?}"
                ))));
            }
            Err(HostError::Crashed(s)) if s.contains("exit status: 3") => {
                return Err(HostError::SandboxUnavailable)
            }
            Err(e) => return Err(e),
        }
        h.send(&ToRenderer::Init {
            version: PROTOCOL_VERSION,
            catalog: catalog.clone(),
        })?;
        Ok(h)
    }

    fn send(&mut self, m: &ToRenderer) -> Result<(), HostError> {
        write_frame(&mut &self.chan, &m.encode()).map_err(|e| self.fail(e))
    }

    fn recv(&mut self) -> Result<ToBrowser, HostError> {
        match read_frame(&mut &self.chan) {
            Ok(b) => ToBrowser::decode(&b).map_err(|e| {
                self.kill();
                HostError::Protocol(e)
            }),
            Err(e) => Err(self.fail(e)),
        }
    }

    fn fail(&mut self, e: IpcError) -> HostError {
        match e {
            IpcError::Io(std::io::ErrorKind::WouldBlock)
            | IpcError::Io(std::io::ErrorKind::TimedOut) => {
                self.kill();
                HostError::Timeout
            }
            IpcError::Closed | IpcError::Io(_) => {
                self.dead = true;
                let status = self
                    .child
                    .wait()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|_| "unknown".into());
                HostError::Crashed(status)
            }
            e => {
                self.kill();
                HostError::Protocol(e)
            }
        }
    }

    fn kill(&mut self) {
        if !self.dead {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.dead = true;
        }
    }

    pub fn is_alive(&self) -> bool {
        !self.dead
    }

    /// Render `html` and return a validated frame, servicing font requests from `fonts`.
    /// Load a document without network access (subresources fail; `about:blank` base).
    pub fn render(
        &mut self,
        fonts: &LocalFonts,
        doc: DocId,
        epoch: u32,
        html: &str,
        width: u32,
        height: u32,
    ) -> Result<Frame, HostError> {
        self.load_with(
            fonts,
            &NoFetch,
            doc,
            epoch,
            "about:blank",
            html,
            width,
            height,
        )
    }

    /// Load a document whose subresources are fetched by `fetcher` (which applies the
    /// browser's network policy). `url` is the document URL (base for relative URLs).
    #[allow(clippy::too_many_arguments)]
    pub fn load_with(
        &mut self,
        fonts: &LocalFonts,
        fetcher: &dyn ResourceFetcher,
        doc: DocId,
        epoch: u32,
        url: &str,
        html: &str,
        width: u32,
        height: u32,
    ) -> Result<Frame, HostError> {
        self.send(&ToRenderer::Load {
            doc,
            epoch,
            width,
            height,
            url: url.to_string(),
            html: html.to_string(),
        })?;
        self.await_frame(fonts, fetcher, doc, epoch, width)
    }

    /// Forward a user input event to a loaded document and wait for the updated frame.
    /// `width` is the viewport width the document was loaded with (frame validation).
    pub fn input(
        &mut self,
        fonts: &LocalFonts,
        doc: DocId,
        epoch: u32,
        width: u32,
        event: aeris_ipc::InputEvent,
    ) -> Result<Frame, HostError> {
        self.input_with(fonts, &NoFetch, doc, epoch, width, event)
    }

    pub fn input_with(
        &mut self,
        fonts: &LocalFonts,
        fetcher: &dyn ResourceFetcher,
        doc: DocId,
        epoch: u32,
        width: u32,
        event: aeris_ipc::InputEvent,
    ) -> Result<Frame, HostError> {
        self.send(&ToRenderer::Input { doc, epoch, event })?;
        self.await_frame(fonts, fetcher, doc, epoch, width)
    }

    fn await_frame(
        &mut self,
        fonts: &LocalFonts,
        fetcher: &dyn ResourceFetcher,
        doc: DocId,
        epoch: u32,
        width: u32,
    ) -> Result<Frame, HostError> {
        loop {
            match self.recv()? {
                ToBrowser::NeedFont { face } => {
                    // Only faces from our own catalog are served; indices are bounds-checked.
                    let reply = match (face as usize) < self.n_faces {
                        true => match fonts.load(face) {
                            Some((data, file_index))
                                if data.len() < aeris_ipc::MAX_MESSAGE - 64 =>
                            {
                                ToRenderer::FontData {
                                    face,
                                    file_index,
                                    data: data.to_vec(),
                                }
                            }
                            _ => ToRenderer::FontMissing { face },
                        },
                        false => {
                            self.kill();
                            return Err(HostError::Protocol(IpcError::Invalid(format!(
                                "font index {face} out of range"
                            ))));
                        }
                    };
                    self.send(&reply)?;
                }
                ToBrowser::NeedFallback { ch } => {
                    let face = char::from_u32(ch).and_then(|c| fonts.fallback(c));
                    self.send(&ToRenderer::FallbackReply { ch, face })?;
                }
                ToBrowser::CookieGet { req } => {
                    let value = fetcher.cookie_get();
                    self.send(&ToRenderer::CookieValue { req, value })?;
                }
                ToBrowser::CookieSet { req, value } => {
                    fetcher.cookie_set(&value);
                    self.send(&ToRenderer::CookieValue {
                        req,
                        value: String::new(),
                    })?;
                }
                ToBrowser::StorageLoad { req } => {
                    let items = fetcher.storage_load();
                    self.send(&ToRenderer::StorageItems { req, items })?;
                }
                ToBrowser::StorageSet { req, key, value } => {
                    let ok = fetcher.storage_set(&key, value.as_deref());
                    self.send(&ToRenderer::StorageAck { req, ok })?;
                }
                ToBrowser::StorageClear { req } => {
                    let ok = fetcher.storage_clear();
                    self.send(&ToRenderer::StorageAck { req, ok })?;
                }
                ToBrowser::Fetch {
                    req,
                    url,
                    method,
                    body,
                } => {
                    let body = body.as_ref().map(|(ct, b)| (ct.as_str(), b.as_slice()));
                    let result = match fetcher.fetch_api(&url, &method, body) {
                        Ok(r) if r.body.len() + 4096 < aeris_ipc::MAX_MESSAGE => Ok(r),
                        Ok(_) => Err("response too large".to_string()),
                        Err(e) => Err(e),
                    };
                    self.send(&ToRenderer::FetchResult { req, result })?;
                }
                ToBrowser::NeedResource { req, kind, url } => {
                    let result = match fetcher.fetch(kind, &url) {
                        Ok((u, m, data))
                            if data.len() + u.len() + m.len() + 64 < aeris_ipc::MAX_MESSAGE =>
                        {
                            Ok((u, m, data))
                        }
                        Ok(_) => Err("resource too large".to_string()),
                        Err(e) => Err(e),
                    };
                    self.send(&ToRenderer::Resource { req, result })?;
                }
                ToBrowser::Frame {
                    doc: d,
                    epoch: e,
                    list,
                    unsupported,
                    console,
                    title,
                    navigate,
                    navigate_body,
                    edited_forms,
                    scroll_to,
                } => {
                    if d != doc || e != epoch {
                        self.kill();
                        return Err(HostError::Protocol(IpcError::Invalid(
                            "stale or foreign frame".into(),
                        )));
                    }
                    if let Err(err) = validate_frame(&list, self.n_faces, width as f32) {
                        self.kill();
                        return Err(HostError::Protocol(err));
                    }
                    return Ok(Frame {
                        list,
                        unsupported,
                        console,
                        title,
                        navigate,
                        navigate_body,
                        edited_forms,
                        scroll_to,
                    });
                }
                ToBrowser::LoadError {
                    doc: d,
                    epoch: e,
                    message,
                } if d == doc && e == epoch => return Err(HostError::Load(message)),
                m => {
                    self.kill();
                    return Err(HostError::Protocol(IpcError::Invalid(format!(
                        "unexpected message {m:?}"
                    ))));
                }
            }
        }
    }

    pub fn probe(&mut self) -> Result<bool, HostError> {
        self.send(&ToRenderer::Probe)?;
        match self.recv()? {
            ToBrowser::ProbeResult { file_read_allowed } => Ok(file_read_allowed),
            m => Err(HostError::Protocol(IpcError::Invalid(format!(
                "unexpected {m:?}"
            )))),
        }
    }

    pub fn crash_for_testing(&mut self) -> Result<(), HostError> {
        self.send(&ToRenderer::CrashForTesting)
    }
}

impl Drop for RendererHost {
    fn drop(&mut self) {
        if !self.dead {
            let _ = write_frame(&mut &self.chan, &ToRenderer::Shutdown.encode());
            std::thread::sleep(Duration::from_millis(5));
            self.kill();
        }
    }
}

/// Browser-side subresource fetcher over `aeris-net` (ADR 0010) for one document.
/// Rules: the network policy of `aeris-net` (loopback only while the online gate is closed);
/// no `http:` subresources in an `https:` document (mixed content); `file:` subresources
/// only for `file:` documents, below the policy's file root.
pub struct NetFetcher {
    pub policy: aeris_net::Policy,
    pub document: aeris_net::Url,
    /// localStorage of the document's origin (None: unavailable).
    pub storage: Option<OriginStorage>,
    /// Cookie jar shared by the browser (None: cookies disabled).
    pub cookies: Option<Rc<RefCell<aeris_net::CookieJar>>>,
}

impl NetFetcher {
    fn ctx(&self, credentials: bool) -> aeris_net::RequestContext<'_> {
        aeris_net::RequestContext {
            jar: self.cookies.as_deref(),
            initiator: Some(&self.document),
            navigation: false,
            credentials,
            ..Default::default()
        }
    }
}

/// Fetch 2.2.2/2.2.3: CORS-safelisted method (GET, HEAD, POST) and Content-Type (essence
/// application/x-www-form-urlencoded, multipart/form-data or text/plain).
fn cors_safelisted(method: &str, body: Option<(&str, &[u8])>) -> bool {
    let ct_ok = body.is_none_or(|(ct, _)| {
        ct.is_empty()
            || matches!(
                aeris_net::parse_mime(ct).0.as_str(),
                "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
            )
    });
    matches!(method, "GET" | "HEAD" | "POST") && ct_ok
}

/// CORS-safelisted response header names (Fetch Standard).
const SAFELISTED: &[&str] = &[
    "cache-control",
    "content-language",
    "content-length",
    "content-type",
    "expires",
    "last-modified",
    "pragma",
];

impl ResourceFetcher for NetFetcher {
    fn cookie_get(&self) -> String {
        match (&self.cookies, self.document.scheme()) {
            (Some(j), "http" | "https") => {
                j.borrow_mut()
                    .get(&self.document, aeris_net::cookies::Context::SameSite, true)
            }
            _ => String::new(),
        }
    }
    fn cookie_set(&self, value: &str) {
        if let (Some(j), "http" | "https") = (&self.cookies, self.document.scheme()) {
            j.borrow_mut().set(&self.document, value, true);
        }
    }
    fn storage_load(&self) -> Option<Vec<(String, String)>> {
        let s = self.storage.as_ref()?;
        s.profile.load(&s.origin).ok().map(|area| area.items)
    }
    fn storage_set(&self, key: &str, value: Option<&str>) -> bool {
        let Some(s) = self.storage.as_ref() else {
            return false;
        };
        s.profile.set(&s.origin, key, value).is_ok()
    }
    fn storage_clear(&self) -> bool {
        let Some(s) = self.storage.as_ref() else {
            return false;
        };
        s.profile.clear(&s.origin).is_ok()
    }
    fn fetch_api(
        &self,
        url: &str,
        method: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<aeris_ipc::FetchResponse, String> {
        let u = aeris_net::parse_url(url, None).map_err(|e| e.to_string())?;
        if !matches!(u.scheme(), "http" | "https" | "data") {
            return Err(format!("fetch() of {} URLs is not allowed", u.scheme()));
        }
        if self.document.scheme() == "https" && u.scheme() == "http" {
            return Err("blocked: mixed content".into());
        }
        // credentials "same-origin": cookies only for same-origin requests.
        let same_origin = u.origin() == self.document.origin();
        // Fetch 4.1 step 12: a cross-origin request that is not CORS-safelisted needs a
        // preflight, which is not implemented: refuse before sending anything.
        if !same_origin && u.scheme() != "data" && !cors_safelisted(method, body) {
            return Err("cross-origin request needs a CORS preflight (not supported)".into());
        }
        let mut ctx = self.ctx(same_origin);
        ctx.method = method;
        ctx.body = body;
        let r = aeris_net::fetch_with(&u, &self.policy, &ctx).map_err(|e| e.to_string())?;
        let doc_origin = self.document.origin();
        let same = r.url.scheme() == "data" || r.url.origin() == doc_origin;
        let mut headers: Vec<(String, String)> = r
            .headers
            .iter()
            .filter(|(k, _)| k != "set-cookie" && k != "set-cookie2")
            .cloned()
            .collect();
        if !same {
            // CORS check (no credentials mode: `*` or an exact origin match).
            let allow = r.header("access-control-allow-origin").map(str::trim);
            let origin = doc_origin.ascii_serialization();
            if !(allow == Some("*") || allow == Some(origin.as_str())) {
                return Err(
                    "blocked by CORS policy (no matching Access-Control-Allow-Origin)".into(),
                );
            }
            let exposed: Vec<String> = r
                .header("access-control-expose-headers")
                .unwrap_or("")
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty() && s != "*")
                .collect();
            headers.retain(|(k, _)| SAFELISTED.contains(&k.as_str()) || exposed.contains(k));
        }
        let body = if method == "HEAD" { vec![] } else { r.body };
        Ok(aeris_ipc::FetchResponse {
            url: r.url.to_string(),
            status: r.status,
            status_text: String::new(),
            headers,
            body,
            redirected: r.redirected,
        })
    }

    fn fetch(
        &self,
        _kind: aeris_ipc::ResourceKind,
        url: &str,
    ) -> Result<(String, String, Vec<u8>), String> {
        let u = aeris_net::parse_url(url, None).map_err(|e| e.to_string())?;
        if self.document.scheme() == "https" && u.scheme() == "http" {
            return Err("blocked: mixed content (http subresource in https document)".into());
        }
        if u.scheme() == "file" && self.document.scheme() != "file" {
            return Err("blocked: file: subresource in a non-file document".into());
        }
        // Subresources (no-cors, credentials "include"): SameSite rules apply.
        let r =
            aeris_net::fetch_with(&u, &self.policy, &self.ctx(true)).map_err(|e| e.to_string())?;
        if !r.ok() {
            return Err(format!("HTTP status {}", r.status));
        }
        let mime = r.mime().0;
        Ok((r.url.to_string(), mime, r.body))
    }
}
