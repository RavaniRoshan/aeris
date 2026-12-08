//! Standalone Aeris JavaScript shell (M3). Runs a local classic script with console.log output.
//!
//! aeris-js [--gc-stress] [--max-steps N] [--max-objects N] <file.js>
//! aeris-js --ast <file.js>
//! aeris-js --disasm <file.js>
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut limits = aeris_js::Limits::default();
    let mut file = None;
    let mut ast = false;
    let mut disasm = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--gc-stress" => limits.gc_interval = Some(7),
            "--ast" => ast = true,
            "--disasm" => disasm = true,
            "--max-steps" | "--max-objects" => {
                let Some(n) = args.get(i + 1).and_then(|v| v.parse::<u64>().ok()) else {
                    eprintln!("error: {} needs a number", args[i]);
                    return ExitCode::from(2);
                };
                if args[i] == "--max-steps" {
                    limits.max_steps = n;
                } else {
                    limits.max_heap_objects = n as usize;
                }
                i += 1;
            }
            f => file = Some(f.to_string()),
        }
        i += 1;
    }
    let Some(file) = file else {
        eprintln!(
            "usage: aeris-js [--gc-stress] [--max-steps N] [--max-objects N] [--ast] <file.js>"
        );
        return ExitCode::from(2);
    };
    let src = match std::fs::metadata(&file).and_then(|m| {
        if m.len() > 16 << 20 {
            Err(std::io::Error::other("file larger than 16 MB"))
        } else {
            std::fs::read_to_string(&file)
        }
    }) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read {file}: {e}");
            return ExitCode::from(1);
        }
    };
    if ast {
        return match aeris_js::parser::parse_script(&src) {
            Ok(p) => {
                println!("{}", aeris_js::ast::sexpr(&p));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e:?}");
                ExitCode::from(3)
            }
        };
    }
    if disasm {
        return match aeris_js::parser::parse_script(&src)
            .map_err(|e| format!("{e:?}"))
            .and_then(|p| aeris_js::compiler::compile_script(&p).map_err(|e| format!("{e:?}")))
        {
            Ok(code) => {
                aeris_js::compiler::disassemble(&code, &mut |l| println!("{l}"));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(3)
            }
        };
    }
    let r = aeris_js::run_script(&src, limits);
    for l in &r.output {
        println!("{l}");
    }
    let code = match &r.outcome {
        aeris_js::Outcome::Normal => 0,
        aeris_js::Outcome::Threw(e) => {
            eprintln!("Uncaught {e}");
            1
        }
        aeris_js::Outcome::SyntaxError(e) => {
            eprintln!("SyntaxError: {e}");
            3
        }
        aeris_js::Outcome::Unsupported(e) => {
            eprintln!("unsupported: {e}");
            4
        }
        aeris_js::Outcome::Terminated(e) => {
            eprintln!("terminated: {e}");
            5
        }
    };
    if std::env::var_os("AERIS_JS_STATS").is_some() {
        eprintln!(
            "gc: collections={} live={} peak={}",
            r.stats.collections, r.stats.live_objects, r.stats.peak_objects
        );
    }
    ExitCode::from(code)
}
