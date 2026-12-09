//! Test262 runner for the Aeris JS engine, following test262 INTERPRETING.md:
//! fresh realm per test, strict/non-strict variants, harness includes, negative expectations.
//!
//! aeris-test262 --root third_party/test262 [--filter SUBSTR] [--threads N] [--out FILE]
//!               [--expect FILE] [--update]
//!
//! Status: PASS, FAIL, UNSUPPORTED (engine reported an unimplemented feature, or the test needs
//! modules/async), TIMEOUT (budget), CRASH (engine panic - always a bug).
use aeris_js::vm::{Abrupt, Kind, Value, Vm};
use aeris_js::{run_script_with, Limits, Outcome};

/// Host-defined globals required by the Test262 harness (INTERPRETING.md): `print` and a
/// partial `$262` (global, gc, evalScript). Unsupported host hooks are excluded per test.
fn install_host(vm: &mut Vm) {
    let g = vm.global;
    vm.define_native(
        g,
        "print",
        |vm, _, a| {
            let mut parts = vec![];
            for v in a {
                let s = vm.to_string(v)?;
                parts.push(String::from_utf16_lossy(&s));
            }
            vm.output.push(parts.join(" "));
            Ok(Value::Undefined)
        },
        1,
    );
    let o = vm.new_object();
    vm.heap.get_mut(o).props.set(
        aeris_js::vm::key("global"),
        Value::Obj(g),
        aeris_js::vm::HIDDEN,
    );
    vm.define_native(
        o,
        "gc",
        |vm, _, _| {
            vm.collect_garbage();
            Ok(Value::Undefined)
        },
        0,
    );
    vm.define_native(
        o,
        "evalScript",
        |vm, _, a| {
            let src = match a.first() {
                Some(v) => String::from_utf16_lossy(&vm.to_string(v)?),
                None => String::new(),
            };
            match aeris_js::compile(&src) {
                Ok(code) => vm.run_script(code),
                Err(Outcome::SyntaxError(m)) => Err(vm.error("SyntaxError", m)),
                Err(o) => Err(Abrupt::Terminate(format!("evalScript: {o:?}"))),
            }
        },
        1,
    );
    vm.define_native(
        o,
        "detachArrayBuffer",
        |vm, _, a| {
            aeris_js::builtins_typed::detach(vm, &a.first().cloned().unwrap_or(Value::Undefined))?;
            Ok(Value::Null)
        },
        1,
    );
    let _ = Kind::Ordinary;
    vm.heap.get_mut(g).props.set(
        aeris_js::vm::key("$262"),
        Value::Obj(o),
        aeris_js::vm::HIDDEN,
    );
}
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Default, Debug)]
struct Meta {
    flags: Vec<String>,
    includes: Vec<String>,
    features: Vec<String>,
    negative_phase: Option<String>,
    negative_type: Option<String>,
}

fn parse_list(v: &str) -> Vec<String> {
    v.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_meta(src: &str) -> Meta {
    let mut m = Meta::default();
    let Some(a) = src.find("/*---") else { return m };
    let Some(b) = src[a..].find("---*/") else {
        return m;
    };
    let yaml = &src[a + 5..a + b];
    let mut key = String::new();
    for line in yaml.lines() {
        let t = line.trim_end();
        if t.trim().is_empty() {
            continue;
        }
        let indented = t.starts_with(' ') || t.starts_with('\t');
        let tt = t.trim();
        if !indented {
            if let Some((k, v)) = tt.split_once(':') {
                key = k.trim().to_string();
                let v = v.trim();
                match key.as_str() {
                    "flags" => m.flags = parse_list(v),
                    "includes" => m.includes = parse_list(v),
                    "features" => m.features = parse_list(v),
                    _ => {}
                }
            }
            continue;
        }
        if let Some(item) = tt.strip_prefix("- ") {
            match key.as_str() {
                "flags" => m.flags.push(item.trim().into()),
                "includes" => m.includes.push(item.trim().into()),
                "features" => m.features.push(item.trim().into()),
                _ => {}
            }
        } else if key == "negative" {
            if let Some((k, v)) = tt.split_once(':') {
                match k.trim() {
                    "phase" => m.negative_phase = Some(v.trim().into()),
                    "type" => m.negative_type = Some(v.trim().into()),
                    _ => {}
                }
            }
        }
    }
    m
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.map(|e| e.unwrap().path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|e| e == "js")
            && !p.to_string_lossy().contains("_FIXTURE")
        {
            out.push(p);
        }
    }
}

struct Result1 {
    id: String,
    status: &'static str,
    detail: String,
}

