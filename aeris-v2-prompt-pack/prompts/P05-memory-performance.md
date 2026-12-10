# Resource governor and performance

Read `plan.md` and repository AGENTS.md first. Work in the existing Aeris checkout and preserve user changes. Inspect actual files, branch, current status and evidence. Implement and test the scoped requirements; skip only proven behavior. Do not invent paths or results. Use the existing architecture, no full-engine substitution, no security bypass, no destructive git operations or publication. Report changed files, commands, PASS/FAIL/BLOCKED IDs, artifacts and exact next steps. If a dependency is missing, record it and implement the safe reachable slice.

## Scope

PERF-01–08, §7

## Execute

Profile full process family first; compare same functionality and same machine. Identify actual leaks, cache pressure, allocation churn and UI blocking. Implement bounded caches, attribution/confidence, dashboard controls and protected-state lifecycle. No automatic active-tab interruption or fake memory savings. Revalidate eligibility/epoch before actions. Benchmark sustained conversation-like fixture, 5/30/100 tabs, cold/warm, pressure and soak. Track p95, CPU, memory, GPU, recovery and data loss.

## Exit gate

Reproducible raw benchmark report, actual vs v1 targets, leak fixes and protected-state tests; publish losses.
