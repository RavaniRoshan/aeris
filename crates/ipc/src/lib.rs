//! Typed, bounded browser <-> renderer protocol (ADR 0006).
//!
//! Framing: little-endian u32 length + payload, payload <= MAX_MESSAGE. Decoding never trusts a
//! length beyond the remaining bytes, rejects unknown tags and invalid UTF-8, and is total (no
//! panics). The browser additionally validates display lists semantically (`validate_frame`).
#![forbid(unsafe_code)]

use aeris_layout::{DisplayList, Glyph, Item, Rgba};
use aeris_text::{FaceInfo, FontCatalog};
use std::io::{Read, Write};

pub const PROTOCOL_VERSION: u32 = 13;
pub const MAX_MESSAGE: usize = 64 << 20;
pub const MAX_ITEMS: usize = 2_000_000;
pub const MAX_GLYPHS: usize = 8_000_000;
pub const MAX_COORD: f32 = 1.0e7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcError {
    Io(std::io::ErrorKind),
    Closed,
    TooLarge(usize),
    Malformed(&'static str),
    Invalid(String),
}

impl From<std::io::Error> for IpcError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            IpcError::Closed
        } else {
            IpcError::Io(e.kind())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocId(pub u64);

#[derive(Debug, Clone, PartialEq)]
pub enum ToRenderer {
    Init {
        version: u32,
        catalog: FontCatalog,
    },
    Load {
        doc: DocId,
        epoch: u32,
        width: u32,
        height: u32,
        /// Document URL (base for subresources); `about:blank` for none.
        url: String,
        html: String,
    },
    /// Reply to `CookieGet`/`CookieSet`: the document's `document.cookie` string.
    CookieValue {
        req: u32,
        value: String,
    },
    /// Reply to `StorageLoad`: the document origin's localStorage, or None (unavailable).
    StorageItems {
        req: u32,
        items: Option<Vec<(String, String)>>,
    },
    /// Reply to `StorageSet`/`StorageClear`: false if refused (quota, unavailable).
    StorageAck {
        req: u32,
        ok: bool,
    },
    /// Reply to `Fetch`.
    FetchResult {
        req: u32,
        result: Result<FetchResponse, String>,
    },
    /// Reply to `NeedResource`: Ok((final URL, MIME essence, bytes)) or an error message.
    Resource {
        req: u32,
        result: Result<(String, String, Vec<u8>), String>,
    },
    FontData {
        face: u32,
        file_index: u32,
        data: Vec<u8>,
    },
    FontMissing {
        face: u32,
    },
    FallbackReply {
        ch: u32,
        face: Option<u32>,
    },
    /// A user input event for a loaded document (coordinates in CSS px, document space).
    /// The renderer replies with a Frame (or LoadError if the document is unknown).
    Input {
        doc: DocId,
        epoch: u32,
        event: InputEvent,
    },
    /// Test hook: renderer attempts to read /etc/passwd and reports the result.
    Probe,
    /// Test hook: renderer panics (crash isolation tests).
    CrashForTesting,
    Shutdown,
}

/// Trusted user input forwarded by the browser process.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// `button`: 0 primary, 1 auxiliary, 2 secondary (UI Events `MouseEvent.button`).
    MouseDown {
        x: f32,
        y: f32,
        button: u8,
    },
    MouseUp {
        x: f32,
        y: f32,
        button: u8,
    },
    /// Pointer moved to (x, y) in document coordinates (drives `:hover` and mouse
    /// over/out/enter/leave/move events).
    MouseMove {
        x: f32,
        y: f32,
    },
    /// The user scrolled the viewport to (x, y) CSS px (fires `scroll` in the page).
    Scroll {
        x: f32,
        y: f32,
    },
    /// `key`/`code`: UI Events KeyboardEvent key and code values (at most 64 bytes each).
    Key {
        down: bool,
        key: String,
        code: String,
    },
}

pub const MAX_KEY_LEN: usize = 64;
/// Request bodies (fetch() and form POST) crossing the channel.
pub const MAX_REQUEST_BODY: usize = 4 << 20;
pub const MAX_URL_LEN: usize = 8192;
pub const MAX_TITLE_LEN: usize = 1024;

/// A filtered `fetch()` response (headers already restricted for cross-origin responses).
#[derive(Debug, Clone, PartialEq)]
pub struct FetchResponse {
    pub url: String,
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub redirected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Stylesheet,
    Image,
    Script,
}

