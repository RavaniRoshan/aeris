//! Platform windowing. Only a minimal X11 client exists (ADR 0004).
#![forbid(unsafe_code)]

#[cfg(unix)]
pub mod x11;

/// Window backend selection: X11 on Unix; on Windows a fail-closed stub (the
/// desktop binary compiles and reports Unsupported instead of drawing).
#[cfg(not(unix))]
pub mod x11 {
    //! Fail-closed Windows window stub. No Win32 windowing exists yet; every
    //! operation returns `PlatformError::Unsupported` so callers fail cleanly.
    use crate::{Event, Modifiers, PlatformError};

    type R<T> = Result<T, PlatformError>;

    pub struct Window {
        pub width: u32,
        pub height: u32,
    }

    fn unsupported() -> PlatformError {
        PlatformError::Unsupported("no window backend on this platform yet".into())
    }

    impl Window {
        pub fn open(_title: &str, width: u32, height: u32) -> R<Window> {
            let _ = (width, height);
            Err(unsupported())
        }
        pub fn present(&mut self, _rgba: &[u8], _w: u32, _h: u32) -> R<()> {
            Err(unsupported())
        }
        pub fn send_test_button(&mut self, _down: bool, _button: u8, _x: i16, _y: i16) -> R<()> {
            Err(unsupported())
        }
        pub fn send_test_motion(&mut self, _x: i16, _y: i16) -> R<()> {
            Err(unsupported())
        }
        pub fn modifiers(&self) -> Modifiers {
            Modifiers::default()
        }
        pub fn sync(&mut self) -> R<()> {
            Err(unsupported())
        }
        pub fn read_pixels(&mut self, _x: i16, _y: i16, _w: u16, _h: u16) -> R<Vec<[u8; 3]>> {
            Err(unsupported())
        }
        pub fn next_event_timeout(&mut self, _ms: u64) -> R<Option<Event>> {
            Err(unsupported())
        }
        pub fn next_event(&mut self) -> R<Event> {
            Err(unsupported())
        }
    }
}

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
