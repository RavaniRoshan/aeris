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
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

// ---------- renderer side ----------

fn send(s: &UnixStream, m: &ToBrowser) {
    if write_frame(&mut &*s, &m.encode()).is_err() {
        std::process::exit(0); // browser went away
    }
}

fn recv(s: &UnixStream) -> ToRenderer {
    match read_frame(&mut &*s).and_then(|b| ToRenderer::decode(&b)) {
        Ok(m) => m,
        Err(IpcError::Closed) => std::process::exit(0),
        Err(e) => panic!("renderer: protocol error from browser: {e:?}"),
    }
}

struct BrokeredFonts<'a> {
    chan: &'a UnixStream,
    catalog: FontCatalog,
    data: RefCell<HashMap<u32, Option<FontData>>>,
    fallback: RefCell<HashMap<char, Option<u32>>>,
}

impl FontSource for BrokeredFonts<'_> {
    fn catalog(&self) -> &FontCatalog {
        &self.catalog
    }
    fn load(&self, face: u32) -> Option<FontData> {
        if let Some(d) = self.data.borrow().get(&face) {
            return d.clone();
        }
        send(self.chan, &ToBrowser::NeedFont { face });
        let r = match recv(self.chan) {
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
        send(self.chan, &ToBrowser::NeedFallback { ch: c as u32 });
        let r = match recv(self.chan) {
            ToRenderer::FallbackReply { ch, face } if ch == c as u32 => face,
            m => panic!("renderer: unexpected reply to NeedFallback: {m:?}"),
        };
        self.fallback.borrow_mut().insert(c, r);
        r
    }
}

struct Rendered {
    list: DisplayList,
    unsupported: Vec<String>,
    console: Vec<String>,
}

const MAX_CONSOLE_LINES: usize = 1000;
const MAX_CONSOLE_LINE: usize = 2000;

fn render_document(
    fonts: &Fonts<BrokeredFonts>,
    html: &str,
    w: u32,
    h: u32,
) -> Result<Rendered, String> {
    let doc =
        aeris_dom::parse(html, aeris_html::Limits::default()).map_err(|e| format!("{e:?}"))?;
    // Scripts run inside the sandboxed renderer with step and heap budgets.
    let js_limits = aeris_js::Limits {
        max_duration: Some(std::time::Duration::from_secs(5)),
        max_heap_objects: 4_000_000,
        ..aeris_js::Limits::default()
    };
    let (doc, run) = aeris_webapi::run_page_scripts(doc, js_limits);
    let mut console: Vec<String> = run
        .console
        .iter()
        .cloned()
        .chain(run.errors.iter().cloned())
        .take(MAX_CONSOLE_LINES)
        .map(|l| l.chars().take(MAX_CONSOLE_LINE).collect())
        .collect();
    if run.console.len() + run.errors.len() > MAX_CONSOLE_LINES {
        console.push("(console output truncated)".into());
    }
    let ctx = aeris_style::Context {
        viewport_w: w as f32,
        viewport_h: h as f32,
        scripting: true,
    };
    let styles = aeris_style::compute_with(&doc, ctx, &FontMetricsOnly(fonts));
    let lay = aeris_layout::layout(&doc, &styles, fonts, ctx);
    let mut unsupported = run.unsupported.clone();
    unsupported.extend(styles.unsupported.iter().cloned());
    unsupported.extend(lay.unsupported.iter().cloned());
    Ok(Rendered {
        list: aeris_layout::display_list(&lay),
        unsupported,
        console,
    })
}

/// Style loader that loads no external resources (the renderer has no network or file
/// access) but supplies font metrics for the `ex`/`ch` units.
struct FontMetricsOnly<'a, 'b>(&'a Fonts<BrokeredFonts<'b>>);
impl aeris_style::StyleLoader for FontMetricsOnly<'_, '_> {
    fn load(&self, _: Option<&str>, _: &str) -> Option<(String, String)> {
        None
    }
    fn font_ratios(&self, families: &[String], weight: u16, italic: bool) -> Option<(f32, f32)> {
        self.0.font_ratios(families, weight, italic)
    }
}

/// Entry point of a renderer process. The IPC channel is the process's stdin (a Unix socket).
pub fn renderer_main() -> ! {
    // Duplicate the channel before sandboxing (fcntl is not allowed afterwards).
    let chan = match std::io::stdin().as_fd().try_clone_to_owned() {
        Ok(fd) => UnixStream::from(fd),
        Err(e) => {
            eprintln!("renderer: no IPC channel on stdin: {e}");
            std::process::exit(2);
        }
    };
    let report = match aeris_sandbox::enter_renderer_sandbox() {
        Ok(r) => r,
        Err(e) => {
            // Fail closed: never process content without the sandbox.
            eprintln!("renderer: sandbox unavailable: {e:?}");
            std::process::exit(3);
        }
    };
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
        m => panic!("renderer: expected Init, got {m:?}"),
    };
    let fonts = Fonts::new(BrokeredFonts {
        chan: &chan,
        catalog,
        data: RefCell::new(HashMap::new()),
        fallback: RefCell::new(HashMap::new()),
    });
    loop {
        match recv(&chan) {
            ToRenderer::Load {
                doc,
                epoch,
                width,
                height,
                html,
            } => match render_document(&fonts, &html, width, height) {
                Ok(r) => send(
                    &chan,
                    &ToBrowser::Frame {
                        doc,
                        epoch,
                        list: r.list,
                        unsupported: r.unsupported,
                        console: r.console,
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
            },
            ToRenderer::Probe => {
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
}

pub struct RendererHost {
    child: Child,
    chan: UnixStream,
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
        let (host, child_end) = UnixStream::pair().map_err(|e| HostError::Spawn(e.kind()))?;
        let child = Command::new(exe)
            .args(args)
            .stdin(Stdio::from(std::os::fd::OwnedFd::from(child_end)))
            .stdout(Stdio::null())
            // Never inherit the browser's stderr: it may be a regular file, which the renderer's
            // RLIMIT_FSIZE=0 forbids writing (SIGXFSZ), and the renderer must not write into
            // browser-owned files. A bounded forwarder relays diagnostics instead.
            .stderr(Stdio::piped())
            .env_clear()
            .spawn()
            .map_err(|e| HostError::Spawn(e.kind()))?;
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
    pub fn render(
        &mut self,
        fonts: &LocalFonts,
        doc: DocId,
        epoch: u32,
        html: &str,
        width: u32,
        height: u32,
    ) -> Result<Frame, HostError> {
        self.send(&ToRenderer::Load {
            doc,
            epoch,
            width,
            height,
            html: html.to_string(),
        })?;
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
                ToBrowser::Frame {
                    doc: d,
                    epoch: e,
                    list,
                    unsupported,
                    console,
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
