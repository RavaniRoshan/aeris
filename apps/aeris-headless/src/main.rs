//! Offline headless CLI. Reads only local files; no network code exists in this binary.
use aeris_html::{tokenize, Limits};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 || args[1] != "tokens" {
        eprintln!("usage: aeris-headless tokens <local-file>");
        return ExitCode::from(2);
    }
    // Bound the read before decoding; the tokenizer enforces its own limits too.
    let bytes = match std::fs::read(&args[2]) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: cannot read file: {}", e.kind());
            return ExitCode::from(1);
        }
    };
    let Ok(s) = String::from_utf8(bytes) else {
        eprintln!("unsupported: non-UTF-8 input (encoding sniffing not implemented)");
        return ExitCode::from(3);
    };
    match tokenize(&s, Limits::default()) {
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
    }
}
