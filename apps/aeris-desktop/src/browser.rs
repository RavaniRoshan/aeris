//! Tabs, navigation, history and frame composition (browser process).
use crate::ui::{self, ChromeView, TabView, CHROME_H};
use aeris_content::{HostError, RendererHost};
use aeris_ipc::DocId;
use std::rc::Rc;

/// A rasterized surface (RGBA8, opaque).
#[derive(Default, Clone)]
pub struct Surface {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

pub fn raster(
    list: &aeris_layout::DisplayList,
    fonts: &aeris_text::SystemFonts,
    max_h: Option<u32>,
) -> Result<Surface, String> {
    let r = aeris_raster::rasterize(list, fonts, max_h).map_err(|e| format!("{e:?}"))?;
    if r.clipped {
        eprintln!("warning: page clipped to {} px", r.pixmap.height());
    }
    Ok(Surface {
        w: r.pixmap.width(),
        h: r.pixmap.height(),
        rgba: r
            .pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), 255]
            })
            .collect(),
    })
}

/// Lay out trusted internal markup in this process (never page content).
pub fn internal_layout(
    html: &str,
    fonts: &aeris_text::SystemFonts,
    w: u32,
    h: u32,
) -> Result<(aeris_dom::Document, aeris_layout::Layout), String> {
    let doc =
        aeris_dom::parse(html, aeris_html::Limits::default()).map_err(|e| format!("{e:?}"))?;
    let ctx = aeris_style::Context {
        viewport_w: w as f32,
        viewport_h: h as f32,
        scripting: false,
    };
    let styles = aeris_style::compute(&doc, ctx);
    let lay = aeris_layout::layout(&doc, &styles, fonts, ctx);
    Ok((doc, lay))
}

pub struct Tab {
    /// Stable id (governor target).
    pub id: u64,
    pub lifecycle: aeris_governor::Lifecycle,
    /// Monotonic ms of the last user interaction or activation.
    pub last_interaction: u64,
    /// The user edited form controls (protects against hibernation).
    pub edited: bool,
    /// Last display list (re-raster after a cache trim).
    list: Option<aeris_layout::DisplayList>,
    /// History entries and the current position.
    pub history: Vec<aeris_net::Url>,
    pub pos: usize,
    /// Final URL of the shown document (after redirects); None for internal pages.
    pub doc_url: Option<aeris_net::Url>,
    pub title: String,
    pub surface: Surface,
    pub scroll: u32,
    /// The scroll position the renderer knows (it scrolls only through `sync_scroll`).
    page_scroll: u32,
    /// The frame comes from the renderer (input can be forwarded).
    pub live: bool,
    pub error: bool,
    host: Option<RendererHost>,
    epoch: u32,
    width: u32,
    policy: aeris_net::Policy,
    pub status: String,
    /// Page zoom factor (1.0 = 100%). Applied by scaling the layout viewport:
    /// layout/raster run at `w / zoom`, and the surface is sampled back.
    pub zoom: f32,
    /// Navigation requested by the page in the last frame (untrusted, not yet validated).
    pending: Option<String>,
    pending_body: Option<(String, Vec<u8>)>,
    /// The document that initiated the next navigation (SameSite context), and the POST
    /// body of the next load (form submission; used once, not kept in history).
    initiator: Option<aeris_net::Url>,
    post_body: Option<(String, Vec<u8>)>,
}

/// Profile-backed state shared by all tabs: localStorage and the cookie jar.
#[derive(Clone)]
pub struct Net {
    pub profile: Option<Rc<aeris_storage::Profile>>,
    pub cookies: Rc<std::cell::RefCell<aeris_net::CookieJar>>,
}

impl Net {
    pub fn open() -> Net {
        let profile = aeris_storage::Profile::default_dir().and_then(|d| match aeris_storage::Profile::open(&d) {
            Ok(p) => Some(Rc::new(p)),
            Err(e) => {
                eprintln!("warning: profile unavailable ({e:?}); storage and persistent cookies disabled");
                None
            }
        });
        let jar = profile
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p.dir().join("cookies")).ok())
            .map(|s| aeris_net::CookieJar::deserialize(&s))
            .unwrap_or_default();
        Net {
            profile,
            cookies: Rc::new(std::cell::RefCell::new(jar)),
        }
    }
    /// Persist non-session cookies (atomic replace).
    pub fn save_cookies(&self) {
        if let Some(p) = &self.profile {
            let data = self.cookies.borrow_mut().serialize();
            let path = p.dir().join("cookies");
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, data).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
    fn fetcher(
        &self,
        policy: &aeris_net::Policy,
        doc: &aeris_net::Url,
    ) -> aeris_content::NetFetcher {
        aeris_content::NetFetcher {
            policy: policy.clone(),
            storage: self
                .profile
                .clone()
                .and_then(|p| aeris_content::OriginStorage::for_document(p, doc)),
            cookies: Some(self.cookies.clone()),
            document: doc.clone(),
        }
    }
}

