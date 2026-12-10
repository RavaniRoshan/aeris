//! Resource governor (plan.md section 9): samples, pressure levels with hysteresis, tab
//! lifecycle `Active -> Warm -> Frozen -> Hibernated`, and a deterministic policy.
//!
//! Records follow the section 9.3 contract; missing measurements are `None`, never zero.
//! The policy is a pure function of recorded inputs (`decide`), so simulated-time tests
//! reproduce decisions exactly. Destructive actions are re-validated by the caller against
//! the tab's current document epoch and protection flags before execution.
#![forbid(unsafe_code)]

pub mod sample;

/// One measurement of a process (section 9.3 ResourceSample).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResourceSample {
    pub monotonic_ms: u64,
    pub process_id: u32,
    pub document_epoch: Option<u32>,
    /// Private (unshared) bytes: Private_Clean + Private_Dirty (Linux smaps_rollup).
    pub private_bytes: Option<u64>,
    pub resident_bytes: Option<u64>,
    /// Proportional set size (shared pages divided among sharers).
    pub pss_bytes: Option<u64>,
    pub shared_bytes: Option<u64>,
    pub js_live_bytes: Option<u64>,
    /// JS heap objects (the engine counts objects, not bytes).
    pub js_live_objects: Option<u64>,
    pub gpu_bytes: Option<u64>,
    /// 0..=100: how complete and trustworthy the sample is.
    pub confidence: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PressureLevel {
    Normal,
    Moderate,
    High,
    Critical,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PressureState {
    pub level: PressureLevel,
    pub source: &'static str,
    pub sampled_at: u64,
}

/// System memory reading (Linux: /proc/meminfo MemAvailable/MemTotal, PSI some avg10).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SystemSample {
    pub monotonic_ms: u64,
    pub available_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    /// /proc/pressure/memory `some avg10` (percent of time stalled).
    pub psi_some_avg10: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Active,
    Warm,
    Frozen,
    Hibernated,
}

/// Section 9.3 TabEligibility.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TabEligibility {
    pub reasons: Vec<&'static str>,
    pub protected: bool,
    pub last_interaction: u64,
    pub media_active: bool,
    pub pending_download: bool,
    pub unknown_state: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TabState {
    pub id: u64,
    pub foreground: bool,
    pub lifecycle: Lifecycle,
    pub document_epoch: u32,
    /// The user edited form controls (unsaved data).
    pub edited_forms: bool,
    pub pinned: bool,
    pub media_active: bool,
    pub pending_download: bool,
    /// The renderer could not report its state (crashed, unresponsive).
    pub unknown_state: bool,
    pub last_interaction_ms: u64,
    pub private_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Background and idle: mark Warm (no resource change).
    MarkWarm,
    /// Stop CPU work; memory is retained.
    Freeze,
    /// Destroy the renderer; keep URL, history and scroll position.
    Hibernate,
    /// Drop reconstructible caches (decoded images, raster surfaces).
    TrimCaches,
    /// Ask the user about foreground growth (no automatic action).
    NotifyUser,
}

/// Section 9.3 PolicyDecision.
#[derive(Debug, Clone, PartialEq)]
pub struct PolicyDecision {
    pub id: u64,
    pub action: Action,
    pub target: u64,
    pub expected_reclaim_range: Option<(u64, u64)>,
    pub reason: String,
    pub requires_consent: bool,
    pub expires_at: u64,
    /// The epoch the decision was made against (re-validated before execution).
    pub document_epoch: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterventionStatus {
    Applied,
    /// Re-validation failed (epoch changed, tab became protected or foreground).
    Skipped,
    Failed,
}

/// Section 9.3 InterventionResult.
#[derive(Debug, Clone, PartialEq)]
pub struct InterventionResult {
    pub id: u64,
    pub status: InterventionStatus,
    pub observed_delta: Option<i64>,
    pub latency_ms: u64,
    pub restore_outcome: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Background tabs idle this long become Warm.
    pub warm_after_ms: u64,
    /// Warm tabs idle this long may be frozen under moderate pressure.
    pub freeze_after_ms: u64,
    /// Frozen or warm tabs idle this long may be hibernated under high pressure.
    pub hibernate_after_ms: u64,
    /// Available-memory fraction thresholds (enter) for moderate/high/critical.
    pub enter: [f64; 3],
    /// Hysteresis: a level is left only when the fraction exceeds enter + this margin.
    pub hysteresis: f64,
    /// PSI some avg10 (%) thresholds for moderate/high/critical.
    pub psi: [f32; 3],
    /// Minimum time between destructive decisions.
    pub cooldown_ms: u64,
    /// EWMA smoothing factor for available memory (0..1, weight of the newest sample).
    pub alpha: f64,
    /// Foreground private memory above which the user is notified (soft budget).
    pub foreground_soft_budget: u64,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            warm_after_ms: 60_000,
            freeze_after_ms: 5 * 60_000,
            hibernate_after_ms: 15 * 60_000,
            enter: [0.20, 0.10, 0.05],
            hysteresis: 0.05,
            psi: [10.0, 25.0, 50.0],
            cooldown_ms: 30_000,
            alpha: 0.3,
            foreground_soft_budget: 2 << 30,
        }
    }
}