impl InputEvent {
    /// From an X11-style button number (1 primary, 2 middle, 3 secondary) to a DOM button.
    pub fn from_button(down: bool, x11_button: u8, x: f32, y: f32) -> InputEvent {
        let button = match x11_button {
            2 => 1,
            3 => 2,
            _ => 0,
        };
        if down {
            InputEvent::MouseDown { x, y, button }
        } else {
            InputEvent::MouseUp { x, y, button }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToBrowser {
    Ready {
        version: u32,
        pid: u32,
        seccomp: bool,
        namespaces: bool,
    },
    NeedFont {
        face: u32,
    },
    NeedFallback {
        ch: u32,
    },
    /// `document.cookie` getter for the current document (the browser decides the URL).
    CookieGet {
        req: u32,
    },
    /// `document.cookie = value` for the current document.
    CookieSet {
        req: u32,
        value: String,
    },
    /// localStorage of the current document's origin (the browser decides the origin).
    StorageLoad {
        req: u32,
    },
    /// setItem (value Some) / removeItem (value None) for the current document's origin.
    StorageSet {
        req: u32,
        key: String,
        value: Option<String>,
    },
    StorageClear {
        req: u32,
    },
    /// `fetch()` from page script (absolute URL; a token method, optional body with its
    /// Content-Type). The browser applies its network policy, method validation,
    /// same-origin/CORS checks and response header filtering.
    Fetch {
        req: u32,
        url: String,
        method: String,
        body: Option<(String, Vec<u8>)>,
    },
    /// Subresource request from the renderer (absolute URL; the browser applies its network
    /// policy). `kind`: see [`ResourceKind`].
    NeedResource {
        req: u32,
        kind: ResourceKind,
        url: String,
    },
    /// `console`: page console output and uncaught errors (page content; the browser must not log it
    /// unless the user enabled developer output).
    Frame {
        doc: DocId,
        epoch: u32,
        list: DisplayList,
        unsupported: Vec<String>,
        console: Vec<String>,
        /// Document title (untrusted page content; at most MAX_TITLE_LEN bytes).
        title: String,
        /// Navigation requested by the page (link activation, `location` assignment): an
        /// absolute URL the browser must validate against its policy before following.
        navigate: Option<String>,
        /// For a form POST navigation: Content-Type and body (at most MAX_REQUEST_BODY).
        navigate_body: Option<(String, Vec<u8>)>,
        /// The user has edited form controls (unsaved state: protects the tab from
        /// hibernation).
        edited_forms: bool,
        /// Viewport scroll position requested by script (`scrollTo`, `scrollIntoView`, ...),
        /// clamped by the renderer; finite, non-negative CSS px.
        scroll_to: Option<(f32, f32)>,
    },
    LoadError {
        doc: DocId,
        epoch: u32,
        message: String,
    },
    ProbeResult {
        file_read_allowed: bool,
    },
}

// ---------- codec ----------

#[derive(Default)]
pub struct Enc(pub Vec<u8>);
impl Enc {
    fn u8(&mut self, v: u8) {
        self.0.push(v)
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits())
    }
    fn bool(&mut self, v: bool) {
        self.u8(v as u8)
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes())
    }
    fn rgba(&mut self, c: Rgba) {
        self.0.extend_from_slice(&[c.0, c.1, c.2, c.3]);
    }
}

pub struct Dec<'a> {
    b: &'a [u8],
    i: usize,
}
type D<T> = Result<T, IpcError>;
impl<'a> Dec<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Dec { b, i: 0 }
    }
    fn take(&mut self, n: usize) -> D<&'a [u8]> {
        if self.b.len() - self.i < n {
            return Err(IpcError::Malformed("truncated"));
        }
        let s = &self.b[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }
    fn u8(&mut self) -> D<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> D<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> D<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> D<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> D<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn bool(&mut self) -> D<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(IpcError::Malformed("bool")),
        }
    }
    fn bytes(&mut self) -> D<Vec<u8>> {
        let n = self.u32()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    fn str(&mut self) -> D<String> {
        String::from_utf8(self.bytes()?).map_err(|_| IpcError::Malformed("utf-8"))
    }
    fn rgba(&mut self) -> D<Rgba> {
        let b = self.take(4)?;
        Ok(Rgba(b[0], b[1], b[2], b[3]))
    }
    /// Element count, bounded by the bytes that remain (each element needs >= `min_size` bytes).
    fn count(&mut self, min_size: usize, max: usize) -> D<usize> {
        let n = self.u32()? as usize;
        if n > max || n.saturating_mul(min_size) > self.b.len() - self.i {
            return Err(IpcError::Malformed("count"));
        }
        Ok(n)
    }
    fn end(&self) -> D<()> {
        if self.i != self.b.len() {
            return Err(IpcError::Malformed("trailing bytes"));
        }
        Ok(())
    }
}

fn enc_catalog(e: &mut Enc, c: &FontCatalog) {
    e.str(&c.serif);
    e.str(&c.sans_serif);
    e.str(&c.monospace);
    e.u32(c.faces.len() as u32);
    for f in &c.faces {
        e.u32(f.families.len() as u32);
        for n in &f.families {
            e.str(n);
        }
        e.u16(f.weight);
        e.bool(f.italic);
        e.u16(f.stretch);
    }
}

fn dec_catalog(d: &mut Dec) -> D<FontCatalog> {
    let (serif, sans_serif, monospace) = (d.str()?, d.str()?, d.str()?);
    let n = d.count(9, 100_000)?;
    let mut faces = Vec::with_capacity(n);
    for _ in 0..n {
        let k = d.count(4, 64)?;
        let mut families = Vec::with_capacity(k);
        for _ in 0..k {
            families.push(d.str()?);
        }
        faces.push(FaceInfo {
            families,
            weight: d.u16()?,
            italic: d.bool()?,
            stretch: match d.u16()? {
                s @ 1..=9 => s,
                _ => return Err(IpcError::Malformed("font stretch")),
            },
        });
    }
    Ok(FontCatalog {
        faces,
        serif,
        sans_serif,
        monospace,
    })
}

