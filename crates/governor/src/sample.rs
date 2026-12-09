//! Linux measurement: /proc/<pid>/smaps_rollup (Rss, Pss, Private_*, Shared_*), /proc/meminfo
//! (MemAvailable, MemTotal) and /proc/pressure/memory (PSI). Fields that cannot be read are
//! None and lower the sample's confidence. Other platforms return empty samples.
use crate::{ResourceSample, SystemSample};

fn kb_fields(text: &str, names: &[&str]) -> Vec<Option<u64>> {
    names
        .iter()
        .map(|n| {
            text.lines().find_map(|l| {
                let rest = l.strip_prefix(n)?.strip_prefix(':')?;
                let v: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
                Some(v * 1024)
            })
        })
        .collect()
}

/// Parse an smaps_rollup text into a sample (for tests and the sampler).
pub fn parse_smaps_rollup(text: &str, pid: u32, now: u64) -> ResourceSample {
    let f = kb_fields(
        text,
        &[
            "Rss",
            "Pss",
            "Private_Clean",
            "Private_Dirty",
            "Shared_Clean",
            "Shared_Dirty",
        ],
    );
    let private = match (f[2], f[3]) {
        (Some(a), Some(b)) => Some(a + b),
        _ => None,
    };
    let shared = match (f[4], f[5]) {
        (Some(a), Some(b)) => Some(a + b),
        _ => None,
    };
    let known = [f[0], f[1], private, shared]
        .iter()
        .filter(|x| x.is_some())
        .count();
    ResourceSample {
        monotonic_ms: now,
        process_id: pid,
        resident_bytes: f[0],
        pss_bytes: f[1],
        private_bytes: private,
        shared_bytes: shared,
        // GPU and JS bytes are not measured here.
        confidence: (known * 25) as u8,
        ..Default::default()
    }
}

pub fn process(pid: u32, now: u64) -> ResourceSample {
    match std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) {
        Ok(t) => parse_smaps_rollup(&t, pid, now),
        Err(_) => ResourceSample {
            monotonic_ms: now,
            process_id: pid,
            confidence: 0,
            ..Default::default()
        },
    }
}

pub fn parse_system(meminfo: &str, psi: Option<&str>, now: u64) -> SystemSample {
    let f = kb_fields(meminfo, &["MemAvailable", "MemTotal"]);
    let psi = psi.and_then(|p| {
        let line = p.lines().find(|l| l.starts_with("some"))?;
        let v = line
            .split_whitespace()
            .find_map(|w| w.strip_prefix("avg10="))?;
        v.parse::<f32>().ok()
    });
    SystemSample {
        monotonic_ms: now,
        available_bytes: f[0],
        total_bytes: f[1],
        psi_some_avg10: psi,
    }
}

pub fn system(now: u64) -> SystemSample {
    let mem = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let psi = std::fs::read_to_string("/proc/pressure/memory").ok();
    parse_system(&mem, psi.as_deref(), now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_files() {
        let s = parse_smaps_rollup(
            "55d0-7ffd ---p 00000000 00:00 0 [rollup]\nRss:  2048 kB\nPss:  1024 kB\nPrivate_Clean: 100 kB\nPrivate_Dirty: 400 kB\nShared_Clean: 1500 kB\nShared_Dirty: 48 kB\n",
            7,
            5,
        );
        assert_eq!(s.resident_bytes, Some(2048 * 1024));
        assert_eq!(s.private_bytes, Some(500 * 1024));
        assert_eq!(s.shared_bytes, Some(1548 * 1024));
        assert_eq!(s.gpu_bytes, None, "unmeasured fields stay None");
        assert_eq!(s.confidence, 100);
        let y = parse_system("MemTotal: 1000 kB\nMemAvailable: 250 kB\n", Some("some avg10=1.50 avg60=0.2 avg300=0 total=1\nfull avg10=0 avg60=0 avg300=0 total=0\n"), 9);
        assert_eq!(
            (y.available_bytes, y.total_bytes, y.psi_some_avg10),
            (Some(256000), Some(1024000), Some(1.5))
        );
        // Live system: own process readable.
        let me = process(std::process::id(), 0);
        assert!(me.private_bytes.is_some_and(|b| b > 0));
    }
}