fn run_one(root: &Path, harness: &HashMap<String, String>, path: &Path) -> Vec<Result1> {
    let rel = path
        .strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .to_string();
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(_) => {
            return vec![Result1 {
                id: rel,
                status: "FAIL",
                detail: "unreadable".into(),
            }]
        }
    };
    let meta = parse_meta(&src);
    let has = |f: &str| meta.flags.iter().any(|x| x == f);
    for (needle, why) in [
        ("$262.createRealm", "cross-realm ($262.createRealm)"),
        ("$262.agent", "agents ($262.agent)"),
        ("$262.IsHTMLDDA", "IsHTMLDDA"),
        ("$262.AbstractModuleSource", "module source"),
    ] {
        if src.contains(needle) {
            return vec![Result1 {
                id: rel,
                status: "UNSUPPORTED",
                detail: why.into(),
            }];
        }
    }
    let is_async = has("async");
    let mut prelude = String::new();
    if !has("raw") {
        let base: &[&str] = if is_async {
            &["assert.js", "sta.js", "doneprintHandle.js"]
        } else {
            &["assert.js", "sta.js"]
        };
        for inc in base
            .iter()
            .map(|s| s.to_string())
            .chain(meta.includes.iter().cloned())
        {
            match harness.get(&inc) {
                Some(h) => {
                    prelude.push_str(h);
                    prelude.push('\n');
                }
                None => {
                    return vec![Result1 {
                        id: rel,
                        status: "FAIL",
                        detail: format!("missing include {inc}"),
                    }]
                }
            }
        }
    }
    let module = has("module");
    let variants: Vec<bool> = if module {
        vec![true]
    } else if has("raw") || has("noStrict") {
        vec![false]
    } else if has("onlyStrict") {
        vec![true]
    } else {
        vec![false, true]
    };
    let mut out = vec![];
    for strict in variants {
        let code = if strict {
            format!("'use strict';\n{prelude}{src}")
        } else {
            format!("{prelude}{src}")
        };
        let limits = Limits {
            max_steps: 200_000_000,
            max_duration: Some(std::time::Duration::from_secs(10)),
            max_heap_objects: 2_000_000,
            // 64 Mi code units: keeps amortized string growth (capacity doubling) well below
            // the per-thread memory budget when 14 workers run under one `ulimit -v`.
            max_string_len: 1 << 26,
            ..Limits::default()
        };
        let r = if module {
            let url = path
                .canonicalize()
                .unwrap_or(path.to_path_buf())
                .to_string_lossy()
                .to_string();
            std::panic::catch_unwind(|| {
                aeris_js::run_module_with(
                    &prelude,
                    &url,
                    &src,
                    limits,
                    &install_host,
                    Box::new(FileModules),
                )
            })
        } else {
            let url = path
                .canonicalize()
                .unwrap_or(path.to_path_buf())
                .to_string_lossy()
                .to_string();
            // Classic scripts may use import(): give them the file loader too.
            let setup = |vm: &mut aeris_js::vm::Vm| {
                install_host(vm);
                vm.module_host = Some(Box::new(FileModules));
                vm.module_base = url.clone();
            };
            std::panic::catch_unwind(|| run_script_with(&code, limits, &setup))
        };
        let id = format!(
            "{rel} [{}]",
            if module {
                "module"
            } else if strict {
                "strict"
            } else {
                "sloppy"
            }
        );
        let (status, detail) = match r {
            Err(p) => {
                let msg = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                ("CRASH", msg)
            }
            Ok(r) => match (&meta.negative_phase, r.outcome) {
                (_, Outcome::Unsupported(u)) => ("UNSUPPORTED", u),
                (_, Outcome::Terminated(t)) if t.starts_with("execution budget") => ("TIMEOUT", t),
                (Some(p), Outcome::SyntaxError(e)) if p == "parse" || p == "early" => {
                    if meta.negative_type.as_deref() == Some("SyntaxError") {
                        ("PASS", String::new())
                    } else {
                        (
                            "FAIL",
                            format!(
                                "expected {:?} at parse, got SyntaxError: {e}",
                                meta.negative_type
                            ),
                        )
                    }
                }
                (Some(p), o) if p == "parse" || p == "early" => (
                    "FAIL",
                    format!("expected early {:?}, got {o:?}", meta.negative_type),
                ),
                (Some(p), Outcome::Threw(e)) if p == "runtime" || p == "resolution" => {
                    let want = meta.negative_type.clone().unwrap_or_default();
                    if e == want || e.starts_with(&format!("{want}:")) {
                        ("PASS", String::new())
                    } else {
                        ("FAIL", format!("expected {want}, got {e}"))
                    }
                }
                (Some(_), o) => (
                    "FAIL",
                    format!("expected {:?}, got {o:?}", meta.negative_type),
                ),
                (None, Outcome::Normal) if is_async => {
                    if r.output.iter().any(|l| l == "Test262:AsyncTestComplete") {
                        ("PASS", String::new())
                    } else if let Some(f) = r
                        .output
                        .iter()
                        .find(|l| l.starts_with("Test262:AsyncTestFailure"))
                    {
                        ("FAIL", f.clone())
                    } else {
                        ("FAIL", "async test did not signal completion".into())
                    }
                }
                (None, Outcome::Normal) => ("PASS", String::new()),
                (None, o) => ("FAIL", format!("{o:?}")),
            },
        };
        out.push(Result1 {
            id,
            status,
            detail: detail.chars().take(200).collect(),
        });
    }
    out
}

