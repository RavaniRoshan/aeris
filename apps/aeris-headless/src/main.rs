//! Offline headless CLI. Reads only local files; this binary contains no network code.
//!
//! aeris-headless tokens <file>
//! aeris-headless dom <file>
//! aeris-headless layout <file> [--width N] [--height N]
//! aeris-headless render <file> <out.png> [--width N] [--height N]
use aeris_dom::parse;
use aeris_html::{tokenize, Limits};
use std::process::ExitCode;

const MAX_INPUT: u64 = 16 << 20;

fn usage() -> ExitCode {
    eprintln!("usage: aeris-headless (tokens|dom|layout) <local-file> [--width N] [--height N]");
    eprintln!("       aeris-headless render <local-file> <out.png> [--width N] [--height N]");
    ExitCode::from(2)
}

fn read_local(path: &str) -> Result<String, ExitCode> {
    let meta = std::fs::metadata(path).map_err(|e| {
        eprintln!("error: cannot read file: {}", e.kind());
        ExitCode::from(1)
    })?;
    if meta.len() > MAX_INPUT {
        eprintln!("error: input larger than {MAX_INPUT} bytes");
        return Err(ExitCode::from(1));
    }
    let bytes = std::fs::read(path).map_err(|e| {
        eprintln!("error: cannot read file: {}", e.kind());
        ExitCode::from(1)
    })?;
    match aeris_encoding::sniff_html(&bytes, None) {
        Ok(enc) => Ok(aeris_encoding::decode(&bytes, enc)),
        Err(name) => {
            eprintln!("unsupported: text encoding {name}");
            Err(ExitCode::from(3))
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--type=renderer") {
        aeris_content::renderer_main();
    }
    let mut pos = vec![];
    let (mut width, mut height) = (800.0f32, 600.0f32);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--width" | "--height" => {
                let Some(v) = args
                    .get(i + 1)
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| *v >= 1.0 && *v <= 16384.0)
                else {
                    return usage();
                };
                if args[i] == "--width" {
                    width = v
                } else {
                    height = v
                }
                i += 2;
            }
            _ => {
                pos.push(args[i].clone());
                i += 1;
            }
        }
    }
    let (cmd, file) = match (pos.first(), pos.get(1)) {
        (Some(c), Some(f)) => (c.as_str(), f.as_str()),
        _ => return usage(),
    };
    let src = match read_local(file) {
        Ok(s) => s,
        Err(c) => return c,
    };
    match cmd {
        "tokens" if pos.len() == 2 => match tokenize(&src, Limits::default()) {
            Ok(toks) => {
                for t in toks {
                    println!("{t:?}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e:?}");
                ExitCode::from(3)
            }
        },
        "dom" | "layout" | "render" => {
            let doc = match parse(&src, Limits::default()) {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("error: {e:?}");
                    return ExitCode::from(3);
                }
            };
            if cmd == "dom" {
                print!("{}", doc.snapshot());
                return ExitCode::SUCCESS;
            }
            let fonts = match aeris_text::SystemFonts::load() {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("error: {e:?}: no system fonts found; text cannot be rendered");
                    return ExitCode::from(4);
                }
            };
            if cmd == "layout" {
                // In-process layout dump of the static document (scripts are not run here).
                let ctx = aeris_style::Context {
                    viewport_w: width,
                    viewport_h: height,
                    scripting: false,
                };
                let styles = aeris_style::compute(&doc, ctx);
                let lay = aeris_layout::layout(&doc, &styles, &fonts, ctx);
                for u in styles.unsupported.iter().chain(lay.unsupported.iter()) {
                    eprintln!("unsupported: {u}");
                }
                print!("{}", lay.dump());
                return ExitCode::SUCCESS;
            }
            let Some(out) = pos.get(2) else {
                return usage();
            };
            // Rendering (with scripts) happens in a sandboxed renderer process, as in the
            // desktop browser; this process only rasterizes the validated display list.
            let exe = match std::env::current_exe() {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(1);
                }
            };
            let mut host = match aeris_content::RendererHost::spawn(
                &exe,
                &["--type=renderer"],
                aeris_text::FontSource::catalog(&fonts.source),
            ) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("error: renderer: {e:?}");
                    return ExitCode::from(3);
                }
            };
            // Subresources (stylesheets, images, scripts) of the local file load through the
            // browser-side fetcher, limited to the file's own directory and below; no network
            // beyond loopback (online gate closed).
            let doc_url = match aeris_net::file_url_for(std::path::Path::new(file)) {
                Ok(u) => u,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(1);
                }
            };
            let policy = aeris_net::Policy {
                file_root: doc_url
                    .to_file_path()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf())),
                ..aeris_net::Policy::default()
            };
            let fetcher = aeris_content::NetFetcher {
                policy,
                document: doc_url.clone(),
                storage: None,
                cookies: None,
            };
            let frame = match host.load_with(
                &fonts.source,
                &fetcher,
                aeris_ipc::DocId(1),
                1,
                doc_url.as_str(),
                &src,
                width as u32,
                height as u32,
            ) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("error: {e:?}");
                    return ExitCode::from(3);
                }
            };
            for u in &frame.unsupported {
                eprintln!("unsupported: {u}");
            }
            if std::env::var_os("AERIS_DEVTOOLS_CONSOLE").is_some() {
                for c in &frame.console {
                    eprintln!("[console] {c}");
                }
            }
            let dl = frame.list;
            let r = match aeris_raster::rasterize(&dl, &fonts, None) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("error: {e:?}");
                    return ExitCode::from(3);
                }
            };
            if r.clipped {
                eprintln!("warning: output clipped to {} px height", r.pixmap.height());
            }
            match r.png().map(|png| std::fs::write(out, png)) {
                Ok(Ok(())) => {
                    eprintln!("wrote {}x{} {}", r.pixmap.width(), r.pixmap.height(), out);
                    ExitCode::SUCCESS
                }
                _ => {
                    eprintln!("error: cannot write output");
                    ExitCode::from(1)
                }
            }
        }
        _ => usage(),
    }
}