fn enc_list(e: &mut Enc, l: &DisplayList) {
    e.f32(l.width);
    e.f32(l.height);
    e.rgba(l.background);
    e.u32(l.items.len() as u32);
    for it in &l.items {
        match it {
            Item::Rect { x, y, w, h, color } => {
                e.u8(0);
                for v in [x, y, w, h] {
                    e.f32(*v);
                }
                e.rgba(*color);
            }
            Item::Glyphs {
                x,
                y,
                size,
                color,
                glyphs,
            } => {
                e.u8(1);
                e.f32(*x);
                e.f32(*y);
                e.f32(*size);
                e.rgba(*color);
                e.u32(glyphs.len() as u32);
                for g in glyphs {
                    e.u32(g.font);
                    e.u16(g.id);
                    e.f32(g.x);
                    e.f32(g.y);
                }
            }
            Item::Poly { points, color } => {
                e.u8(2);
                e.u32(points.len() as u32);
                for (x, y) in points {
                    e.f32(*x);
                    e.f32(*y);
                }
                e.rgba(*color);
            }
            Item::PushClip { x, y, w, h } => {
                e.u8(3);
                for v in [x, y, w, h] {
                    e.f32(*v);
                }
            }
            Item::PopClip => e.u8(4),
            Item::Image {
                x,
                y,
                w,
                h,
                ox,
                oy,
                tw,
                th,
                image,
            } => {
                e.u8(5);
                for v in [x, y, w, h, ox, oy, tw, th] {
                    e.f32(*v);
                }
                e.u32(*image);
            }
        }
    }
    e.u32(l.images.len() as u32);
    for im in &l.images {
        e.u32(im.width);
        e.u32(im.height);
        e.bytes(&im.rgba);
    }
}

fn dec_list(d: &mut Dec) -> D<DisplayList> {
    let (width, height, background) = (d.f32()?, d.f32()?, d.rgba()?);
    let n = d.count(21, MAX_ITEMS)?;
    let mut items = Vec::with_capacity(n);
    let mut total = 0usize;
    for _ in 0..n {
        items.push(match d.u8()? {
            0 => Item::Rect {
                x: d.f32()?,
                y: d.f32()?,
                w: d.f32()?,
                h: d.f32()?,
                color: d.rgba()?,
            },
            1 => {
                let (x, y, size, color) = (d.f32()?, d.f32()?, d.f32()?, d.rgba()?);
                let k = d.count(14, MAX_GLYPHS)?;
                total += k;
                if total > MAX_GLYPHS {
                    return Err(IpcError::Malformed("too many glyphs"));
                }
                let mut glyphs = Vec::with_capacity(k);
                for _ in 0..k {
                    glyphs.push(Glyph {
                        font: d.u32()?,
                        id: d.u16()?,
                        x: d.f32()?,
                        y: d.f32()?,
                    });
                }
                Item::Glyphs {
                    x,
                    y,
                    size,
                    color,
                    glyphs,
                }
            }
            2 => {
                let k = d.count(8, 64)?;
                let mut points = Vec::with_capacity(k);
                for _ in 0..k {
                    points.push((d.f32()?, d.f32()?));
                }
                Item::Poly {
                    points,
                    color: d.rgba()?,
                }
            }
            3 => Item::PushClip {
                x: d.f32()?,
                y: d.f32()?,
                w: d.f32()?,
                h: d.f32()?,
            },
            4 => Item::PopClip,
            5 => {
                let mut v = [0f32; 8];
                for x in &mut v {
                    *x = d.f32()?;
                }
                Item::Image {
                    x: v[0],
                    y: v[1],
                    w: v[2],
                    h: v[3],
                    ox: v[4],
                    oy: v[5],
                    tw: v[6],
                    th: v[7],
                    image: d.u32()?,
                }
            }
            _ => return Err(IpcError::Malformed("item tag")),
        });
    }
    let k = d.count(12, 4096)?;
    let mut images = Vec::with_capacity(k);
    for _ in 0..k {
        let (w, h) = (d.u32()?, d.u32()?);
        let rgba = d.bytes()?;
        if w == 0
            || h == 0
            || w > 16384
            || h > 16384
            || rgba.len() as u64 != w as u64 * h as u64 * 4
        {
            return Err(IpcError::Malformed("image size"));
        }
        images.push(aeris_layout::DecodedImage {
            width: w,
            height: h,
            rgba: std::rc::Rc::new(rgba),
        });
    }
    Ok(DisplayList {
        width,
        height,
        background,
        items,
        images,
    })
}