pub fn policy_for(url: &aeris_net::Url) -> aeris_net::Policy {
    let mut policy = aeris_net::Policy {
        max_body_bytes: 16 << 20,
        ..aeris_net::Policy::default()
    };
    if url.scheme() == "file" {
        // A local document may load files from its own directory (and below) only.
        if let Ok(p) = url.to_file_path() {
            policy.file_root = p.parent().map(|d| d.to_path_buf());
        }
    }
    policy
}

pub fn scale_surface(s: &Surface, zoom: f32) -> Surface {
    if (zoom - 1.0).abs() < f32::EPSILON || s.w == 0 || s.h == 0 {
        return Surface {
            rgba: s.rgba.clone(),
            w: s.w,
            h: s.h,
        };
    }
    let nw = ((s.w as f32 * zoom).round() as u32).max(1);
    let nh = ((s.h as f32 * zoom).round() as u32).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    for y in 0..nh {
        let sy = ((y as f32 / zoom) as u32).min(s.h - 1);
        for x in 0..nw {
            let sx = ((x as f32 / zoom) as u32).min(s.w - 1);
            let si = ((sy * s.w + sx) * 4) as usize;
            let di = ((y * nw + x) * 4) as usize;
            out[di..di + 4].copy_from_slice(&s.rgba[si..si + 4]);
        }
    }
    Surface {
        rgba: out,
        w: nw,
        h: nh,
    }
}

/// Fetch the top-level document: (final URL, HTML text). `initiator`: the document that
/// navigated (links, forms, location), None for user-typed navigation. `post`: form POST
/// body (Content-Type, bytes).
pub fn fetch_document(
    url: &aeris_net::Url,
    policy: &aeris_net::Policy,
    net: &Net,
    initiator: Option<&aeris_net::Url>,
    post: Option<(&str, &[u8])>,
) -> Result<(aeris_net::Url, String), String> {
    let ctx = aeris_net::RequestContext {
        jar: Some(&net.cookies),
        initiator,
        navigation: true,
        credentials: true,
        method: if post.is_some() { "POST" } else { "GET" },
        body: post,
    };
    let r = aeris_net::fetch_with(url, policy, &ctx).map_err(|e| e.to_string())?;
    if !r.ok() {
        return Err(format!(
            "The server answered with HTTP status {}.",
            r.status
        ));
    }
    let (mime, charset) = r.mime();
    if !matches!(mime.as_str(), "text/html" | "" | "application/octet-stream") {
        return Err(format!("Content of type {mime} cannot be displayed yet."));
    }
    // HTML encoding sniffing: BOM, HTTP charset, <meta> prescan, then UTF-8/windows-1252.
    let enc = aeris_encoding::sniff_html(&r.body, charset.as_deref())
        .map_err(|n| format!("Text encoding {n} is not supported yet."))?;
    Ok((r.url, aeris_encoding::decode(&r.body, enc)))
}

impl Tab {
    pub fn new() -> Tab {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Tab {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            lifecycle: aeris_governor::Lifecycle::Active,
            last_interaction: 0,
            edited: false,
            list: None,
            history: vec![],
            pos: 0,
            doc_url: None,
            title: "New tab".into(),
            surface: Surface::default(),
            scroll: 0,
            page_scroll: 0,
            live: false,
            error: false,
            host: None,
            epoch: 0,
            width: 0,
            policy: aeris_net::Policy::default(),
            status: String::new(),
            zoom: 1.0,
            pending: None,
            pending_body: None,
            post_body: None,
            initiator: None,
        }
    }

    pub fn current(&self) -> Option<&aeris_net::Url> {
        self.history.get(self.pos)
    }

    pub fn can_back(&self) -> bool {
        self.pos > 0 && !self.history.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        self.pos + 1 < self.history.len()
    }

    /// Navigate to a new URL (adds a history entry).
    pub fn navigate(&mut self, url: aeris_net::Url) {
        if !self.history.is_empty() {
            self.history.truncate(self.pos + 1);
            self.pos += 1;
        }
        self.history.push(url);
        self.pos = self.history.len() - 1;
        self.scroll = 0;
    }

    fn show_internal(
        &mut self,
        fonts: &aeris_text::SystemFonts,
        title: &str,
        html: &str,
        w: u32,
        h: u32,
    ) -> Result<(), String> {
        let (ew, eh) = self.eff_size(w, h);
        let (_, lay) = internal_layout(html, fonts, ew, eh)?;
        let list = aeris_layout::display_list(&lay);
        let raw = raster(&list, fonts, None)?;
        self.surface = scale_surface(&raw, self.zoom);
        self.list = Some(list);
        self.title = title.to_string();
        self.live = false;
        Ok(())
    }

    /// Layout viewport for this tab's zoom: zooming in shrinks the CSS viewport so
    /// layout and raster run at device resolution; the surface is presented scaled.
    pub fn eff_size(&self, w: u32, h: u32) -> (u32, u32) {
        let z = self.zoom.max(0.05);
        (
            (((w as f32) / z).round() as u32).clamp(1, 16384),
            (((h as f32) / z).round() as u32).clamp(1, 16384),
        )
    }

