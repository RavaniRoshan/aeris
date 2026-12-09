//! WPT reftest runner (offline). Renders a test and its `<link rel=match|mismatch>` reference
//! in-process at 800x600 (the WPT reftest viewport), scripts disabled, and compares pixels
//! honoring `<meta name=fuzzy>`. Fonts: system fonts plus WPT's fonts/Ahem.ttf (test fixture).
//!
//! aeris-wpt-reftest --root third_party/wpt --dir css/CSS2 [--filter S] [--threads N]
//!                   [--out FILE] [--expect FILE] [--update]
use aeris_dom::{Document, NodeData, NodeId};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

thread_local! {
    static ROOT: std::cell::RefCell<PathBuf> = const { std::cell::RefCell::new(PathBuf::new()) };
}

const W: u32 = 800;
const H: u32 = 600;

struct Image {
    px: Vec<u8>,
    unsupported: Vec<String>,
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut es: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    es.sort();
    for p in es {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if p.is_dir() {
            if !matches!(
                name.as_str(),
                "support" | "reference" | "resources" | "tools"
            ) {
                collect(&p, out);
            }
            continue;
        }
        let ext = p.extension().map(|e| e.to_string_lossy().to_string());
        if !matches!(ext.as_deref(), Some("html" | "htm" | "xht" | "xhtml")) {
            continue;
        }
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        if stem.ends_with("-ref") || stem.contains("-ref-") || stem.ends_with("-notref") {
            continue;
        }
        out.push(p);
    }
}

fn is_xml(p: &Path) -> bool {
    matches!(
        p.extension()
            .map(|e| e.to_string_lossy().to_string())
            .as_deref(),
        Some("xht" | "xhtml" | "xml" | "svg")
    )
}

/// Charset from a WPT `<file>.headers` Content-Type line (the transport-layer charset).
fn header_charset(p: &Path) -> Option<String> {
    let mut h = p.as_os_str().to_owned();
    h.push(".headers");
    let text = std::fs::read_to_string(h).ok()?;
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if !k.trim().eq_ignore_ascii_case("content-type") {
            return None;
        }
        let lv = v.to_ascii_lowercase();
        let i = lv.find("charset=")?;
        Some(v[i + 8..].trim().trim_matches(['"', '\'', ';']).to_string())
    })
}

fn decode_document(p: &Path, bytes: &[u8]) -> Result<String, String> {
    use aeris_encoding::{Encoding, Label};
    let transport = header_charset(p);
    let enc = if is_xml(p) {
        match (
            aeris_encoding::bom(bytes),
            transport.as_deref().map(aeris_encoding::lookup),
            aeris_encoding::xml_declared(bytes),
        ) {
            (Some((e, _)), _, _) => e,
            (None, Some(Label::Supported(e)), _) => e,
            (None, Some(Label::Unsupported(n)), _) => {
                return Err(format!("unsupported encoding {n}"))
            }
            (None, _, Some(Label::Supported(e))) => e,
            (None, _, Some(Label::Unsupported(n))) => {
                return Err(format!("unsupported encoding {n}"))
            }
            _ => Encoding::Utf8,
        }
    } else {
        aeris_encoding::sniff_html(bytes, transport.as_deref())
            .map_err(|n| format!("unsupported encoding {n}"))?
    };
    Ok(aeris_encoding::decode(bytes, enc))
}

fn parse(p: &Path) -> Result<Document, String> {
    let bytes = std::fs::read(p).map_err(|e| format!("read: {e}"))?;
    let src = decode_document(p, &bytes)?;
    let r = if is_xml(p) {
        aeris_dom::parse_xml(&src, aeris_html::Limits::default())
    } else {
        aeris_dom::parse(&src, aeris_html::Limits::default())
    };
    r.map_err(|e| format!("parse: {e:?}"))
}

fn elements(doc: &Document, name: &str) -> Vec<NodeId> {
    doc.descendants(doc.root)
        .into_iter()
        .filter(|n| doc.name(*n) == Some(name))
        .collect()
}