impl ToRenderer {
    pub fn encode(&self) -> Vec<u8> {
        let mut e = Enc::default();
        match self {
            ToRenderer::Init { version, catalog } => {
                e.u8(1);
                e.u32(*version);
                enc_catalog(&mut e, catalog);
            }
            ToRenderer::Load {
                doc,
                epoch,
                width,
                height,
                url,
                html,
            } => {
                e.u8(2);
                e.u64(doc.0);
                e.u32(*epoch);
                e.u32(*width);
                e.u32(*height);
                e.str(url);
                e.str(html);
            }
            ToRenderer::CookieValue { req, value } => {
                e.u8(14);
                e.u32(*req);
                e.str(value);
            }
            ToRenderer::StorageItems { req, items } => {
                e.u8(12);
                e.u32(*req);
                e.bool(items.is_some());
                let v = items.as_deref().unwrap_or(&[]);
                e.u32(v.len() as u32);
                for (k, x) in v {
                    e.str(k);
                    e.str(x);
                }
            }
            ToRenderer::StorageAck { req, ok } => {
                e.u8(13);
                e.u32(*req);
                e.bool(*ok);
            }
            ToRenderer::FetchResult { req, result } => {
                e.u8(11);
                e.u32(*req);
                match result {
                    Ok(r) => {
                        e.bool(true);
                        e.str(&r.url);
                        e.u16(r.status);
                        e.str(&r.status_text);
                        e.u32(r.headers.len() as u32);
                        for (k, v) in &r.headers {
                            e.str(k);
                            e.str(v);
                        }
                        e.bytes(&r.body);
                        e.bool(r.redirected);
                    }
                    Err(m) => {
                        e.bool(false);
                        e.str(m);
                    }
                }
            }
            ToRenderer::Resource { req, result } => {
                e.u8(10);
                e.u32(*req);
                match result {
                    Ok((u, m, data)) => {
                        e.bool(true);
                        e.str(u);
                        e.str(m);
                        e.bytes(data);
                    }
                    Err(msg) => {
                        e.bool(false);
                        e.str(msg);
                    }
                }
            }
            ToRenderer::FontData {
                face,
                file_index,
                data,
            } => {
                e.u8(3);
                e.u32(*face);
                e.u32(*file_index);
                e.bytes(data);
            }
            ToRenderer::FontMissing { face } => {
                e.u8(4);
                e.u32(*face);
            }
            ToRenderer::FallbackReply { ch, face } => {
                e.u8(5);
                e.u32(*ch);
                e.bool(face.is_some());
                e.u32(face.unwrap_or(0));
            }
            ToRenderer::Input { doc, epoch, event } => {
                e.u8(9);
                e.u64(doc.0);
                e.u32(*epoch);
                match event {
                    InputEvent::MouseDown { x, y, button }
                    | InputEvent::MouseUp { x, y, button } => {
                        e.u8(if matches!(event, InputEvent::MouseDown { .. }) {
                            0
                        } else {
                            1
                        });
                        e.f32(*x);
                        e.f32(*y);
                        e.u8(*button);
                    }
                    InputEvent::MouseMove { x, y } => {
                        e.u8(3);
                        e.f32(*x);
                        e.f32(*y);
                    }
                    InputEvent::Scroll { x, y } => {
                        e.u8(4);
                        e.f32(*x);
                        e.f32(*y);
                    }
                    InputEvent::Key { down, key, code } => {
                        e.u8(2);
                        e.bool(*down);
                        e.str(key);
                        e.str(code);
                    }
                }
            }
            ToRenderer::Probe => e.u8(6),
            ToRenderer::CrashForTesting => e.u8(7),
            ToRenderer::Shutdown => e.u8(8),
        }
        e.0
    }
    pub fn decode(b: &[u8]) -> D<Self> {
        let mut d = Dec::new(b);
        let m = match d.u8()? {
            1 => ToRenderer::Init {
                version: d.u32()?,
                catalog: dec_catalog(&mut d)?,
            },
            2 => ToRenderer::Load {
                doc: DocId(d.u64()?),
                epoch: d.u32()?,
                width: d.u32()?,
                height: d.u32()?,
                url: d.str()?,
                html: d.str()?,
            },
            14 => ToRenderer::CookieValue {
                req: d.u32()?,
                value: d.str()?,
            },
            12 => {
                let req = d.u32()?;
                let some = d.bool()?;
                let n = d.count(8, 1 << 20)?;
                let mut v = vec![];
                for _ in 0..n {
                    v.push((d.str()?, d.str()?));
                }
                ToRenderer::StorageItems {
                    req,
                    items: some.then_some(v),
                }
            }
            13 => ToRenderer::StorageAck {
                req: d.u32()?,
                ok: d.bool()?,
            },
            11 => {
                let req = d.u32()?;
                let result = if d.bool()? {
                    let url = d.str()?;
                    let status = d.u16()?;
                    let status_text = d.str()?;
                    let n = d.count(8, 1000)?;
                    let mut headers = vec![];
                    for _ in 0..n {
                        headers.push((d.str()?, d.str()?));
                    }
                    let body = d.bytes()?;
                    let redirected = d.bool()?;
                    Ok(FetchResponse {
                        url,
                        status,
                        status_text,
                        headers,
                        body,
                        redirected,
                    })
                } else {
                    Err(d.str()?)
                };
                ToRenderer::FetchResult { req, result }
            }
            10 => {
                let req = d.u32()?;
                let result = if d.bool()? {
                    Ok((d.str()?, d.str()?, d.bytes()?))
                } else {
                    Err(d.str()?)
                };
                ToRenderer::Resource { req, result }
            }
            3 => ToRenderer::FontData {
                face: d.u32()?,
                file_index: d.u32()?,
                data: d.bytes()?,
            },
            4 => ToRenderer::FontMissing { face: d.u32()? },
            5 => {
                let ch = d.u32()?;
                let some = d.bool()?;
                let f = d.u32()?;
                ToRenderer::FallbackReply {
                    ch,
                    face: some.then_some(f),
                }
            }
            9 => {
                let doc = DocId(d.u64()?);
                let epoch = d.u32()?;
                let event = match d.u8()? {
                    k @ (0 | 1) => {
                        let (x, y, button) = (d.f32()?, d.f32()?, d.u8()?);
                        if !x.is_finite() || !y.is_finite() || button > 4 {
                            return Err(IpcError::Malformed("input coordinates"));
                        }
                        if k == 0 {
                            InputEvent::MouseDown { x, y, button }
                        } else {
                            InputEvent::MouseUp { x, y, button }
                        }
                    }
                    2 => {
                        let down = d.bool()?;
                        let key = d.str()?;
                        let code = d.str()?;
                        if key.len() > MAX_KEY_LEN || code.len() > MAX_KEY_LEN {
                            return Err(IpcError::Malformed("key length"));
                        }
                        InputEvent::Key { down, key, code }
                    }
                    3 => {
                        let (x, y) = (d.f32()?, d.f32()?);
                        if !x.is_finite() || !y.is_finite() {
                            return Err(IpcError::Malformed("input coordinates"));
                        }
                        InputEvent::MouseMove { x, y }
                    }
                    4 => {
                        let (x, y) = (d.f32()?, d.f32()?);
                        if !(x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0) {
                            return Err(IpcError::Malformed("scroll position"));
                        }
                        InputEvent::Scroll { x, y }
                    }
                    _ => return Err(IpcError::Malformed("input event tag")),
                };
                ToRenderer::Input { doc, epoch, event }
            }
            6 => ToRenderer::Probe,
            7 => ToRenderer::CrashForTesting,
            8 => ToRenderer::Shutdown,
            _ => return Err(IpcError::Malformed("message tag")),
        };
        d.end()?;
        Ok(m)
    }
}