    /// (Re)load the current history entry into a viewport of `w` x `h` (device px).
    pub fn load(
        &mut self,
        fonts: &aeris_text::SystemFonts,
        net: &Net,
        w: u32,
        h: u32,
    ) -> Result<(), String> {
        let (w, h) = self.eff_size(w, h);
        self.width = w;
        self.error = false;
        let Some(url) = self.current().cloned() else {
            self.doc_url = None;
            return self.show_internal(fonts, "New tab", &ui::new_tab_page(), w, h);
        };
        if self.host.as_ref().is_none_or(|h| !h.is_alive()) {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            match RendererHost::spawn(
                &exe,
                &["--type=renderer"],
                aeris_text::FontSource::catalog(&fonts.source),
            ) {
                Ok(h) => {
                    self.status = format!(
                        "renderer pid={} seccomp=true namespaces={}",
                        h.pid, h.namespaces
                    );
                    // Local diagnostics: one line per renderer process (no page content).
                    eprintln!("{}", self.status);
                    self.host = Some(h);
                }
                Err(HostError::SandboxUnavailable) => {
                    self.status = "sandbox unavailable".into();
                    eprintln!("{}", self.status);
                    self.error = true;
                    let p = ui::internal_page(
                        "Sandbox unavailable",
                        "Aeris will not display web content without its process sandbox on this system.",
                    );
                    return self.show_internal(fonts, "Sandbox unavailable", &p, w, h);
                }
                Err(e) => return Err(format!("cannot start renderer: {e:?}")),
            }
        }
        self.epoch += 1;
        self.policy = policy_for(&url);
        // Navigation: the browser process fetches the document (renderers have no network).
        let initiator = self.initiator.take();
        let post = self.post_body.take();
        let r = fetch_document(
            &url,
            &self.policy,
            net,
            initiator.as_ref(),
            post.as_ref().map(|(ct, b)| (ct.as_str(), b.as_slice())),
        );
        net.save_cookies();
        let (final_url, html) = match r {
            Ok(x) => x,
            Err(m) => {
                eprintln!("navigation failed");
                self.doc_url = Some(url.clone());
                self.error = true;
                let p = ui::internal_page("This page could not be loaded", &m);
                return self.show_internal(fonts, "Not loaded", &p, w, h);
            }
        };
        self.doc_url = Some(final_url.clone());
        let fetcher = net.fetcher(&self.policy, &final_url);
        let host = self.host.as_mut().unwrap();
        self.page_scroll = 0; // a new document starts at the top
        let r = host.load_with(
            &fonts.source,
            &fetcher,
            DocId(1),
            self.epoch,
            final_url.as_str(),
            &html,
            w,
            h,
        );
        let res = self.accept(fonts, r, w, h);
        net.save_cookies();
        res
    }

    fn accept(
        &mut self,
        fonts: &aeris_text::SystemFonts,
        r: Result<aeris_content::Frame, HostError>,
        w: u32,
        h: u32,
    ) -> Result<(), String> {
        match r {
            Ok(frame) => {
                self.pending = frame.navigate;
                self.pending_body = frame.navigate_body;
                self.edited = frame.edited_forms;
                // Unchanged display list (e.g. pointer motion without hover styles): keep the
                // raster.
                let same = self.live && self.list.as_ref() == Some(&frame.list);
                // Console output is page content: printed only when the user opts in.
                if std::env::var_os("AERIS_DEVTOOLS_CONSOLE").is_some() {
                    for u in &frame.unsupported {
                        eprintln!("unsupported: {u}");
                    }
                    for c in &frame.console {
                        eprintln!("[console] {c}");
                    }
                }
                if !same {
                    let raw = raster(&frame.list, fonts, None)?;
                    self.surface = scale_surface(&raw, self.zoom);
                    self.list = Some(frame.list);
                }
                if let Some((_, y)) = frame.scroll_to {
                    // Script or fragment scroll; the renderer already clamped it to the
                    // document, the shell clamps it to the raster.
                    let max = self.surface.h.saturating_sub(h);
                    self.scroll = (y.round() as u32).min(max);
                    self.page_scroll = self.scroll;
                }
                self.title = if frame.title.is_empty() {
                    self.doc_url
                        .as_ref()
                        .map(|u| u.to_string())
                        .unwrap_or_default()
                } else {
                    frame.title
                };
                self.live = true;
                Ok(())
            }
            Err(HostError::Load(m)) => {
                self.error = true;
                let p = ui::internal_page("This page uses unsupported features", &m);
                self.show_internal(fonts, "Unsupported", &p, w, h)
            }
            Err(e) => {
                eprintln!("renderer failure: {e:?}");
                self.status = format!("renderer failure: {e:?}");
                self.error = true;
                let p = ui::internal_page(
                    "This page crashed",
                    "The renderer process stopped. Other tabs are not affected.",
                );
                self.show_internal(fonts, "Crashed", &p, w, h)
            }
        }
    }

