//! Adversarial sandbox tests (ADR 0005). A control run without the sandbox shows the probe's
//! attempts are real (they succeed unsandboxed), so "denied" results are meaningful.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::collections::HashMap;
use std::process::Command;

fn probe(args: &[&str]) -> (HashMap<String, String>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_aeris-sandbox-probe"))
        .args(args)
        .output()
        .expect("run probe");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let map = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    (map, text)
}

#[test]
fn control_run_shows_attempts_are_real() {
    let (m, text) = probe(&["--no-sandbox-for-control"]);
    for k in [
        "read_etc_passwd",
        "create_file",
        "list_dir",
        "udp_socket",
        "unix_socket",
        "spawn_process",
        "spawn_thread",
        "allocate",
        "clock",
    ] {
        assert_eq!(
            m.get(k).map(String::as_str),
            Some("allowed"),
            "control {k}: {text}"
        );
    }
}

#[test]
fn sandbox_denies_filesystem_network_and_process_creation() {
    let (m, text) = probe(&[]);
    assert!(text.starts_with("sandbox=ok"), "{text}");
    assert!(text.contains("seccomp=true"), "{text}");
    for k in [
        "read_etc_passwd",
        "create_file",
        "list_dir",
        "tcp_connect",
        "udp_socket",
        "unix_socket",
        "spawn_process",
        "spawn_thread",
    ] {
        assert_eq!(
            m.get(k).map(String::as_str),
            Some("denied"),
            "{k} must be denied: {text}"
        );
    }
    for k in ["allocate", "clock"] {
        assert_eq!(
            m.get(k).map(String::as_str),
            Some("allowed"),
            "{k} must still work: {text}"
        );
    }
    assert!(text.trim_end().ends_with("done"), "{text}");
}
