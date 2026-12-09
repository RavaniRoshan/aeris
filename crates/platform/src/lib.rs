//! Platform windowing. Only a minimal X11 client exists (ADR 0004).
#![forbid(unsafe_code)]

#[cfg(unix)]
pub mod x11;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Expose,
    Resized {
        width: u32,
        height: u32,
    },
    /// Key press (`Key::Other` carries the X keysym, shift level applied).
    Key(Key),
    KeyRelease(Key),
    /// Mouse button 1 (primary), 2 (middle) or 3 (secondary) at window coordinates.
    Button {
        down: bool,
        button: u8,
        x: i32,
        y: i32,
    },
    Scroll {
        down: bool,
    },
    /// Pointer moved within the window (window coordinates). Consecutive motion events
    /// already queued are coalesced into the latest one.
    Motion {
        x: i32,
        y: i32,
    },
    /// Pointer left the window.
    PointerLeave,
    Close,
}

/// Keyboard modifiers held during an input event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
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