/// (match?, reference path) pairs and the fuzzy allowance (max channel diff, max pixels).
fn reftest_meta(doc: &Document, test: &Path) -> (Vec<(bool, PathBuf)>, (u8, u64)) {
    let mut refs = vec![];
    for l in elements(doc, "link") {
        let rel = doc.attr(l, "rel").unwrap_or("").to_ascii_lowercase();
        let kind = rel.split_ascii_whitespace().find_map(|r| match r {
            "match" => Some(true),
            "mismatch" => Some(false),
            _ => None,
        });
        if let (Some(k), Some(h)) = (kind, doc.attr(l, "href")) {
            let h = h.split('#').next().unwrap_or("");
            let p = if let Some(abs) = h.strip_prefix('/') {
                // Root-relative: resolved against the WPT checkout root by the caller.
                PathBuf::from("/").join(abs)
            } else {
                test.parent().unwrap().join(h)
            };
            refs.push((k, p));
        }
    }
    let mut fuzzy = (0u8, 0u64);
    for m in elements(doc, "meta") {
        if doc.attr(m, "name") != Some("fuzzy") {
            continue;
        }
        let c = doc.attr(m, "content").unwrap_or("");
        // Optional "<ref url>:" prefix, then "maxDifference=a-b;totalPixels=c-d" or "a-b;c-d".
        let c = match c.rsplit_once(':') {
            Some((_, v)) if !v.contains('/') => v,
            _ => c,
        };
        let parts: Vec<&str> = c.split(';').collect();
        let upper = |s: &str| -> u64 {
            let v = s.split('=').next_back().unwrap_or("").trim();
            let v = v.split('-').next_back().unwrap_or("0");
            v.trim().parse().unwrap_or(0)
        };
        if parts.len() == 2 {
            fuzzy = (upper(parts[0]).min(255) as u8, upper(parts[1]));
        }
    }
    (refs, fuzzy)
}

/// Local-file resource loading for tests: URLs resolve against the test file (or the
/// stylesheet that references them); `/x` resolves against the WPT root. Never touches the
/// network; anything outside the WPT checkout is refused.
struct Local<'a> {
    root: &'a Path,
    doc: &'a Path,
    fonts: &'a aeris_text::SystemFonts,
}

impl Local<'_> {
    fn resolve_path(&self, base: Option<&str>, href: &str) -> Option<PathBuf> {
        let href = href.split(['?', '#']).next().unwrap_or("");
        if href.contains("://") || href.starts_with("data:") || href.is_empty() {
            return None;
        }
        let p = if let Some(abs) = href.strip_prefix('/') {
            self.root.join(abs)
        } else {
            let dir = match base {
                Some(b) => Path::new(b).parent()?.to_path_buf(),
                None => self.doc.parent()?.to_path_buf(),
            };
            dir.join(href)
        };
        let canon = p.canonicalize().ok()?;
        let root = self.root.canonicalize().ok()?;
        canon.starts_with(&root).then_some(canon)
    }
}

impl aeris_style::StyleLoader for Local<'_> {
    fn load(&self, base: Option<&str>, href: &str) -> Option<(String, String)> {
        let p = self.resolve_path(base, href)?;
        let text = aeris_encoding::decode_css(&std::fs::read(&p).ok()?, None);
        Some((text, p.to_string_lossy().to_string()))
    }
    fn resolve(&self, base: Option<&str>, href: &str) -> String {
        self.resolve_path(base, href)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| href.to_string())
    }
    fn font_ratios(&self, families: &[String], weight: u16, italic: bool) -> Option<(f32, f32)> {
        self.fonts.font_ratios(families, weight, italic)
    }
}

impl aeris_layout::ImageSource for Local<'_> {
    fn image(&self, src: &str) -> Option<aeris_layout::DecodedImage> {
        let p = if Path::new(src).is_absolute() && Path::new(src).exists() {
            PathBuf::from(src)
        } else {
            self.resolve_path(None, src)?
        };
        let bytes = std::fs::read(p).ok()?;
        let img = aeris_image::decode(&bytes).ok()?;
        Some(aeris_layout::DecodedImage {
            width: img.width,
            height: img.height,
            rgba: std::rc::Rc::new(img.rgba),
        })
    }
}

