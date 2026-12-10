# Engine compatibility and core browser workflows

Read `plan.md` and repository AGENTS.md first. Work in the existing Aeris checkout and preserve user changes. Inspect actual files, branch, current status and evidence. Implement and test the scoped requirements; skip only proven behavior. Do not invent paths or results. Use the existing architecture, no full-engine substitution, no security bypass, no destructive git operations or publication. Report changed files, commands, PASS/FAIL/BLOCKED IDs, artifacts and exact next steps. If a dependency is missing, record it and implement the safe reachable slice.

## Scope

ENG-01–09, related SEC gates

## Execute

Reproduce failures on pinned local fixtures and conformance suites, prioritize navigation/login-like forms/streaming apps/rendering/input/storage. Patch actual HTML/CSS/layout/JS/DOM/network/GC pipeline in small tested slices. Ensure event loop, CSS geometry, text and origin boundaries are correct. Compare against pinned Chrome and another engine when useful; do not substitute them into runtime. Maintain exact suite denominator and unsupported features. No JIT, DRM or extensions claims without independent implementation and verification.

## Exit gate

Regression fixtures, WPT/Test262 counts by feature, comparable screenshots, workflow coverage, explicit limitations.
