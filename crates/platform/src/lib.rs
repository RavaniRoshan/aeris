//! Platform windowing. Only a minimal X11 client exists (ADR 0004).
#![forbid(unsafe_code)]

#[cfg(unix)]
pub mod x11;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Expose,
    Resized { width: u32, height: u32 },
    Key(Key),
    Scroll { down: bool },
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Escape,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Space,
    Q,
    R,
    Other(u32),
}

#[derive(Debug)]
pub enum PlatformError {
    NoDisplay,
    Io(std::io::ErrorKind),
    Protocol(String),
    Unsupported(String),
}

impl From<std::io::Error> for PlatformError {
    fn from(e: std::io::Error) -> Self {
        PlatformError::Io(e.kind())
    }
}