impl ToBrowser {
    pub fn encode(&self) -> Vec<u8> {
        let mut e = Enc::default();
        match self {
            ToBrowser::Ready {
                version,
                pid,
                seccomp,
                namespaces,
            } => {
                e.u8(1);
                e.u32(*version);
                e.u32(*pid);
                e.bool(*seccomp);
                e.bool(*namespaces);
            }
            ToBrowser::NeedFont { face } => {
                e.u8(2);
                e.u32(*face);
            }
            ToBrowser::NeedFallback { ch } => {
                e.u8(3);
                e.u32(*ch);
            }
            ToBrowser::Frame {
                doc,
                epoch,
                list,
                unsupported,
                console,
                title,
                navigate,
                navigate_body,
                edited_forms,
                scroll_to,
            } => {
                e.u8(4);
                e.u64(doc.0);
                e.u32(*epoch);
                enc_list(&mut e, list);
                for v in [unsupported, console] {
                    e.u32(v.len() as u32);
                    for u in v {
                        e.str(u);
                    }
                }
                e.str(title);
                e.bool(navigate.is_some());
                e.str(navigate.as_deref().unwrap_or(""));
                e.bool(navigate_body.is_some());
                if let Some((ct, b)) = navigate_body {
                    e.str(ct);
                    e.bytes(b);
                }
                e.bool(*edited_forms);
                e.bool(scroll_to.is_some());
                let (sx, sy) = scroll_to.unwrap_or((0.0, 0.0));
                e.f32(sx);
                e.f32(sy);
            }
            ToBrowser::LoadError {
                doc,
                epoch,
                message,
            } => {
                e.u8(5);
                e.u64(doc.0);
                e.u32(*epoch);
                e.str(message);
            }
            ToBrowser::ProbeResult { file_read_allowed } => {
                e.u8(6);
                e.bool(*file_read_allowed);
            }
            ToBrowser::CookieGet { req } => {
                e.u8(12);
                e.u32(*req);
            }
            ToBrowser::CookieSet { req, value } => {
                e.u8(13);
                e.u32(*req);
                e.str(value);
            }
            ToBrowser::StorageLoad { req } => {
                e.u8(9);
                e.u32(*req);
            }
            ToBrowser::StorageSet { req, key, value } => {
                e.u8(10);
                e.u32(*req);
                e.str(key);
                e.bool(value.is_some());
                e.str(value.as_deref().unwrap_or(""));
            }
            ToBrowser::StorageClear { req } => {
                e.u8(11);
                e.u32(*req);
            }
            ToBrowser::Fetch {
                req,
                url,
                method,
                body,
            } => {
                e.u8(8);
                e.u32(*req);
                e.str(url);
                e.str(method);
                e.bool(body.is_some());
                if let Some((ct, b)) = body {
                    e.str(ct);
                    e.bytes(b);
                }
            }
            ToBrowser::NeedResource { req, kind, url } => {
                e.u8(7);
                e.u32(*req);
                e.u8(*kind as u8);
                e.str(url);
            }
        }
        e.0
    }
    pub fn decode(b: &[u8]) -> D<Self> {
        let mut d = Dec::new(b);
        let m = match d.u8()? {
            1 => ToBrowser::Ready {
                version: d.u32()?,
                pid: d.u32()?,
                seccomp: d.bool()?,
                namespaces: d.bool()?,
            },
            2 => ToBrowser::NeedFont { face: d.u32()? },
            3 => ToBrowser::NeedFallback { ch: d.u32()? },
            4 => {
                let doc = DocId(d.u64()?);
                let epoch = d.u32()?;
                let list = dec_list(&mut d)?;
                let mut lists = [vec![], vec![]];
                for l in lists.iter_mut() {
                    let n = d.count(4, 10_000)?;
                    for _ in 0..n {
                        l.push(d.str()?);
                    }
                }
                let [unsupported, console] = lists;
                let title = d.str()?;
                if title.len() > MAX_TITLE_LEN {
                    return Err(IpcError::Malformed("title length"));
                }
                let has_nav = d.bool()?;
                let nav = d.str()?;
                if nav.len() > MAX_URL_LEN {
                    return Err(IpcError::Malformed("navigation URL length"));
                }
                let navigate = has_nav.then_some(nav);
                let navigate_body = if d.bool()? {
                    let (ct, b) = (d.str()?, d.bytes()?);
                    if navigate.is_none()
                        || ct.len() > 1024
                        || ct.contains(['\r', '\n'])
                        || b.len() > MAX_REQUEST_BODY
                    {
                        return Err(IpcError::Malformed("navigation body"));
                    }
                    Some((ct, b))
                } else {
                    None
                };
                let edited_forms = d.bool()?;
                let has_scroll = d.bool()?;
                let (sx, sy) = (d.f32()?, d.f32()?);
                if !(sx.is_finite() && sy.is_finite() && sx >= 0.0 && sy >= 0.0) {
                    return Err(IpcError::Malformed("scroll position"));
                }
                let scroll_to = has_scroll.then_some((sx, sy));
                ToBrowser::Frame {
                    doc,
                    epoch,
                    list,
                    unsupported,
                    console,
                    title,
                    navigate,
                    navigate_body,
                    edited_forms,
                    scroll_to,
                }
            }
            5 => ToBrowser::LoadError {
                doc: DocId(d.u64()?),
                epoch: d.u32()?,
                message: d.str()?,
            },
            6 => ToBrowser::ProbeResult {
                file_read_allowed: d.bool()?,
            },
            9 => ToBrowser::StorageLoad { req: d.u32()? },
            12 => ToBrowser::CookieGet { req: d.u32()? },
            13 => {
                let req = d.u32()?;
                let value = d.str()?;
                if value.len() > 8192 {
                    return Err(IpcError::Malformed("cookie length"));
                }
                ToBrowser::CookieSet { req, value }
            }
            10 => {
                let req = d.u32()?;
                let key = d.str()?;
                let some = d.bool()?;
                let v = d.str()?;
                ToBrowser::StorageSet {
                    req,
                    key,
                    value: some.then_some(v),
                }
            }
            11 => ToBrowser::StorageClear { req: d.u32()? },
            8 => {
                let req = d.u32()?;
                let url = d.str()?;
                let method = d.str()?;
                let body = if d.bool()? {
                    Some((d.str()?, d.bytes()?))
                } else {
                    None
                };
                let tchar = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
                if url.len() > MAX_URL_LEN
                    || method.is_empty()
                    || method.len() > 32
                    || !method.chars().all(tchar)
                    || body.as_ref().is_some_and(|(ct, b)| {
                        ct.len() > 1024 || ct.contains(['\r', '\n']) || b.len() > MAX_REQUEST_BODY
                    })
                {
                    return Err(IpcError::Malformed("fetch request"));
                }
                ToBrowser::Fetch {
                    req,
                    url,
                    method,
                    body,
                }
            }
            7 => {
                let req = d.u32()?;
                let kind = match d.u8()? {
                    0 => ResourceKind::Stylesheet,
                    1 => ResourceKind::Image,
                    2 => ResourceKind::Script,
                    _ => return Err(IpcError::Malformed("resource kind")),
                };
                let url = d.str()?;
                if url.len() > MAX_URL_LEN {
                    return Err(IpcError::Malformed("resource URL length"));
                }
                ToBrowser::NeedResource { req, kind, url }
            }
            _ => return Err(IpcError::Malformed("message tag")),
        };
        d.end()?;
        Ok(m)
    }
}