fn render(p: &Path, fonts: &aeris_text::SystemFonts) -> Result<Image, String> {
    let doc = parse(p)?;
    let ctx = aeris_style::Context {
        viewport_w: W as f32,
        viewport_h: H as f32,
        scripting: false,
    };
    let root = ROOT.with(|r| r.borrow().clone());
    let local = Local {
        root: &root,
        doc: p,
        fonts,
    };
    let styles = aeris_style::compute_with(&doc, ctx, &local);
    let lay = aeris_layout::layout_with(&doc, &styles, fonts, ctx, &local);
    let dl = aeris_layout::display_list(&lay);
    let r = aeris_raster::rasterize(&dl, fonts, Some(H)).map_err(|e| format!("raster: {e:?}"))?;
    if let Some(dir) = std::env::var_os("AERIS_WPT_PNG") {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if let Ok(png) = r.png() {
            let _ = std::fs::write(Path::new(&dir).join(format!("{name}.png")), png);
        }
        let _ = std::fs::write(
            Path::new(&dir).join(format!("{name}.layout.txt")),
            lay.dump(),
        );
    }
    let bg = dl.background;
    let mut px = vec![0u8; (W * H * 4) as usize];
    for c in px.chunks_mut(4) {
        c.copy_from_slice(&[bg.0, bg.1, bg.2, 255]);
    }
    let pm = &r.pixmap;
    let (pw, ph) = (pm.width().min(W), pm.height().min(H));
    let data = pm.data();
    for y in 0..ph {
        for x in 0..pw {
            let s = ((y * pm.width() + x) * 4) as usize;
            let d = ((y * W + x) * 4) as usize;
            px[d..d + 4].copy_from_slice(&data[s..s + 4]);
        }
    }
    let mut unsupported = styles.unsupported.clone();
    unsupported.extend(lay.unsupported.iter().cloned());
    Ok(Image { px, unsupported })
}

/// (max channel difference, differing pixel count)
fn diff(a: &[u8], b: &[u8]) -> (u8, u64) {
    let mut max = 0u8;
    let mut n = 0u64;
    for (x, y) in a.chunks(4).zip(b.chunks(4)) {
        let d = x
            .iter()
            .zip(y.iter())
            .take(3)
            .map(|(p, q)| p.abs_diff(*q))
            .max()
            .unwrap_or(0);
        if d > 0 {
            n += 1;
            max = max.max(d);
        }
    }
    (max, n)
}

struct Outcome {
    id: String,
    status: &'static str,
    detail: String,
}

