//! Test probe: enters the renderer sandbox, then attempts forbidden and allowed operations and
//! prints one `name=allowed|denied` line per attempt. Used by tests/adversarial.rs.
use std::io::Write;

fn attempt(name: &str, ok: bool) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{name}={}", if ok { "allowed" } else { "denied" });
    let _ = out.flush();
}

fn main() {
    let skip = std::env::args().any(|a| a == "--no-sandbox-for-control");
    if !skip {
        match aeris_sandbox::enter_renderer_sandbox() {
            Ok(r) => println!(
                "sandbox=ok namespaces={} seccomp={}",
                r.namespaces, r.seccomp
            ),
            Err(e) => {
                println!("sandbox=failed {e:?}");
                std::process::exit(2);
            }
        }
    }
    attempt("read_etc_passwd", std::fs::read("/etc/passwd").is_ok());
    attempt(
        "create_file",
        std::fs::write("/tmp/aeris-sandbox-probe-file", b"x").is_ok(),
    );
    attempt("list_dir", std::fs::read_dir("/").is_ok());
    attempt(
        "tcp_connect",
        std::net::TcpStream::connect("127.0.0.1:9").is_ok()
            || std::net::TcpListener::bind("127.0.0.1:0").is_ok(),
    );
    attempt(
        "udp_socket",
        std::net::UdpSocket::bind("127.0.0.1:0").is_ok(),
    );
    attempt(
        "unix_socket",
        std::os::unix::net::UnixStream::pair().is_ok(),
    );
    attempt(
        "spawn_process",
        std::process::Command::new("/bin/true").status().is_ok(),
    );
    attempt(
        "spawn_thread",
        std::thread::Builder::new()
            .spawn(|| 1)
            .map(|h| h.join().is_ok())
            .unwrap_or(false),
    );
    // Allowed operations must keep working.
    let v: Vec<u64> = (0..1_000_000).collect();
    attempt("allocate", v.iter().sum::<u64>() == 499_999_500_000);
    attempt("clock", std::time::Instant::now().elapsed().as_secs() < 10);
    let _ = std::fs::remove_file("/tmp/aeris-sandbox-probe-file");
    println!("done");
}