/// Semantic validation of a renderer-produced frame (the renderer is untrusted).
pub fn validate_frame(list: &DisplayList, n_faces: usize, max_w: f32) -> Result<(), IpcError> {
    let ok = |v: f32| v.is_finite() && v.abs() <= MAX_COORD;
    if !ok(list.width)
        || !ok(list.height)
        || list.width < 0.0
        || list.height < 0.0
        || list.width > max_w
    {
        return Err(IpcError::Invalid("frame size".into()));
    }
    let mut clip_depth = 0usize;
    for it in &list.items {
        match it {
            Item::Rect { x, y, w, h, .. } | Item::PushClip { x, y, w, h } => {
                if ![*x, *y, *w, *h].iter().all(|v| ok(*v)) || *w < 0.0 || *h < 0.0 {
                    return Err(IpcError::Invalid("rect".into()));
                }
                if matches!(it, Item::PushClip { .. }) {
                    clip_depth += 1;
                    if clip_depth > 256 {
                        return Err(IpcError::Invalid("clip nesting".into()));
                    }
                }
            }
            Item::PopClip => {
                if clip_depth == 0 {
                    return Err(IpcError::Invalid("unbalanced clip".into()));
                }
                clip_depth -= 1;
            }
            Item::Poly { points, .. } => {
                if points.len() < 3 || !points.iter().all(|(x, y)| ok(*x) && ok(*y)) {
                    return Err(IpcError::Invalid("polygon".into()));
                }
            }
            Item::Image {
                x,
                y,
                w,
                h,
                ox,
                oy,
                tw,
                th,
                image,
            } => {
                if ![*x, *y, *w, *h, *ox, *oy, *tw, *th].iter().all(|v| ok(*v))
                    || *w < 0.0
                    || *h < 0.0
                    || *tw <= 0.0
                    || *th <= 0.0
                    || *image as usize >= list.images.len()
                {
                    return Err(IpcError::Invalid("image item".into()));
                }
            }
            Item::Glyphs {
                x, y, size, glyphs, ..
            } => {
                if !ok(*x) || !ok(*y) || !size.is_finite() || *size < 0.0 || *size > 10_000.0 {
                    return Err(IpcError::Invalid("glyph run".into()));
                }
                for g in glyphs {
                    if g.font as usize >= n_faces || !ok(g.x) || !ok(g.y) {
                        return Err(IpcError::Invalid("glyph".into()));
                    }
                }
            }
        }
    }
    Ok(())
}