fn run_one(
    root: &Path,
    test: &Path,
    fonts: &aeris_text::SystemFonts,
    cache: &mut HashMap<PathBuf, Result<std::rc::Rc<Image>, String>>,
) -> Option<Outcome> {
    let id = test
        .strip_prefix(root)
        .unwrap_or(test)
        .to_string_lossy()
        .to_string();
    let doc = match parse(test) {
        Ok(d) => d,
        Err(e) => {
            return Some(Outcome {
                id,
                status: "ERROR",
                detail: e,
            })
        }
    };
    let (refs, (fuzz_diff, fuzz_px)) = reftest_meta(&doc, test);
    if refs.is_empty() {
        return None;
    }
    let needs_script = !elements(&doc, "script").is_empty();
    let mut get = |p: &Path| -> Result<std::rc::Rc<Image>, String> {
        if let Some(v) = cache.get(p) {
            return v.clone();
        }
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| render(p, fonts)))
            .unwrap_or_else(|_| Err("CRASH: panic during rendering".into()))
            .map(std::rc::Rc::new);
        cache.insert(p.to_path_buf(), r.clone());
        r
    };
    let t = match get(test) {
        Ok(t) => t,
        Err(e) => {
            let status = if e.starts_with("CRASH") {
                "CRASH"
            } else {
                "ERROR"
            };
            return Some(Outcome {
                id,
                status,
                detail: e,
            });
        }
    };
    for (is_match, rp) in refs {
        let rp = if rp.starts_with("/") {
            root.join(rp.strip_prefix("/").unwrap())
        } else {
            rp
        };
        let r = match get(&rp) {
            Ok(r) => r,
            Err(e) => {
                let status = if e.starts_with("CRASH") {
                    "CRASH"
                } else {
                    "ERROR"
                };
                return Some(Outcome {
                    id,
                    status,
                    detail: format!("reference {}: {e}", rp.display()),
                });
            }
        };
        let (d, n) = diff(&t.px, &r.px);
        let equal = n == 0 || (d <= fuzz_diff && n <= fuzz_px);
        if equal != is_match {
            let mut u = t.unsupported.clone();
            for x in &r.unsupported {
                if !u.contains(x) {
                    u.push(x.clone());
                }
            }
            let mut detail = if is_match {
                format!("{n} pixels differ (max channel diff {d})")
            } else {
                "rendered identically to a mismatch reference".into()
            };
            if needs_script {
                detail.push_str("; test contains scripts (not run)");
            }
            if !u.is_empty() {
                detail.push_str(&format!("; unsupported: {}", u.join(", ")));
            }
            return Some(Outcome {
                id,
                status: "FAIL",
                detail,
            });
        }
    }
    Some(Outcome {
        id,
        status: "PASS",
        detail: String::new(),
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let root = PathBuf::from(get("--root").unwrap_or_else(|| "third_party/wpt".into()));
    let dir = get("--dir").unwrap_or_else(|| "css/CSS2".into());
    let filter = get("--filter").unwrap_or_default();
    let threads: usize = get("--threads").and_then(|t| t.parse().ok()).unwrap_or(8);
    let out_path = get("--out");
    let expect = get("--expect");
    let update = args.iter().any(|a| a == "--update");
    let ahem = root.join("fonts/Ahem.ttf");
    if !ahem.exists() {
        eprintln!("error: {} missing (WPT fonts checkout)", ahem.display());
        std::process::exit(2);
    }
    let mut files = vec![];
    collect(&root.join(&dir), &mut files);
    files.retain(|f| f.to_string_lossy().contains(&filter));
    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..threads {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(s, || {
                    ROOT.with(|r| *r.borrow_mut() = root.clone());
                    let fonts = aeris_text::SystemFonts::load_with(std::slice::from_ref(&ahem))
                        .expect("fonts");
                    let mut cache = HashMap::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= files.len() {
                            break;
                        }
                        if let Some(r) = run_one(&root, &files[i], &fonts, &mut cache) {
                            results.lock().unwrap().push(r);
                        }
                        if cache.len() > 200 {
                            cache.clear();
                        }
                    }
                })
                .unwrap();
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.id.cmp(&b.id));
    let mut by_area: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut totals: BTreeMap<&str, usize> = BTreeMap::new();
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for r in &results {
        let parts: Vec<&str> = r.id.split('/').collect();
        let area = parts[..(parts.len() - 1).clamp(1, 3)].join("/");
        *by_area
            .entry(area)
            .or_default()
            .entry(r.status)
            .or_default() += 1;
        *totals.entry(r.status).or_default() += 1;
        if let Some(u) = r.detail.split("unsupported: ").nth(1) {
            for x in u.split(", ") {
                *reasons.entry(x.to_string()).or_default() += 1;
            }
        }
    }
    let fmt = |m: &BTreeMap<&str, usize>| {
        ["PASS", "FAIL", "ERROR", "CRASH"]
            .iter()
            .map(|k| format!("{k} {}", m.get(k).copied().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "wpt reftests {dir} ({} candidate files, {} reftests): {}",
        files.len(),
        results.len(),
        fmt(&totals)
    );
    for (a, m) in &by_area {
        println!("  {a:40} {}", fmt(m));
    }
    let mut rs: Vec<_> = reasons.into_iter().collect();
    rs.sort_by_key(|r| std::cmp::Reverse(r.1));
    println!("top unsupported constructs in failing tests:");
    for (k, v) in rs.iter().take(30) {
        println!("  {v:6} {k}");
    }
    let body: String = results
        .iter()
        .map(|r| {
            format!(
                "{} {}{}\n",
                r.status,
                r.id,
                if r.detail.is_empty() {
                    String::new()
                } else {
                    format!(" :: {}", r.detail)
                }
            )
        })
        .collect();
    if let Some(p) = out_path {
        std::fs::write(p, &body).unwrap();
    }
    if let Some(e) = expect {
        if update {
            let s: String = results
                .iter()
                .filter(|r| r.status == "PASS")
                .map(|r| format!("PASS {}\n", r.id))
                .collect();
            std::fs::write(&e, format!("# {}\n{s}", fmt(&totals))).unwrap();
            return;
        }
        let old: Vec<String> = std::fs::read_to_string(&e)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.strip_prefix("PASS ").map(String::from))
            .collect();
        let cur: HashMap<&str, &str> = results.iter().map(|r| (r.id.as_str(), r.status)).collect();
        let mut regress = 0;
        for k in &old {
            if cur.get(k.as_str()).is_some_and(|s| *s != "PASS") {
                regress += 1;
                if regress <= 30 {
                    println!("REGRESSION {k}");
                }
            }
        }
        let improve = results
            .iter()
            .filter(|r| r.status == "PASS" && !old.contains(&r.id))
            .count();
        println!("vs expectations: {regress} regressions, {improve} improvements");
        if regress > 0 {
            std::process::exit(1);
        }
    }
    let _ = NodeData::Document;
}