/// Smoothed pressure tracking with hysteresis.
#[derive(Debug, Clone)]
pub struct Pressure {
    smoothed_fraction: Option<f64>,
    pub state: PressureState,
}

impl Default for Pressure {
    fn default() -> Self {
        Pressure {
            smoothed_fraction: None,
            state: PressureState {
                level: PressureLevel::Normal,
                source: "initial",
                sampled_at: 0,
            },
        }
    }
}

impl Pressure {
    /// Feed a system sample; returns the (possibly unchanged) pressure state.
    pub fn update(&mut self, s: &SystemSample, cfg: &Config) -> &PressureState {
        let frac = match (s.available_bytes, s.total_bytes) {
            (Some(a), Some(t)) if t > 0 => Some(a as f64 / t as f64),
            _ => None,
        };
        if let Some(f) = frac {
            self.smoothed_fraction = Some(match self.smoothed_fraction {
                None => f,
                Some(p) => p + cfg.alpha * (f - p),
            });
        }
        let cur = self.state.level;
        let from_mem = self.smoothed_fraction.map(|f| {
            let level_for = |f: f64, margin: f64| {
                if f < cfg.enter[2] + margin {
                    PressureLevel::Critical
                } else if f < cfg.enter[1] + margin {
                    PressureLevel::High
                } else if f < cfg.enter[0] + margin {
                    PressureLevel::Moderate
                } else {
                    PressureLevel::Normal
                }
            };
            let entering = level_for(f, 0.0);
            if entering >= cur {
                entering
            } else {
                // Leave a level only past the hysteresis margin.
                level_for(f, cfg.hysteresis).min(cur)
            }
        });
        let from_psi = s.psi_some_avg10.map(|p| {
            if p >= cfg.psi[2] {
                PressureLevel::Critical
            } else if p >= cfg.psi[1] {
                PressureLevel::High
            } else if p >= cfg.psi[0] {
                PressureLevel::Moderate
            } else {
                PressureLevel::Normal
            }
        });
        let (level, source) = match (from_mem, from_psi) {
            (Some(m), Some(p)) if p > m => (p, "psi"),
            (Some(m), _) => (m, "meminfo"),
            (None, Some(p)) => (p, "psi"),
            (None, None) => (cur, "no data"),
        };
        self.state = PressureState {
            level,
            source,
            sampled_at: s.monotonic_ms,
        };
        &self.state
    }
}

/// Eligibility for automatic lifecycle actions (unknown state is never eligible).
pub fn eligibility(t: &TabState) -> TabEligibility {
    let mut reasons = vec![];
    if t.foreground {
        reasons.push("foreground");
    }
    if t.edited_forms {
        reasons.push("unsaved form input");
    }
    if t.pinned {
        reasons.push("pinned");
    }
    if t.media_active {
        reasons.push("media active");
    }
    if t.pending_download {
        reasons.push("download in progress");
    }
    if t.unknown_state {
        reasons.push("unknown state");
    }
    TabEligibility {
        protected: !reasons.is_empty(),
        reasons,
        last_interaction: t.last_interaction_ms,
        media_active: t.media_active,
        pending_download: t.pending_download,
        unknown_state: t.unknown_state,
    }
}

/// Policy state (decision ids, cooldown).
#[derive(Debug, Clone, Default)]
pub struct Governor {
    pub cfg: Config,
    pub pressure: Pressure,
    next_id: u64,
    last_destructive_ms: Option<u64>,
}

impl Governor {
    pub fn new(cfg: Config) -> Governor {
        Governor {
            cfg,
            ..Default::default()
        }
    }

