//! Embedding API for the Aeris engine.
//!
//! The engine always runs page content in a sandboxed renderer process. Embedders reuse their
//! own executable as that renderer, as Chromium-based embedding does: call
//! [`run_renderer_if_requested`] first thing in `main`.
//!
//! ```no_run
//! fn main() {
//!     aeris_embed::run_renderer_if_requested();
//!     let engine = aeris_embed::Engine::new().unwrap();
//!     let mut view = engine.view(800, 600).unwrap();
//!     view.load_html("<h1>Hello</h1>", "about:blank").unwrap();
//!     let image = view.render().unwrap();
//!     assert_eq!((image.width, image.height), (800, 600));
//! }
//! ```
//!
//! Network access follows the same policy as the browser (`aeris-net`: loopback only while
//! the online gate is closed). The API is pre-1.0 and may change.
#![forbid(unsafe_code)]
// The doc example shows `main` on purpose: the renderer hook must run first in main.
#![allow(clippy::needless_doctest_main)]

use aeris_content::{Frame, HostError, NetFetcher, RendererHost};
use aeris_ipc::{DocId, InputEvent};
use std::path::PathBuf;

/// If this process was started as an Aeris renderer (`--type=renderer`), run the renderer and
/// never return. Call before anything else in `main`.
pub fn run_renderer_if_requested() {
    if std::env::args().nth(1).as_deref() == Some("--type=renderer") {
        aeris_content::renderer_main();
    }
}

#[derive(Debug)]
pub enum EmbedError {
    Fonts(String),
    /// The renderer could not start (including: no sandbox available; the engine never runs
    /// content unsandboxed).
    Renderer(String),
    Load(String),
    Network(String),
    Raster(String),
}

impl std::fmt::Display for EmbedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl From<HostError> for EmbedError {
    fn from(e: HostError) -> Self {
        match e {
            HostError::Load(m) => EmbedError::Load(m),
            other => EmbedError::Renderer(format!("{other:?}")),
        }
    }
}

/// Process-wide engine state: system fonts and the renderer executable.
pub struct Engine {
    fonts: aeris_text::SystemFonts,
    renderer: PathBuf,
}

/// RGBA8 image (non-premultiplied, opaque).
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Engine {
    /// Use the current executable as the renderer (see [`run_renderer_if_requested`]).
    pub fn new() -> Result<Engine, EmbedError> {
        let exe = std::env::current_exe().map_err(|e| EmbedError::Renderer(e.to_string()))?;
        Engine::with_renderer(exe)
    }

    /// Use a separate renderer executable that calls [`run_renderer_if_requested`].
    pub fn with_renderer(renderer: PathBuf) -> Result<Engine, EmbedError> {
        let fonts =
            aeris_text::SystemFonts::load().map_err(|e| EmbedError::Fonts(format!("{e:?}")))?;
        Ok(Engine { fonts, renderer })
    }

    /// A view (one document at a time) with its own sandboxed renderer process.
    pub fn view(&self, width: u32, height: u32) -> Result<View<'_>, EmbedError> {
        let host = RendererHost::spawn(
            &self.renderer,
            &["--type=renderer"],
            aeris_text::FontSource::catalog(&self.fonts.source),
        )?;
        Ok(View {
            engine: self,
            host,
            epoch: 0,
            width,
            height,
            url: aeris_net::parse_url("about:blank", None)
                .map_err(|e| EmbedError::Load(e.to_string()))?,
            frame: None,
        })
    }
}

pub struct View<'e> {
    engine: &'e Engine,
    host: RendererHost,
    epoch: u32,
    width: u32,
    height: u32,
    url: aeris_net::Url,
    frame: Option<Frame>,
}

impl View<'_> {
    fn fetcher(&self) -> NetFetcher {
        let mut policy = aeris_net::Policy::default();
        if self.url.scheme() == "file" {
            policy.file_root = self
                .url
                .to_file_path()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        }
        NetFetcher {
            policy,
            document: self.url.clone(),
            storage: None,
            cookies: None,
        }
    }

    /// Load HTML text with `base_url` as the document URL (subresources resolve against it).
    pub fn load_html(&mut self, html: &str, base_url: &str) -> Result<&Frame, EmbedError> {
        self.url =
            aeris_net::parse_url(base_url, None).map_err(|e| EmbedError::Load(e.to_string()))?;
        self.epoch += 1;
        let f = self.fetcher();
        let fr = self.host.load_with(
            &self.engine.fonts.source,
            &f,
            DocId(1),
            self.epoch,
            self.url.as_str(),
            html,
            self.width,
            self.height,
        )?;
        self.frame = Some(fr);
        Ok(self.frame.as_ref().unwrap())
    }

    /// Fetch a URL with the engine's network policy and load it.
    pub fn navigate(&mut self, url: &str) -> Result<&Frame, EmbedError> {
        let u = aeris_net::parse_url(url, None).map_err(|e| EmbedError::Network(e.to_string()))?;
        let mut policy = aeris_net::Policy::default();
        if u.scheme() == "file" {
            policy.file_root = u
                .to_file_path()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        }
        let r = aeris_net::fetch(&u, &policy).map_err(|e| EmbedError::Network(e.to_string()))?;
        let enc =
            aeris_encoding::sniff_html(&r.body, r.mime().1.as_deref()).map_err(EmbedError::Load)?;
        let html = aeris_encoding::decode(&r.body, enc);
        let final_url = r.url.to_string();
        self.load_html(&html, &final_url)
    }

    fn input(&mut self, ev: InputEvent) -> Result<&Frame, EmbedError> {
        let f = self.fetcher();
        let fr = self.host.input_with(
            &self.engine.fonts.source,
            &f,
            DocId(1),
            self.epoch,
            self.width,
            ev,
        )?;
        self.frame = Some(fr);
        Ok(self.frame.as_ref().unwrap())
    }

    /// Primary-button click at document coordinates (mousedown + mouseup).
    pub fn click(&mut self, x: f32, y: f32) -> Result<&Frame, EmbedError> {
        self.input(InputEvent::MouseDown { x, y, button: 0 })?;
        self.input(InputEvent::MouseUp { x, y, button: 0 })
    }

    /// Key press and release with UI Events `key`/`code` values.
    pub fn key(&mut self, key: &str, code: &str) -> Result<&Frame, EmbedError> {
        self.input(InputEvent::Key {
            down: true,
            key: key.into(),
            code: code.into(),
        })?;
        self.input(InputEvent::Key {
            down: false,
            key: key.into(),
            code: code.into(),
        })
    }

    /// The current frame (display list, console output, title, navigation request).
    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// Rasterize the current frame to `width` x `height` RGBA (top of the document).
    pub fn render(&self) -> Result<Image, EmbedError> {
        let f = self
            .frame
            .as_ref()
            .ok_or_else(|| EmbedError::Raster("nothing loaded".into()))?;
        let r = aeris_raster::rasterize(&f.list, &self.engine.fonts, Some(self.height))
            .map_err(|e| EmbedError::Raster(format!("{e:?}")))?;
        let (pw, ph) = (r.pixmap.width(), r.pixmap.height());
        let mut rgba = vec![255u8; (self.width * self.height * 4) as usize];
        for y in 0..self.height.min(ph) {
            for x in 0..self.width.min(pw) {
                let c = r.pixmap.pixels()[(y * pw + x) as usize].demultiply();
                let i = ((y * self.width + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[c.red(), c.green(), c.blue(), 255]);
            }
        }
        Ok(Image {
            width: self.width,
            height: self.height,
            rgba,
        })
    }
}