    /// Renderer process id, if a renderer is running.
    pub fn pid(&self) -> Option<u32> {
        self.host.as_ref().filter(|h| h.is_alive()).map(|h| h.pid)
    }

    /// Hibernate: destroy the renderer; keep URL, history, title and scroll position.
    pub fn hibernate(&mut self) {
        self.host = None;
        self.surface = Surface::default();
        self.list = None;
        self.live = false;
        self.edited = false;
        self.lifecycle = aeris_governor::Lifecycle::Hibernated;
    }

    /// Drop the raster surface (reconstructible from the display list).
    pub fn trim(&mut self) -> u64 {
        if self.list.is_none() {
            return 0;
        }
        let freed = self.surface.rgba.len() as u64;
        self.surface = Surface::default();
        freed
    }

    /// Make the tab usable again after activation: reload a hibernated tab (restoring the
    /// scroll position) or re-raster a trimmed surface.
    pub fn restore(
        &mut self,
        fonts: &aeris_text::SystemFonts,
        net: &Net,
        w: u32,
        h: u32,
    ) -> Result<(), String> {
        if self.lifecycle == aeris_governor::Lifecycle::Hibernated {
            let scroll = self.scroll;
            self.load(fonts, net, w, h)?;
            self.scroll = scroll.min(self.surface.h.saturating_sub(h));
        } else if self.surface.rgba.is_empty() {
            if let Some(l) = &self.list {
                let raw = raster(l, fonts, None)?;
                self.surface = scale_surface(&raw, self.zoom);
            }
        }
        self.lifecycle = aeris_governor::Lifecycle::Active;
        Ok(())
    }

    /// Validate and take the page's navigation request.
    pub fn take_pending(&mut self) -> Option<Result<aeris_net::Url, String>> {
        let raw = self.pending.take()?;
        let body = self.pending_body.take();
        let from = self.doc_url.as_ref().map(|u| u.scheme().to_string());
        Some(match aeris_net::parse_url(&raw, None) {
            Ok(u) if body.is_some() && !matches!(u.scheme(), "http" | "https") => Err(format!(
                "Form submission to {} URLs is not supported.",
                u.scheme()
            )),
            Ok(u) if !matches!(u.scheme(), "http" | "https" | "file" | "data") => Err(format!(
                "Navigation to {} URLs is not supported.",
                u.scheme()
            )),
            Ok(u) if u.scheme() == "file" && from.as_deref() != Some("file") => {
                Err("A web page cannot open local files.".into())
            }
            Ok(u) => {
                self.initiator = self.doc_url.clone();
                self.post_body = body;
                Ok(u)
            }
            Err(e) => Err(e.to_string()),
        })
    }

    /// Tell the page about a user scroll (fires `scroll` there); true if a new frame was shown.
    pub fn sync_scroll(
        &mut self,
        fonts: &aeris_text::SystemFonts,
        net: &Net,
        h: u32,
    ) -> Result<bool, String> {
        if self.scroll == self.page_scroll || !self.live {
            return Ok(false);
        }
        self.page_scroll = self.scroll;
        let ev = aeris_ipc::InputEvent::Scroll {
            x: 0.0,
            y: self.scroll as f32,
        };
        self.input(fonts, net, ev, h)
    }

    /// Forward input to the page; true if a new frame was shown.
    pub fn input(
        &mut self,
        fonts: &aeris_text::SystemFonts,
        net: &Net,
        ev: aeris_ipc::InputEvent,
        h: u32,
    ) -> Result<bool, String> {
        if !self.live || self.host.as_ref().is_none_or(|h| !h.is_alive()) {
            return Ok(false);
        }
        let Some(doc) = self.doc_url.clone() else {
            return Ok(false);
        };
        let fetcher = net.fetcher(&self.policy, &doc);
        let w = self.width;
        let host = self.host.as_mut().unwrap();
        let r = host.input_with(&fonts.source, &fetcher, DocId(1), self.epoch, w, ev);
        let title = self.title.clone();
        let before = self.list.clone();
        let scroll_before = self.scroll;
        self.accept(fonts, r, w, h)?;
        net.save_cookies();
        if self.title.is_empty() {
            self.title = title;
        }
        Ok(before != self.list || self.scroll != scroll_before || self.pending.is_some())
    }
}

/// Which chrome control a point hits.
#[derive(Debug, Clone, PartialEq)]
pub enum ChromeHit {
    Tab(usize),
    NewTab,
    Back,
    Forward,
    Reload,
    Address,
    None,
}

