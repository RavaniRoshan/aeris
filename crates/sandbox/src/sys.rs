//! Linux x86_64 FFI for the renderer sandbox. The only project-owned `unsafe` module (ADR 0005).
use crate::{Report, SandboxError};

// BPF instruction classes / fields (linux/filter.h, linux/bpf_common.h).
const BPF_LD: u16 = 0x00;
const BPF_W: u16 = 0x00;
const BPF_ABS: u16 = 0x20;
const BPF_JMP: u16 = 0x05;
const BPF_JEQ: u16 = 0x10;
const BPF_JGE: u16 = 0x30;
const BPF_K: u16 = 0x00;
const BPF_RET: u16 = 0x06;

const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
const X32_SYSCALL_BIT: u32 = 0x4000_0000;

// struct seccomp_data offsets
const OFF_NR: u32 = 0;
const OFF_ARCH: u32 = 4;
const OFF_ARG0_LO: u32 = 16;

/// Syscalls a renderer may make (x86_64 numbers). Anything else gets EPERM.
const ALLOW: &[u32] = &[
    0,   // read
    1,   // write
    3,   // close
    5,   // fstat (std uses it on stdio)
    7,   // poll
    8,   // lseek
    9,   // mmap
    10,  // mprotect
    11,  // munmap
    12,  // brk
    13,  // rt_sigaction
    14,  // rt_sigprocmask
    15,  // rt_sigreturn
    19,  // readv
    20,  // writev
    24,  // sched_yield
    25,  // mremap
    28,  // madvise
    35,  // nanosleep
    39,  // getpid
    44,  // sendto (on existing sockets only; socket() is denied)
    45,  // recvfrom
    46,  // sendmsg
    47,  // recvmsg
    60,  // exit
    131, // sigaltstack
    186, // gettid
    202, // futex
    204, // sched_getaffinity
    228, // clock_gettime
    230, // clock_nanosleep
    231, // exit_group
    318, // getrandom
    334, // rseq
];
const NR_KILL: u32 = 62;
const NR_TGKILL: u32 = 234;

#[repr(C)]
struct SockFilter {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}
#[repr(C)]
struct SockFprog {
    len: u16,
    filter: *const SockFilter,
}

fn stmt(code: u16, k: u32) -> SockFilter {
    SockFilter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}
fn jump(code: u16, k: u32, jt: u8, jf: u8) -> SockFilter {
    SockFilter { code, jt, jf, k }
}

fn build_filter(pid: u32) -> Vec<SockFilter> {
    let mut f = vec![
        stmt(BPF_LD | BPF_W | BPF_ABS, OFF_ARCH),
        jump(BPF_JMP | BPF_JEQ | BPF_K, AUDIT_ARCH_X86_64, 1, 0),
        stmt(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
        stmt(BPF_LD | BPF_W | BPF_ABS, OFF_NR),
        // x32 ABI syscalls are rejected outright.
        jump(BPF_JMP | BPF_JGE | BPF_K, X32_SYSCALL_BIT, 0, 1),
        stmt(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
    ];
    for nr in ALLOW {
        f.push(jump(BPF_JMP | BPF_JEQ | BPF_K, *nr, 0, 1));
        f.push(stmt(BPF_RET | BPF_K, SECCOMP_RET_ALLOW));
    }
    // kill(pid, sig) / tgkill(tgid, tid, sig): only when the first argument is our own pid.
    for nr in [NR_KILL, NR_TGKILL] {
        f.push(jump(BPF_JMP | BPF_JEQ | BPF_K, nr, 0, 4));
        f.push(stmt(BPF_LD | BPF_W | BPF_ABS, OFF_ARG0_LO));
        f.push(jump(BPF_JMP | BPF_JEQ | BPF_K, pid, 0, 1));
        f.push(stmt(BPF_RET | BPF_K, SECCOMP_RET_ALLOW));
        f.push(stmt(
            BPF_RET | BPF_K,
            SECCOMP_RET_ERRNO | libc::EPERM as u32,
        ));
    }
    f.push(stmt(
        BPF_RET | BPF_K,
        SECCOMP_RET_ERRNO | libc::EPERM as u32,
    ));
    f
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

pub fn enter() -> Result<Report, SandboxError> {
    // 1. Namespaces (optional layer). SAFETY: unshare takes only flags; failure leaves the
    // process unchanged. Must run while single-threaded (renderer has not spawned threads).
    let namespaces = unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) } == 0;

    // 2. Resource limits. SAFETY: valid pointer to a stack rlimit struct for the call duration.
    for res in [libc::RLIMIT_FSIZE, libc::RLIMIT_CORE] {
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::setrlimit(res, &lim) } != 0 {
            return Err(SandboxError::Failed("setrlimit", errno()));
        }
    }

    // 3. no_new_privs. SAFETY: prctl with integer arguments only.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(SandboxError::Failed("PR_SET_NO_NEW_PRIVS", errno()));
    }

    // 4. seccomp filter. SAFETY: `filter` outlives the syscall; `prog.len` equals its length;
    // the kernel copies the program before returning.
    let pid = std::process::id();
    let filter = build_filter(pid);
    let len =
        u16::try_from(filter.len()).map_err(|_| SandboxError::Failed("filter too long", 0))?;
    let prog = SockFprog {
        len,
        filter: filter.as_ptr(),
    };
    let r = unsafe {
        libc::syscall(
            libc::SYS_seccomp,
            libc::SECCOMP_SET_MODE_FILTER,
            libc::SECCOMP_FILTER_FLAG_TSYNC,
            &prog as *const SockFprog,
        )
    };
    if r != 0 {
        return Err(SandboxError::Failed("seccomp", errno()));
    }
    Ok(Report {
        namespaces,
        no_new_privs: true,
        seccomp: true,
    })
}