// ---------- framing ----------

pub fn write_frame(w: &mut impl Write, payload: &[u8]) -> Result<(), IpcError> {
    if payload.len() > MAX_MESSAGE {
        return Err(IpcError::TooLarge(payload.len()));
    }
    w.write_all(&(payload.len() as u32).to_le_bytes())?;
    w.write_all(payload)?;
    w.flush()?;
    Ok(())
}

pub fn read_frame(r: &mut impl Read) -> Result<Vec<u8>, IpcError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX_MESSAGE {
        return Err(IpcError::TooLarge(n));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_list() -> DisplayList {
        DisplayList {
            width: 800.0,
            height: 600.0,
            background: Rgba(1, 2, 3, 4),
            items: vec![
                Item::Rect {
                    x: 1.0,
                    y: 2.0,
                    w: 3.0,
                    h: 4.0,
                    color: Rgba(9, 9, 9, 255),
                },
                Item::Glyphs {
                    x: 5.0,
                    y: 6.0,
                    size: 16.0,
                    color: Rgba(0, 0, 0, 255),
                    glyphs: vec![Glyph {
                        font: 1,
                        id: 42,
                        x: 0.5,
                        y: 0.0,
                    }],
                },
            ],
            images: vec![],
        }
    }

    #[test]
    fn roundtrip_all_messages() {
        let cat = FontCatalog {
            faces: vec![FaceInfo {
                families: vec!["A".into()],
                weight: 400,
                italic: false,
                stretch: 5,
            }],
            serif: "A".into(),
            sans_serif: "A".into(),
            monospace: "A".into(),
        };
        let to_r = [
            ToRenderer::Init {
                version: 1,
                catalog: cat,
            },
            ToRenderer::Load {
                doc: DocId(7),
                epoch: 3,
                width: 800,
                height: 600,
                url: "http://localhost/x".into(),
                html: "<p>é</p>".into(),
            },
            ToRenderer::Resource {
                req: 4,
                result: Ok(("u".into(), "text/css".into(), vec![1, 2])),
            },
            ToRenderer::Resource {
                req: 5,
                result: Err("blocked".into()),
            },
            ToRenderer::FetchResult {
                req: 6,
                result: Ok(FetchResponse {
                    url: "http://127.0.0.1/a".into(),
                    status: 404,
                    status_text: "Not Found".into(),
                    headers: vec![("content-type".into(), "text/plain".into())],
                    body: b"x".to_vec(),
                    redirected: true,
                }),
            },
            ToRenderer::FetchResult {
                req: 7,
                result: Err("CORS".into()),
            },
            ToRenderer::StorageItems {
                req: 1,
                items: Some(vec![("k".into(), "v".into())]),
            },
            ToRenderer::StorageItems {
                req: 2,
                items: None,
            },
            ToRenderer::StorageAck { req: 3, ok: false },
            ToRenderer::CookieValue {
                req: 4,
                value: "a=1".into(),
            },
            ToRenderer::FontData {
                face: 2,
                file_index: 0,
                data: vec![1, 2, 3],
            },
            ToRenderer::FontMissing { face: 9 },
            ToRenderer::FallbackReply {
                ch: 0x4e2d,
                face: Some(4),
            },
            ToRenderer::FallbackReply { ch: 1, face: None },
            ToRenderer::Input {
                doc: DocId(7),
                epoch: 3,
                event: InputEvent::MouseDown {
                    x: 1.5,
                    y: 2.0,
                    button: 0,
                },
            },
            ToRenderer::Input {
                doc: DocId(7),
                epoch: 3,
                event: InputEvent::MouseUp {
                    x: 0.0,
                    y: 9.0,
                    button: 2,
                },
            },
            ToRenderer::Input {
                doc: DocId(7),
                epoch: 3,
                event: InputEvent::MouseMove { x: 4.25, y: -1.0 },
            },
            ToRenderer::Input {
                doc: DocId(7),
                epoch: 3,
                event: InputEvent::Scroll { x: 0.0, y: 300.0 },
            },
            ToRenderer::Input {
                doc: DocId(7),
                epoch: 3,
                event: InputEvent::Key {
                    down: true,
                    key: "Enter".into(),
                    code: "Enter".into(),
                },
            },
            ToRenderer::Probe,
            ToRenderer::CrashForTesting,
            ToRenderer::Shutdown,
        ];
        for m in to_r {
            assert_eq!(ToRenderer::decode(&m.encode()).unwrap(), m);
        }
        let to_b = [
            ToBrowser::Ready {
                version: 1,
                pid: 5,
                seccomp: true,
                namespaces: false,
            },
            ToBrowser::NeedFont { face: 3 },
            ToBrowser::NeedFallback { ch: 65 },
            ToBrowser::Frame {
                doc: DocId(1),
                epoch: 2,
                list: sample_list(),
                unsupported: vec!["x".into()],
                console: vec!["c".into()],
                title: "T".into(),
                navigate: Some("http://127.0.0.1/".into()),
                navigate_body: Some(("text/plain".into(), b"a=1\r\n".to_vec())),
                edited_forms: true,
                scroll_to: Some((0.0, 120.5)),
            },
            ToBrowser::LoadError {
                doc: DocId(1),
                epoch: 2,
                message: "m".into(),
            },
            ToBrowser::ProbeResult {
                file_read_allowed: false,
            },
            ToBrowser::NeedResource {
                req: 9,
                kind: ResourceKind::Image,
                url: "data:,x".into(),
            },
            ToBrowser::Fetch {
                req: 10,
                url: "http://127.0.0.1/api".into(),
                method: "GET".into(),
                body: None,
            },
            ToBrowser::Fetch {
                req: 11,
                url: "http://127.0.0.1/api".into(),
                method: "POST".into(),
                body: Some(("text/plain".into(), b"a=1".to_vec())),
            },
            ToBrowser::StorageLoad { req: 1 },
            ToBrowser::StorageSet {
                req: 2,
                key: "k".into(),
                value: Some("v".into()),
            },
            ToBrowser::StorageSet {
                req: 3,
                key: "k".into(),
                value: None,
            },
            ToBrowser::StorageClear { req: 4 },
            ToBrowser::CookieGet { req: 5 },
            ToBrowser::CookieSet {
                req: 6,
                value: "a=1; Path=/".into(),
            },
        ];
        for m in to_b {
            assert_eq!(ToBrowser::decode(&m.encode()).unwrap(), m);
        }
    }

    #[test]
    fn rejects_malformed_input() {
        assert_eq!(
            ToBrowser::decode(&[]),
            Err(IpcError::Malformed("truncated"))
        );
        assert_eq!(
            ToBrowser::decode(&[99]),
            Err(IpcError::Malformed("message tag"))
        );
        assert_eq!(
            ToBrowser::decode(&[2, 1, 0, 0, 0, 0]),
            Err(IpcError::Malformed("trailing bytes"))
        );
        assert_eq!(
            ToBrowser::decode(&[1, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0]),
            Err(IpcError::Malformed("bool"))
        );
        // A huge claimed item count must not allocate or read past the end.
        let mut b = vec![4u8];
        b.extend_from_slice(&1u64.to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&[0; 12]);
        b.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(ToBrowser::decode(&b), Err(IpcError::Malformed("count")));
        // Invalid UTF-8 string.
        let mut b = vec![5u8];
        b.extend_from_slice(&[0; 12]);
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&[0xff, 0xfe]);
        assert_eq!(ToBrowser::decode(&b), Err(IpcError::Malformed("utf-8")));
        // Every prefix of a valid message is rejected without panicking.
        let full = ToBrowser::Frame {
            doc: DocId(1),
            epoch: 2,
            list: sample_list(),
            unsupported: vec![],
            console: vec![],
            title: String::new(),
            navigate: None,
            navigate_body: None,
            edited_forms: false,
            scroll_to: None,
        }
        .encode();
        for n in 0..full.len() {
            assert!(ToBrowser::decode(&full[..n]).is_err());
        }
    }

    #[test]
    fn decoder_never_panics_on_random_bytes() {
        let mut x: u64 = 0x1234_5678;
        for _ in 0..20_000 {
            let len = (x % 64) as usize;
            let mut b = vec![];
            for _ in 0..len {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                b.push((x & 0xff) as u8);
            }
            let _ = ToBrowser::decode(&b);
            let _ = ToRenderer::decode(&b);
            x = x.wrapping_add(1);
        }
    }

    #[test]
    fn semantic_validation() {
        assert!(validate_frame(&sample_list(), 2, 16384.0).is_ok());
        assert!(validate_frame(&sample_list(), 1, 16384.0).is_err()); // font index out of range
        let mut l = sample_list();
        l.items.push(Item::Rect {
            x: f32::NAN,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            color: Rgba(0, 0, 0, 0),
        });
        assert!(validate_frame(&l, 2, 16384.0).is_err());
        let mut l = sample_list();
        l.width = 1e9;
        assert!(validate_frame(&l, 2, 16384.0).is_err());
    }

    #[test]
    fn framing_limits() {
        let mut buf = vec![];
        write_frame(&mut buf, b"abc").unwrap();
        assert_eq!(read_frame(&mut &buf[..]).unwrap(), b"abc");
        let mut big = (MAX_MESSAGE as u32 + 1).to_le_bytes().to_vec();
        big.extend_from_slice(b"x");
        assert_eq!(
            read_frame(&mut &big[..]),
            Err(IpcError::TooLarge(MAX_MESSAGE + 1))
        );
        assert_eq!(
            read_frame(&mut &b"\x05\x00\x00\x00ab"[..]),
            Err(IpcError::Closed)
        );
    }
}