pub struct Browser {
    pub fonts: aeris_text::SystemFonts,
    /// Profile storage and cookies.
    pub net: Net,
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// Address bar text being edited, and whether the next keystroke replaces it.
    pub editing: Option<(String, bool)>,
    pub ww: u32,
    pub wh: u32,
    chrome: Option<(aeris_dom::Document, aeris_layout::Layout, Surface)>,
    pub governor: aeris_governor::Governor,
    started: std::time::Instant,
    /// Recent interventions (bounded; origins only, never full URLs).
    pub journal: std::collections::VecDeque<String>,
    pub last_samples: Vec<(u64, aeris_governor::ResourceSample)>,
    /// Test hook: force a pressure level after each system sample.
    pub simulate_pressure: Option<aeris_governor::PressureLevel>,
    /// Recently closed tabs (Ctrl+Shift+T restores). Bounded.
    pub closed_tabs: Vec<Vec<aeris_net::Url>>,
    /// Bookmarked URLs (persisted to the profile).
    pub bookmarks: Vec<aeris_net::Url>,
    /// Visited URLs (most recent last; persisted, bounded).
    pub visit_history: Vec<aeris_net::Url>,
}

impl Browser {
    pub fn new(fonts: aeris_text::SystemFonts, ww: u32, wh: u32) -> Browser {
        Browser {
            fonts,
            net: Net::open(),
            tabs: vec![Tab::new()],
            active: 0,
            editing: None,
            ww,
            wh,
            chrome: None,
            governor: aeris_governor::Governor::new(aeris_governor::Config::default()),
            started: std::time::Instant::now(),
            journal: Default::default(),
            last_samples: vec![],
            simulate_pressure: None,
            closed_tabs: vec![],
            bookmarks: Vec::new(),
            visit_history: Vec::new(),
        }
    }

