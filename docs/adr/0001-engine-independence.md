# ADR 0001: Engine independence

Status: accepted (follows plan.md section 1, AGENTS.md).

Decision: The shipped runtime contains no Chromium, Blink, V8, Gecko, Servo, WebKit, CEF, system WebView or third-party full JS engine. Low-level audited libraries (e.g. rustls, a font shaper) need their own ADR with license review.

Alternatives: embed CEF/WebView (fast but violates the mandate); embed Boa/Nova (shortcut for JS, rejected, comparison baselines only).

Falsification: CI check that `cargo tree` contains none of a denylist (servo*, mozjs*, v8, cef*, wry, webkit*, boa_engine, nova_vm, deno_core). Implemented as `tools/check-deps.sh`.
