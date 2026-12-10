# Security and runtime correctness

Read `plan.md` and repository AGENTS.md first. Work in the existing Aeris checkout and preserve user changes. Inspect actual files, branch, current status and evidence. Implement and test the scoped requirements; skip only proven behavior. Do not invent paths or results. Use the existing architecture, no full-engine substitution, no security bypass, no destructive git operations or publication. Report changed files, commands, PASS/FAIL/BLOCKED IDs, artifacts and exact next steps. If a dependency is missing, record it and implement the safe reachable slice.

## Scope

ARCH-01–06, SEC-01–10

## Execute

Audit browser authority, process separation, IPC and origin boundaries, profile data, sandbox, network, GPU/utility and updater. Implement missing OS-enforced confinement, deny-by-default capability broker and epoch validation. Linux and Windows adapters must be tested natively; job objects alone do not establish confinement. Build local negative tests for unauthorized IPC, files, sockets, origins, stale handles, invalid TLS and malformed inputs. Keep online mode disabled when enforcement is absent. Repair crash/profile recovery and redaction.

## Exit gate

Threat model, per-OS enforcement evidence, adversarial test logs, fail-closed behavior and security blockers. No unsupported online claims.
