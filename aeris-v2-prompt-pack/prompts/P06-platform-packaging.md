# Windows and Linux native delivery

Read `plan.md` and repository AGENTS.md first. Work in the existing Aeris checkout and preserve user changes. Inspect actual files, branch, current status and evidence. Implement and test the scoped requirements; skip only proven behavior. Do not invent paths or results. Use the existing architecture, no full-engine substitution, no security bypass, no destructive git operations or publication. Report changed files, commands, PASS/FAIL/BLOCKED IDs, artifacts and exact next steps. If a dependency is missing, record it and implement the safe reachable slice.

## Scope

LX-01–03, WIN-01–05, REL-01–04

## Execute

Produce native Linux and Windows x86_64 builds using existing CI and platform APIs. Verify helper binaries/resources/sandbox post-install. Windows standard per-user EXE/MSI and portable ZIP, Linux .deb and tarball or validated existing formats. Real clean-VM install/launch/upgrade/uninstall, preserve profiles and respect defaults. Add CI job if no runner; mark blocked if not actually run. No certificate required for unsigned preview; do not defeat SmartScreen or antivirus. Generate manifest, sizes, SHA-256, release notes, SBOM from real artifacts. Manual updates until signed updater works.

## Exit gate

Actual package paths or CI instructions and blockers, native install logs, release manifest, verification and uninstall instructions.
