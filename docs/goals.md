# Goals (IDs used in commits and implementation-status.md)

Status values: DONE (evidence in logs), IN-PROGRESS, TODO, BLOCKED(reason). "Launch-ready" = G-M12 only, which requires independent audit and cannot be self-certified.

| ID | Goal | Plan ref | Status |
|---|---|---|---|
| G-M0a | Workspace, tests, clippy, headless fixture CLI | M0 | DONE (Linux only) |
| G-M0b | Compile supplied prototype + desktop smoke | M0 | BLOCKED: prototype not provided |
| G-M0c | ADRs, research ledger, risk register | M0 | IN-PROGRESS |
| G-M1a | Tokenizer subset | M1 | DONE (subset) |
| G-M1b | Arena DOM + tree builder subset + snapshot | M1 | IN-PROGRESS |
| G-M1c | Char refs, raw-text, encoding, streaming, html5lib pin | M1 | TODO |
| G-M2 | CSS, layout, text, paint, CPU raster | M2 | TODO |
| G-M3 | JS lexer/parser/bytecode/VM/GC + Test262 | M3 | TODO |
| G-M4 | Processes, IPC, sandbox per OS | M4 | TODO |
| G-M5 | Web bindings, event loop | M5 | TODO |
| G-M6 | Network, TLS, security policy, online gate | M6 | TODO (online stays disabled) |
| G-M7..M11 | Desktop alpha ... beta | | TODO |
| G-M12 | Stable candidate: independent audit, signed releases | M12 | BLOCKED: needs external auditors, signing certs, maintainers |
