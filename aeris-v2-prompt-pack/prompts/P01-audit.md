# Baseline and gap audit

Read `plan.md` and repository AGENTS.md first. Work in the existing Aeris checkout and preserve user changes. Inspect actual files, branch, current status and evidence. Implement and test the scoped requirements; skip only proven behavior. Do not invent paths or results. Use the existing architecture, no full-engine substitution, no security bypass, no destructive git operations or publication. Report changed files, commands, PASS/FAIL/BLOCKED IDs, artifacts and exact next steps. If a dependency is missing, record it and implement the safe reachable slice.

## Scope

AUD-01–07, ARCH inventory, plan §0–3

## Execute

Inspect native Rust workspace, existing browser/engine, GUI and headless entrypoints, all platform backends, installer/site stack, tests and actual runnable commands. Check forbidden engine dependencies and hidden fallbacks. Build, run tests, launch Linux GUI, exercise existing menus and settings. Identify Windows runner and native verification options. Pin Chrome/Chromium baseline, standards suite revisions and fixture workloads. Record current implementation state per ID; distinguish compile, actual GUI and native OS.

## Exit gate

Baseline, gap matrix, requirement registry, decisions, exact commands, evidence and prioritized fixes. Existing core is preserved.