    /// Deterministic decisions for the current pressure and tabs at time `now`.
    pub fn decide(&mut self, now: u64, tabs: &[TabState]) -> Vec<PolicyDecision> {
        let level = self.pressure.state.level;
        let mut out = vec![];
        let mut push = |g: &mut Governor, action, t: &TabState, reason: String, consent: bool| {
            g.next_id += 1;
            out.push(PolicyDecision {
                id: g.next_id,
                action,
                target: t.id,
                expected_reclaim_range: match action {
                    Action::Hibernate => t.private_bytes.map(|b| (b / 2, b)),
                    _ => None,
                },
                reason,
                requires_consent: consent,
                expires_at: now.saturating_add(10_000),
                document_epoch: t.document_epoch,
            });
        };
        // Non-destructive: Warm marking for idle background tabs.
        for t in tabs {
            if !t.foreground
                && t.lifecycle == Lifecycle::Active
                && now.saturating_sub(t.last_interaction_ms) >= self.cfg.warm_after_ms
            {
                push(
                    self,
                    Action::MarkWarm,
                    t,
                    "background and idle".into(),
                    false,
                );
            }
        }
        // Foreground growth: notify only (never automatic).
        for t in tabs.iter().filter(|t| t.foreground) {
            if t.private_bytes
                .is_some_and(|b| b > self.cfg.foreground_soft_budget)
                && level >= PressureLevel::High
            {
                push(
                    self,
                    Action::NotifyUser,
                    t,
                    "foreground page memory above soft budget under pressure".into(),
                    true,
                );
            }
        }
        if level == PressureLevel::Normal {
            return out;
        }
        if self
            .last_destructive_ms
            .is_some_and(|l| now.saturating_sub(l) < self.cfg.cooldown_ms)
        {
            return out;
        }
        // Candidates: eligible background tabs, least recently used first (then larger).
        let mut cands: Vec<&TabState> = tabs
            .iter()
            .filter(|t| !eligibility(t).protected && t.lifecycle != Lifecycle::Hibernated)
            .collect();
        cands.sort_by(|a, b| {
            a.last_interaction_ms
                .cmp(&b.last_interaction_ms)
                .then(
                    b.private_bytes
                        .unwrap_or(0)
                        .cmp(&a.private_bytes.unwrap_or(0)),
                )
                .then(a.id.cmp(&b.id))
        });
        let mut destructive = false;
        // Step 1: trim reconstructible caches of background tabs.
        if let Some(t) = cands.first() {
            push(
                self,
                Action::TrimCaches,
                t,
                format!("{level:?} pressure"),
                false,
            );
        }
        let idle = |t: &TabState, ms: u64| now.saturating_sub(t.last_interaction_ms) >= ms;
        let (freeze_after, hib_after, warm_after) = (
            self.cfg.freeze_after_ms,
            self.cfg.hibernate_after_ms,
            self.cfg.warm_after_ms,
        );
        match level {
            PressureLevel::Moderate => {
                let picks: Vec<&TabState> = cands
                    .iter()
                    .copied()
                    .filter(|t| t.lifecycle != Lifecycle::Frozen && idle(t, freeze_after))
                    .take(1)
                    .collect();
                for t in picks {
                    push(
                        self,
                        Action::Freeze,
                        t,
                        "moderate pressure, idle background tab".into(),
                        false,
                    );
                    destructive = true;
                }
            }
            PressureLevel::High | PressureLevel::Critical => {
                let n = if level == PressureLevel::Critical {
                    3
                } else {
                    1
                };
                let min_idle = if level == PressureLevel::Critical {
                    warm_after
                } else {
                    hib_after
                };
                let picks: Vec<&TabState> = cands
                    .iter()
                    .copied()
                    .filter(|t| idle(t, min_idle))
                    .take(n)
                    .collect();
                for t in picks {
                    push(
                        self,
                        Action::Hibernate,
                        t,
                        format!("{level:?} pressure, idle background tab"),
                        false,
                    );
                    destructive = true;
                }
            }
            PressureLevel::Normal => {}
        }
        if destructive {
            self.last_destructive_ms = Some(now);
        }
        out
    }
}