    fn profile_list(&self, name: &str) -> Vec<String> {
        self.net
            .profile
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p.dir().join(name)).ok())
            .map(|s| {
                s.lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn save_profile_list(&self, name: &str, items: &[String]) {
        if let Some(p) = &self.net.profile {
            let path = p.dir().join(name);
            let tmp = path.with_extension("tmp");
            let data = items.join("\n");
            if std::fs::write(&tmp, data).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    /// Load bookmarks/history from the profile (called once at startup).
    pub fn load_profile_lists(&mut self) {
        self.bookmarks = self
            .profile_list("bookmarks")
            .iter()
            .filter_map(|s| aeris_net::parse_url(s, None).ok())
            .collect();
        self.visit_history = self
            .profile_list("history")
            .iter()
            .filter_map(|s| aeris_net::parse_url(s, None).ok())
            .collect();
    }

    /// Record a completed navigation in history (bounded, persisted).
    pub fn record_visit(&mut self, url: &aeris_net::Url) {
        if matches!(url.scheme(), "http" | "https" | "file") {
            self.visit_history.push(url.clone());
            if self.visit_history.len() > 500 {
                let excess = self.visit_history.len() - 500;
                self.visit_history.drain(..excess);
            }
            let items: Vec<String> = self
                .visit_history
                .iter()
                .map(|u| u.as_str().to_string())
                .collect();
            self.save_profile_list("history", &items);
        }
    }

    /// Toggle a bookmark for `url` (Ctrl+D). Returns true if now bookmarked.
    pub fn bookmark_toggle(&mut self, url: &aeris_net::Url) -> bool {
        let key = url.as_str();
        if let Some(i) = self.bookmarks.iter().position(|u| u.as_str() == key) {
            self.bookmarks.remove(i);
            let items: Vec<String> = self
                .bookmarks
                .iter()
                .map(|u| u.as_str().to_string())
                .collect();
            self.save_profile_list("bookmarks", &items);
            false
        } else {
            self.bookmarks.push(url.clone());
            let items: Vec<String> = self
                .bookmarks
                .iter()
                .map(|u| u.as_str().to_string())
                .collect();
            self.save_profile_list("bookmarks", &items);
            true
        }
    }

    pub fn is_bookmarked(&self, url: &aeris_net::Url) -> bool {
        self.bookmarks.iter().any(|u| u.as_str() == url.as_str())
    }

    /// Close the active tab, remembering its history for Ctrl+Shift+T. Returns
    /// false when that was the last tab (caller should quit).
    pub fn close_active_tab(&mut self) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let t = self.tabs.remove(self.active);
        if !t.history.is_empty() {
            self.closed_tabs.push(t.history.clone());
            if self.closed_tabs.len() > 10 {
                self.closed_tabs.remove(0);
            }
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        true
    }

    /// Restore the most recently closed tab (Ctrl+Shift+T).
    pub fn restore_closed_tab(&mut self) -> bool {
        let Some(hist) = self.closed_tabs.pop() else {
            return false;
        };
        let mut t = Tab::new();
        t.history = hist;
        t.pos = t.history.len().saturating_sub(1);
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        true
    }

    pub fn history_page(&self) -> String {
        let mut rows = String::new();
        for u in self.visit_history.iter().rev().take(100) {
            rows.push_str(&format!(
                "<div style='padding:6px 0;border-bottom:1px solid #DDD'><a href='{}'>{}</a></div>",
                ui::escape(u.as_str()),
                ui::escape(u.as_str())
            ));
        }
        if rows.is_empty() {
            rows = "<p>No history yet. Visited pages appear here.</p>".into();
        }
        format!(
            "<title>History</title><body style='font-family:sans-serif;margin:32px;color:#17212B'>\
             <h1 style='color:#176C65'>History</h1>{rows}</body>"
        )
    }

    pub fn bookmarks_page(&self) -> String {
        let mut rows = String::new();
        for u in &self.bookmarks {
            rows.push_str(&format!(
                "<div style='padding:6px 0;border-bottom:1px solid #DDD'><a href='{}'>{}</a></div>",
                ui::escape(u.as_str()),
                ui::escape(u.as_str())
            ));
        }
        if rows.is_empty() {
            rows = "<p>No bookmarks yet. Press Ctrl+D on a page to bookmark it.</p>".into();
        }
        format!(
            "<title>Bookmarks</title><body style='font-family:sans-serif;margin:32px;color:#17212B'>\
             <h1 style='color:#176C65'>Bookmarks</h1>{rows}</body>"
        )
    }

    pub fn downloads_page(&self) -> String {
        "<title>Downloads</title><body style='font-family:sans-serif;margin:32px;color:#17212B'>\
         <h1 style='color:#176C65'>Downloads</h1><p>No downloads yet.</p>\
         <p style='color:#555'>Aeris does not download files automatically. Downloads you save \
         will be listed here with their origin and destination.</p></body>"
            .to_string()
    }

    pub fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Record user interaction with the active tab.
    pub fn touch(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        let now = self.now_ms();
        let t = &mut self.tabs[self.active];
        t.last_interaction = now;
        // A hibernated tab becomes Active only through restore().
        if t.lifecycle != aeris_governor::Lifecycle::Hibernated {
            t.lifecycle = aeris_governor::Lifecycle::Active;
        }
    }

    /// Switch tabs, restoring a hibernated or trimmed tab.
    pub fn activate(&mut self, i: usize) -> Result<(), String> {
        if self.tabs.is_empty() {
            return Ok(());
        }
        self.active = i.min(self.tabs.len() - 1);
        self.touch();
        let (w, h) = (self.ww, self.page_h());
        let fonts = &self.fonts;
        let net = self.net.clone();
        let r = self.tabs[self.active].restore(fonts, &net, w, h);
        self.invalidate_chrome();
        r
    }

    fn journal(&mut self, line: String) {
        if self.journal.len() >= 100 {
            self.journal.pop_front();
        }
        if let Some(p) = &self.net.profile {
            use std::io::Write;
            let path = p.dir().join("governor.log");
            // Bounded log: start over past 256 KiB.
            if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
                let _ = std::fs::remove_file(&path);
            }
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(f, "{line}");
            }
        }
        self.journal.push_back(line);
    }

    /// Governor tick: sample, update pressure, decide, re-validate and apply.
    pub fn tick(&mut self) -> bool {
        use aeris_governor::{Action, InterventionStatus, Lifecycle};
        let now = self.now_ms();
        let sys = aeris_governor::sample::system(now);
        let cfg = self.governor.cfg.clone();
        self.governor.pressure.update(&sys, &cfg);
        if let Some(l) = self.simulate_pressure {
            self.governor.pressure.state.level = l;
            self.governor.pressure.state.source = "simulated";
        }
        let mut samples = vec![];
        let states: Vec<aeris_governor::TabState> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let s = t.pid().map(|p| aeris_governor::sample::process(p, now));
                if let Some(s) = &s {
                    samples.push((t.id, s.clone()));
                }
                aeris_governor::TabState {
                    id: t.id,
                    foreground: i == self.active,
                    lifecycle: t.lifecycle,
                    document_epoch: t.epoch,
                    edited_forms: t.edited,
                    pinned: false,
                    media_active: false,
                    pending_download: false,
                    // A page is live but its renderer is gone (crash): state unknown.
                    unknown_state: t.live && t.pid().is_none(),
                    last_interaction_ms: t.last_interaction,
                    private_bytes: s.and_then(|s| s.private_bytes),
                }
            })
            .collect();
        self.last_samples = samples;
        let decisions = self.governor.decide(now, &states);
        let mut changed = false;
        for d in decisions {
            let Some(i) = self.tabs.iter().position(|t| t.id == d.target) else {
                continue;
            };
            let Some(st) = states.iter().find(|s| s.id == d.target) else {
                continue;
            };
            // Re-validate against the current state (the active tab may have changed).
            let mut cur = st.clone();
            cur.foreground = i == self.active;
            cur.edited_forms = self.tabs[i].edited;
            cur.lifecycle = self.tabs[i].lifecycle;
            cur.document_epoch = self.tabs[i].epoch;
            cur.unknown_state = self.tabs[i].live && self.tabs[i].pid().is_none();
            if !aeris_governor::still_valid(&d, &cur, self.now_ms()) {
                continue;
            }
            let t0 = std::time::Instant::now();
            let status = match d.action {
                Action::MarkWarm => {
                    self.tabs[i].lifecycle = Lifecycle::Warm;
                    InterventionStatus::Applied
                }
                Action::Freeze => {
                    self.tabs[i].lifecycle = Lifecycle::Frozen;
                    InterventionStatus::Applied
                }
                Action::Hibernate => {
                    self.tabs[i].hibernate();
                    changed = true;
                    InterventionStatus::Applied
                }
                Action::TrimCaches => {
                    if self.tabs[i].trim() > 0 {
                        InterventionStatus::Applied
                    } else {
                        InterventionStatus::Skipped
                    }
                }
                Action::NotifyUser => {
                    eprintln!("notice: the current page uses a lot of memory under pressure; reloading it may help");
                    InterventionStatus::Applied
                }
            };
            if d.action == Action::MarkWarm {
                continue; // not journaled (frequent, non-destructive)
            }
            let r = aeris_governor::InterventionResult {
                id: d.id,
                status,
                // No paired process-family observation surrounds this action.
                observed_delta: None,
                latency_ms: t0.elapsed().as_millis() as u64,
                restore_outcome: None,
            };
            self.journal(format!(
                "t={now}ms {:?} {:?} tab={} reason=\"{}\" delta={:?} latency={}ms",
                d.action, r.status, d.target, d.reason, r.observed_delta, r.latency_ms
            ));
        }
        if changed {
            self.invalidate_chrome();
        }
        changed
    }

    /// The `aeris:memory` dashboard (read-only; titles escaped; origins only).
    pub fn memory_page(&self) -> String {
        let p = &self.governor.pressure.state;
        let mb = |b: Option<u64>| {
            b.map(|b| format!("{:.1} MiB", b as f64 / 1048576.0))
                .unwrap_or_else(|| "unknown".into())
        };
        let mut rows = String::new();
        for (i, t) in self.tabs.iter().enumerate() {
            let s = self
                .last_samples
                .iter()
                .find(|(id, _)| *id == t.id)
                .map(|(_, s)| s);
            rows.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{:?}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                if i == self.active { "&#9679;" } else { "" },
                ui::escape(&t.title),
                t.lifecycle,
                mb(s.and_then(|s| s.private_bytes)),
                mb(s.and_then(|s| s.pss_bytes)),
                mb(Some(t.surface.rgba.len() as u64)),
                if t.edited { "unsaved form input" } else { "" },
            ));
        }
        let journal: String = self
            .journal
            .iter()
            .rev()
            .take(30)
            .map(|l| format!("<li><code>{}</code></li>", ui::escape(l)))
            .collect();
        format!(
            "<title>Memory</title><body style='font-family:sans-serif;margin:32px;color:#17212B'>\
             <h1 style='color:#176C65'>Memory</h1><p>Pressure: <b>{:?}</b> (source: {})</p>\
             <table border=1 cellpadding=4 style='border-collapse:collapse'><tr><th></th><th>Tab</th><th>State</th>\
             <th>Renderer private</th><th>Renderer PSS</th><th>Raster in browser</th><th>Protected</th></tr>{rows}</table>\
             <h2>Recent interventions</h2><ul>{journal}</ul>\
             <p style='color:#555'>Measurements: Linux /proc smaps_rollup per renderer; unknown values are shown as unknown, never 0. Hibernated tabs reload on activation; form input, scripts state and uploads are not restored.</p></body>",
            p.level, p.source
        )
    }

    pub fn page_h(&self) -> u32 {
        self.wh.saturating_sub(CHROME_H).max(1)
    }

    pub fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn load_active(&mut self) -> Result<(), String> {
        let (w, h) = (self.ww, self.page_h());
        let cur = self.tabs[self.active]
            .current()
            .map(|u| u.as_str().to_string());
        if let Some(u) = cur.as_deref() {
            if u == "aeris:memory"
                || u == "about:history"
                || u == "about:bookmarks"
                || u == "about:downloads"
            {
                if u == "aeris:memory" {
                    self.tick();
                }
                let html = match u {
                    "aeris:memory" => self.memory_page(),
                    "about:history" => self.history_page(),
                    "about:bookmarks" => self.bookmarks_page(),
                    _ => self.downloads_page(),
                };
                let fonts = &self.fonts;
                let t = &mut self.tabs[self.active];
                let (ew, eh) = t.eff_size(w, h);
                let (_, lay) = internal_layout(&html, fonts, ew, eh)?;
                let raw = raster(&aeris_layout::display_list(&lay), fonts, None)?;
                let z = t.zoom;
                t.surface = scale_surface(&raw, z);
                t.title = match u {
                    "aeris:memory" => "Memory",
                    "about:history" => "History",
                    "about:bookmarks" => "Bookmarks",
                    _ => "Downloads",
                }
                .into();
                t.doc_url = t.current().cloned();
                t.live = false;
                t.error = false;
                self.invalidate_chrome();
                return Ok(());
            }
        }
        let fonts = &self.fonts;
        let r = self.tabs[self.active].load(fonts, &self.net, w, h);
        self.invalidate_chrome();
        r?;
        if let Some(u) = self.tabs[self.active].doc_url.clone() {
            self.record_visit(&u);
        }
        self.follow_pending()
    }

    /// Follow navigations requested by the active page (links, `location`), at most 10 in a
    /// row without user input (redirect-loop guard for script navigation).
    pub fn follow_pending(&mut self) -> Result<(), String> {
        for _ in 0..10 {
            let (w, h) = (self.ww, self.page_h());
            let t = &mut self.tabs[self.active];
            match t.take_pending() {
                None => return Ok(()),
                Some(Ok(u)) => {
                    t.navigate(u);
                    t.load(&self.fonts, &self.net, w, h)?;
                }
                Some(Err(m)) => {
                    eprintln!("navigation refused: {m}");
                    return Ok(());
                }
            }
            self.invalidate_chrome();
        }
        let t = &mut self.tabs[self.active];
        t.pending = None;
        eprintln!("navigation refused: too many script navigations in a row");
        Ok(())
    }

    pub fn invalidate_chrome(&mut self) {
        self.chrome = None;
    }

    fn chrome_view(&self) -> String {
        let t = &self.tabs[self.active];
        let v = ChromeView {
            tabs: self
                .tabs
                .iter()
                .enumerate()
                .map(|(i, t)| TabView {
                    title: &t.title,
                    active: i == self.active,
                })
                .collect(),
            url: t.doc_url.as_ref().or(t.current()),
            editing: self.editing.as_ref().map(|(s, _)| s.as_str()),
            can_back: t.can_back(),
            can_forward: t.can_forward(),
            loading_error: t.error,
            bookmarked: t.current().map(|u| self.is_bookmarked(u)).unwrap_or(false),
            zoom: t.zoom,
        };
        ui::chrome_html(&v, self.ww)
    }

    fn ensure_chrome(&mut self) -> Result<(), String> {
        if self.chrome.is_none() {
            let html = self.chrome_view();
            let (doc, lay) = internal_layout(&html, &self.fonts, self.ww, CHROME_H)?;
            let s = raster(
                &aeris_layout::display_list(&lay),
                &self.fonts,
                Some(CHROME_H),
            )?;
            self.chrome = Some((doc, lay, s));
        }
        Ok(())
    }

    pub fn hit_chrome(&mut self, x: i32, y: i32) -> ChromeHit {
        if self.ensure_chrome().is_err() {
            return ChromeHit::None;
        }
        let (doc, lay, _) = self.chrome.as_ref().unwrap();
        let mut n = aeris_layout::hit_test(lay, x as f32, y as f32);
        // Walk up to the nearest element with an id.
        while let Some(id) = n {
            if let Some(v) = doc.attr(id, "id") {
                return match v {
                    "newtab" => ChromeHit::NewTab,
                    "back" => ChromeHit::Back,
                    "fwd" => ChromeHit::Forward,
                    "reload" => ChromeHit::Reload,
                    "addr" => ChromeHit::Address,
                    t => t
                        .strip_prefix("tab-")
                        .and_then(|i| i.parse().ok())
                        .map(ChromeHit::Tab)
                        .unwrap_or(ChromeHit::None),
                };
            }
            n = doc.node(id).and_then(|x| x.parent);
        }
        ChromeHit::None
    }

    /// The full window image: chrome on top, the active tab's viewport below.
    pub fn compose(&mut self) -> Result<Vec<u8>, String> {
        self.ensure_chrome()?;
        let (ww, wh) = (self.ww, self.wh);
        let mut out = vec![255u8; (ww * wh * 4) as usize];
        let chrome = &self.chrome.as_ref().unwrap().2;
        let blit = |out: &mut Vec<u8>, s: &Surface, sy0: u32, dy0: u32, rows: u32| {
            let cw = ww.min(s.w) as usize;
            for r in 0..rows {
                let (sy, dy) = (sy0 + r, dy0 + r);
                if sy >= s.h || dy >= wh {
                    break;
                }
                let src = &s.rgba[(sy * s.w) as usize * 4..][..cw * 4];
                out[(dy * ww) as usize * 4..][..cw * 4].copy_from_slice(src);
            }
        };
        blit(&mut out, chrome, 0, 0, CHROME_H.min(wh));
        let t = &self.tabs[self.active];
        blit(
            &mut out,
            &t.surface,
            t.scroll,
            CHROME_H,
            wh.saturating_sub(CHROME_H),
        );
        Ok(out)
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn trimming_after_an_error_restores_the_error_surface() {
        let fonts = aeris_text::SystemFonts::load().unwrap();
        let mut tab = Tab::new();
        let (_, previous) = internal_layout("<body>Previous document", &fonts, 320, 200).unwrap();
        tab.list = Some(aeris_layout::display_list(&previous));
        tab.show_internal(&fonts, "Not loaded", "<body>Navigation failed", 320, 200)
            .unwrap();
        let expected = tab.surface.rgba.clone();
        assert!(tab.trim() > 0);
        let net = Net {
            profile: None,
            cookies: Default::default(),
        };
        tab.restore(&fonts, &net, 320, 200).unwrap();
        assert!(tab.surface.rgba == expected);
    }
}
