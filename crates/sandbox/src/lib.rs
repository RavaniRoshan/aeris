//! Process sandboxing (ADR 0005). Linux x86_64 only; other platforms return `Unsupported`.
#![deny(unsafe_code)]

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[allow(unsafe_code)]
mod sys;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub namespaces: bool,
    pub no_new_privs: bool,
    pub seccomp: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxError {
    Unsupported(&'static str),
    Failed(&'static str, i32),
}

/// Lock down the current process for running untrusted web content. Fails closed: on error the
/// caller must exit without processing input.
pub fn enter_renderer_sandbox() -> Result<Report, SandboxError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        sys::enter()
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        Err(SandboxError::Unsupported(
            "renderer sandbox is only implemented for Linux x86_64",
        ))
    }
}