/// Re-validate a decision against the tab's current state before executing it.
pub fn still_valid(d: &PolicyDecision, t: &TabState, now: u64) -> bool {
    if t.id != d.target || now >= d.expires_at || d.document_epoch != t.document_epoch {
        return false;
    }
    match d.action {
        Action::MarkWarm => !t.foreground && t.lifecycle == Lifecycle::Active,
        Action::NotifyUser => t.foreground,
        Action::TrimCaches | Action::Freeze | Action::Hibernate => {
            t.lifecycle != Lifecycle::Hibernated && !eligibility(t).protected
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u64, fg: bool, last: u64) -> TabState {
        TabState {
            id,
            foreground: fg,
            lifecycle: Lifecycle::Active,
            document_epoch: 1,
            edited_forms: false,
            pinned: false,
            media_active: false,
            pending_download: false,
            unknown_state: false,
            last_interaction_ms: last,
            private_bytes: Some(100 << 20),
        }
    }

    fn sys(ms: u64, avail_frac: f64) -> SystemSample {
        SystemSample {
            monotonic_ms: ms,
            available_bytes: Some((avail_frac * 1000.0) as u64),
            total_bytes: Some(1000),
            psi_some_avg10: None,
        }
    }

    #[test]
    fn pressure_hysteresis_and_smoothing() {
        let cfg = Config {
            alpha: 1.0,
            ..Config::default()
        };
        let mut p = Pressure::default();
        assert_eq!(p.update(&sys(0, 0.5), &cfg).level, PressureLevel::Normal);
        assert_eq!(p.update(&sys(1, 0.15), &cfg).level, PressureLevel::Moderate);
        // 0.22 is above the enter threshold (0.20) but inside the hysteresis band: stays.
        assert_eq!(p.update(&sys(2, 0.22), &cfg).level, PressureLevel::Moderate);
        assert_eq!(p.update(&sys(3, 0.30), &cfg).level, PressureLevel::Normal);
        assert_eq!(p.update(&sys(4, 0.04), &cfg).level, PressureLevel::Critical);
        // PSI can raise the level; missing data keeps it.
        let mut q = Pressure::default();
        let s = SystemSample {
            psi_some_avg10: Some(30.0),
            ..Default::default()
        };
        assert_eq!(q.update(&s, &cfg).level, PressureLevel::High);
        assert_eq!(
            q.update(&SystemSample::default(), &cfg).level,
            PressureLevel::High
        );
        // Smoothing: one noisy sample does not jump straight to critical.
        let mut r = Pressure::default();
        let cfg2 = Config::default();
        r.update(&sys(0, 0.5), &cfg2);
        assert_eq!(r.update(&sys(1, 0.01), &cfg2).level, PressureLevel::Normal);
    }

    #[test]
    fn policy_protects_and_orders() {
        let mut g = Governor::new(Config {
            alpha: 1.0,
            ..Config::default()
        });
        let min = 60_000;
        let mut tabs = vec![
            tab(1, true, 0),
            tab(2, false, 0),
            tab(3, false, 5 * min),
            tab(4, false, 0),
        ];
        tabs[3].edited_forms = true;
        let now = 30 * min;
        // Normal: only Warm marking of idle background tabs.
        let d = g.decide(now, &tabs);
        assert!(d.iter().all(|d| d.action == Action::MarkWarm));
        assert_eq!(d.len(), 3);
        // High: hibernate the least recently used eligible tab (2), never 1 (fg) or 4 (forms).
        g.pressure.update(&sys(now, 0.08), &g.cfg.clone());
        let d = g.decide(now, &tabs);
        let hib: Vec<u64> = d
            .iter()
            .filter(|d| d.action == Action::Hibernate)
            .map(|d| d.target)
            .collect();
        assert_eq!(hib, vec![2]);
        // Cooldown: no destructive action again immediately.
        let d2 = g.decide(now + 1000, &tabs);
        assert!(d2.iter().all(|d| d.action != Action::Hibernate));
        // Re-validation: epoch change or new protection cancels.
        let dec = d
            .iter()
            .find(|d| d.action == Action::Hibernate)
            .unwrap()
            .clone();
        let mut t2 = tabs[1].clone();
        assert!(still_valid(&dec, &t2, now));
        assert!(!still_valid(&dec, &tabs[2], now));
        let trim = d.iter().find(|d| d.action == Action::TrimCaches).unwrap();
        t2.foreground = true;
        assert!(!still_valid(trim, &t2, now));
        t2.foreground = false;
        t2.document_epoch = 2;
        assert!(!still_valid(&dec, &t2, now));
        t2.document_epoch = 1;
        t2.foreground = true;
        assert!(!still_valid(&dec, &t2, now));
        // Unknown state is never eligible.
        let mut t = tab(9, false, 0);
        t.unknown_state = true;
        assert!(eligibility(&t).protected);
        assert_eq!(eligibility(&t).reasons, vec!["unknown state"]);
        // Deterministic: same inputs, same decisions.
        let mut a = Governor::new(Config::default());
        let mut b = Governor::new(Config::default());
        for g in [&mut a, &mut b] {
            g.pressure.update(&sys(0, 0.04), &Config::default());
        }
        assert_eq!(a.decide(now, &tabs), b.decide(now, &tabs));
    }
}