/// Module loading for Test262: specifiers resolve relative to the importing file's directory.
struct FileModules;
impl aeris_js::modules::ModuleHost for FileModules {
    fn resolve(&mut self, referrer: &str, specifier: &str) -> Result<String, String> {
        let base = std::path::Path::new(referrer)
            .parent()
            .ok_or("no base directory")?;
        let p = base.join(specifier);
        let c = p
            .canonicalize()
            .map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(c.to_string_lossy().to_string())
    }
    fn load(&mut self, url: &str) -> Result<String, String> {
        std::fs::read_to_string(url).map_err(|e| e.to_string())
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let root = PathBuf::from(get("--root").unwrap_or_else(|| "third_party/test262".into()));
    let filter = get("--filter").unwrap_or_default();
    let threads: usize = get("--threads").and_then(|t| t.parse().ok()).unwrap_or(8);
    let out_path = get("--out");
    let expect = get("--expect");
    let update = args.iter().any(|a| a == "--update");

    let mut harness = HashMap::new();
    let mut hfiles = vec![];
    collect(&root.join("harness"), &mut hfiles);
    for f in hfiles {
        let name = f
            .strip_prefix(root.join("harness"))
            .unwrap()
            .to_string_lossy()
            .to_string();
        harness.insert(name, std::fs::read_to_string(&f).unwrap());
    }
    let mut files = vec![];
    collect(&root.join("test"), &mut files);
    files.retain(|f| f.to_string_lossy().contains(&filter));
    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..threads {
            std::thread::Builder::new()
                .stack_size(256 << 20)
                .spawn_scoped(s, || loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= files.len() {
                        break;
                    }
                    let r = run_one(&root, &harness, &files[i]);
                    results.lock().unwrap().extend(r);
                })
                .unwrap();
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.id.cmp(&b.id));
    // Summary by top-level area (test/<a>/<b>).
    let mut by_area: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut totals: BTreeMap<&str, usize> = BTreeMap::new();
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for r in &results {
        let parts: Vec<&str> = r.id.split(' ').next().unwrap().split('/').collect();
        let depth = if parts.len() > 3 { 3 } else { 2 };
        let area = parts
            .iter()
            .skip(1)
            .take(depth - 1)
            .cloned()
            .collect::<Vec<_>>()
            .join("/");
        *by_area
            .entry(area)
            .or_default()
            .entry(r.status)
            .or_default() += 1;
        *totals.entry(r.status).or_default() += 1;
        if r.status == "UNSUPPORTED" {
            *reasons.entry(r.detail.clone()).or_default() += 1;
        }
    }
    let total = results.len();
    let fmt = |m: &BTreeMap<&str, usize>| {
        ["PASS", "FAIL", "UNSUPPORTED", "TIMEOUT", "CRASH"]
            .iter()
            .map(|k| format!("{k} {}", m.get(k).copied().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "test262 ({} files, {total} runs): {}",
        files.len(),
        fmt(&totals)
    );
    for (a, m) in &by_area {
        println!("  {a:40} {}", fmt(m));
    }
    let mut rs: Vec<_> = reasons.into_iter().collect();
    rs.sort_by_key(|r| std::cmp::Reverse(r.1));
    println!("top unsupported reasons:");
    for (k, v) in rs.iter().take(25) {
        println!("  {v:6} {k}");
    }
    let body: String = results
        .iter()
        .map(|r| {
            format!(
                "{} {}{}\n",
                r.status,
                r.id,
                if r.detail.is_empty() || r.status == "PASS" {
                    String::new()
                } else {
                    format!(" :: {}", r.detail.replace('\n', " "))
                }
            )
        })
        .collect();
    if let Some(p) = out_path {
        std::fs::write(p, &body).unwrap();
    }
    if let Some(e) = expect {
        let current: BTreeMap<String, String> = results
            .iter()
            .map(|r| (r.id.clone(), r.status.to_string()))
            .collect();
        // The expectations file lists passing runs only; anything listed must keep passing.
        if update {
            let s: String = current
                .iter()
                .filter(|(_, v)| *v == "PASS")
                .map(|(k, _)| format!("PASS {k}\n"))
                .collect();
            std::fs::write(&e, format!("# {}\n{s}", fmt(&totals))).unwrap();
            return;
        }
        let old: BTreeMap<String, String> = std::fs::read_to_string(&e)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                l.split_once(' ')
                    .map(|(a, b)| (b.to_string(), a.to_string()))
            })
            .collect();
        let mut regress = 0;
        let mut improve = 0;
        for (k, v) in &current {
            match (old.get(k).map(String::as_str), v.as_str()) {
                (Some("PASS"), s) if s != "PASS" => {
                    regress += 1;
                    if regress <= 30 {
                        println!("REGRESSION {k}: {s}");
                    }
                }
                (None, "PASS") => improve += 1,
                _ => {}
            }
        }
        println!("vs expectations: {regress} regressions, {improve} improvements");
        if regress > 0 {
            std::process::exit(1);
        }
    }
    if totals.get("CRASH").copied().unwrap_or(0) > 0 {
        std::process::exit(2);
    }
}
