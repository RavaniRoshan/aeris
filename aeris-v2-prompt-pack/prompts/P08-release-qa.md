# Independent integration and release qualification

Read `plan.md` and repository AGENTS.md first. Work in the existing Aeris checkout and preserve user changes. Inspect actual files, branch, current status and evidence. Implement and test the scoped requirements; skip only proven behavior. Do not invent paths or results. Use the existing architecture, no full-engine substitution, no security bypass, no destructive git operations or publication. Report changed files, commands, PASS/FAIL/BLOCKED IDs, artifacts and exact next steps. If a dependency is missing, record it and implement the safe reachable slice.

## Scope

All IDs, §§10–14

## Execute

Act as skeptical independent release reviewer. Re-run current gates rather than trusting worker reports. Check no silent feature/security degradation, review diff and failure paths, confirm per-OS evidence, profile recovery, clean installers, exact WPT/Test262 denominators and benchmark reproducibility. Test real website artifact links and unsigned warning, ensure claims reflect evidence. Triage and fix blockers if safe; mark untested as BLOCKED. Decide release tier per OS and whether online mode is allowed. No stable claim without independent security review and signing policy. Do not publish.

## Exit gate

Release-candidate report, evidence matrix, actual artifacts, known issues, owner manual/external checks, precise PASS/FAIL/BLOCKED status.
