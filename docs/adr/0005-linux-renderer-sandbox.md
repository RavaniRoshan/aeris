# ADR 0005: Linux renderer sandbox (M4 spike)

Status: accepted for Linux x86_64 experiments. Windows (restricted token/AppContainer/job objects) and macOS (Seatbelt/App Sandbox) are **not implemented**; renderer processes refuse to run there rather than run unsandboxed.

## Decision
A renderer process, before it reads any untrusted input:
1. `unshare(CLONE_NEWUSER | CLONE_NEWNET)` (defense in depth; reported if unavailable, never required for safety).
2. `setrlimit(RLIMIT_FSIZE, 0)`, `setrlimit(RLIMIT_CORE, 0)`.
3. `prctl(PR_SET_NO_NEW_PRIVS, 1)`.
4. Installs a seccomp-BPF allowlist (`SECCOMP_SET_MODE_FILTER` with `SECCOMP_FILTER_FLAG_TSYNC`): wrong architecture or x32 ABI -> kill process; allowed: memory management, read/write/recv/send on existing descriptors, close, futex, signal plumbing, clocks, getrandom, exit. `tgkill`/`kill` only to its own pid (for `abort`). Everything else returns `EPERM`, including `open*`, `socket`, `connect`, `clone*`, `fork`, `execve*`, `ptrace`, `mount`, `chdir`, `setuid`.
5. If step 3 or 4 fails the process exits with an error (fail closed).

Fonts are brokered: the renderer cannot open files and requests font bytes for face indices from the browser process, which only serves faces from its own enumerated list (no renderer-supplied paths).

## Unsafe
`crates/sandbox/src/sys.rs` is the only project-owned module with `unsafe` (FFI to `prctl`, `seccomp`, `unshare`, `setrlimit`). Invariants are documented at each call. `libc` 0.2.186 (MIT OR Apache-2.0) is the FFI dependency.

## Alternatives
- Landlock: not available on this kernel (no LSM list exposed); evaluate later as an extra layer.
- Chromium's broker + SIGSYS trap model: more precise but larger; EPERM keeps failures observable in tests.
- No sandbox in M4: rejected (plan section 8).

## Falsification
`crates/sandbox/tests/adversarial.rs` runs a probe that sandboxes itself and attempts: reading /etc/passwd, creating a file, listing `/`, TCP connect/bind, a UDP socket, a Unix socket pair, spawning /bin/true, and spawning a thread. All must fail; allocation, stdout writes and clocks must keep working. A control run without the sandbox shows the same attempts succeed. **Not yet probed**: ptrace, setuid, signaling other processes, mmap of executable memory, /proc access through inherited descriptors.

## Known gaps (release blockers)
No PID namespace or chroot/pivot_root; /proc visible via already-open descriptors only (none are inherited). No per-renderer memory cap. x86_64 syscall numbers only (aarch64 not built). Not independently audited.
