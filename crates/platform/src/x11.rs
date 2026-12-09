//! Minimal X11 core protocol client (ADR 0004). Little-endian requests only.
use crate::{Event, Key, PlatformError};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

type R<T> = Result<T, PlatformError>;

fn pad4(n: usize) -> usize {
    (4 - n % 4) % 4
}
fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

struct Req(Vec<u8>);
impl Req {
    fn new(opcode: u8, data: u8) -> Self {
        Req(vec![opcode, data, 0, 0])
    }
    fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    fn u16(mut self, v: u16) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn i16(self, v: i16) -> Self {
        self.u16(v as u16)
    }
    fn u32(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn bytes(mut self, b: &[u8]) -> Self {
        self.0.extend_from_slice(b);
        self.0.extend(std::iter::repeat_n(0, pad4(b.len())));
        self
    }
    fn finish(mut self) -> R<Vec<u8>> {
        let len = self.0.len() / 4;
        let len =
            u16::try_from(len).map_err(|_| PlatformError::Protocol("request too long".into()))?;
        self.0[2..4].copy_from_slice(&len.to_le_bytes());
        Ok(self.0)
    }
}

pub struct Window {
    sock: UnixStream,
    id: u32,
    gc: u32,
    next_id: u32,
    id_mask: u32,
    id_base: u32,
    max_req_bytes: usize,
    seq: u16,
    wm_delete: u32,
    keymap: (u8, u8, Vec<u32>),
    pending: VecDeque<Event>,
    /// X modifier state of the last key/button event.
    last_state: u16,
    /// Bytes read ahead of packet parsing (timed waits read into this buffer).
    inbuf: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Window {
    /// Connect to `$DISPLAY` (local Unix socket only) and open a mapped window.
    pub fn open(title: &str, width: u32, height: u32) -> R<Window> {
        let display = std::env::var("DISPLAY").map_err(|_| PlatformError::NoDisplay)?;
        let num = display
            .strip_prefix(':')
            .and_then(|d| d.split('.').next())
            .and_then(|d| d.parse::<u32>().ok())
            .ok_or_else(|| {
                PlatformError::Unsupported(format!("DISPLAY {display:?} (only local :N displays)"))
            })?;
        let mut sock = UnixStream::connect(format!("/tmp/.X11-unix/X{num}"))?;
        sock.write_all(&[0x6c, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
        let mut head = [0u8; 8];
        sock.read_exact(&mut head)?;
        let extra = u16le(&head, 6) as usize * 4;
        let mut body = vec![0u8; extra];
        sock.read_exact(&mut body)?;
        match head[0] {
            1 => {}
            0 => {
                let n = head[1] as usize;
                let why = String::from_utf8_lossy(&body[..n.min(body.len())]).to_string();
                return Err(PlatformError::Protocol(format!(
                    "connection refused: {why}"
                )));
            }
            _ => {
                return Err(PlatformError::Unsupported(
                    "X11 authentication (MIT-MAGIC-COOKIE) not implemented".into(),
                ))
            }
        }
        let mut b = head.to_vec();
        b.extend_from_slice(&body);
        let id_base = u32le(&b, 12);
        let id_mask = u32le(&b, 16);
        let vendor_len = u16le(&b, 24) as usize;
        let max_req_units = u16le(&b, 26) as usize;
        let n_formats = b[29] as usize;
        let image_byte_order = b[30];
        let (min_kc, max_kc) = (b[34], b[35]);
        let fmt_off = 40 + vendor_len + pad4(vendor_len);
        let mut bpp24 = None;
        for i in 0..n_formats {
            let o = fmt_off + i * 8;
            if b[o] == 24 {
                bpp24 = Some(b[o + 1]);
            }
        }
        let scr = fmt_off + n_formats * 8;
        let root = u32le(&b, scr);
        let white = u32le(&b, scr + 8);
        let root_depth = b[scr + 38];
        if root_depth != 24 || bpp24 != Some(32) || image_byte_order != 0 {
            return Err(PlatformError::Unsupported(format!(
                "visual: depth {root_depth}, bpp {bpp24:?}, byte order {image_byte_order} (need 24/32/LSB)"
            )));
        }
        let mut w = Window {
            sock,
            id: 0,
            gc: 0,
            next_id: 0,
            id_mask,
            id_base,
            max_req_bytes: max_req_units * 4,
            seq: 0,
            wm_delete: 0,
            keymap: (min_kc, 0, vec![]),
            pending: VecDeque::new(),
            last_state: 0,
            inbuf: vec![],
            width,
            height,
        };
        w.id = w.alloc_id();
        w.gc = w.alloc_id();
        // CreateWindow: background-pixel (0x2) | event-mask (0x800)
        // KeyPress, KeyRelease, ButtonPress, ButtonRelease, LeaveWindow, PointerMotion,
        // Exposure, StructureNotify
        let ev_mask = 0x1 | 0x2 | 0x4 | 0x8 | 0x20 | 0x40 | 0x8000 | 0x20000;
        w.send(
            Req::new(1, 24)
                .u32(w.id)
                .u32(root)
                .i16(0)
                .i16(0)
                .u16(width as u16)
                .u16(height as u16)
                .u16(0)
                .u16(1)
                .u32(0)
                .u32(0x2 | 0x800)
                .u32(white)
                .u32(ev_mask),
        )?;
        w.send(Req::new(55, 0).u32(w.gc).u32(w.id).u32(0))?;
        w.set_title(title)?;
        let protocols = w.intern_atom("WM_PROTOCOLS")?;
        w.wm_delete = w.intern_atom("WM_DELETE_WINDOW")?;
        // ChangeProperty WM_PROTOCOLS, type ATOM (4), format 32
        let wd = w.wm_delete;
        w.send(
            Req::new(18, 0)
                .u32(w.id)
                .u32(protocols)
                .u32(4)
                .u8(32)
                .u8(0)
                .u8(0)
                .u8(0)
                .u32(1)
                .u32(wd),
        )?;
        w.load_keymap(min_kc, max_kc)?;
        w.send(Req::new(8, 0).u32(w.id))?;
        Ok(w)
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.id_base | (self.next_id & self.id_mask);
        self.next_id += 1;
        id
    }

    fn send(&mut self, r: Req) -> R<u16> {
        let bytes = r.finish()?;
        self.sock.write_all(&bytes)?;
        self.seq = self.seq.wrapping_add(1);
        Ok(self.seq)
    }

    /// Read one 32-byte packet plus any reply extension.
    /// Read exactly `n` bytes, consuming buffered bytes first.
    fn take(&mut self, n: usize) -> R<Vec<u8>> {
        while self.inbuf.len() < n {
            let mut tmp = [0u8; 4096];
            let k = self.sock.read(&mut tmp)?;
            if k == 0 {
                return Err(PlatformError::Protocol(
                    "X server closed the connection".into(),
                ));
            }
            self.inbuf.extend_from_slice(&tmp[..k]);
        }
        let rest = self.inbuf.split_off(n);
        Ok(std::mem::replace(&mut self.inbuf, rest))
    }

    fn read_packet(&mut self) -> R<Vec<u8>> {
        let mut p = self.take(32)?;
        if p[0] == 1 {
            let extra = u32le(&p, 4) as usize * 4;
            if extra > 64 << 20 {
                return Err(PlatformError::Protocol("oversized reply".into()));
            }
            let e = self.take(extra)?;
            p.extend_from_slice(&e);
        }
        Ok(p)
    }

    /// Wait for the reply to request `seq`, queuing events that arrive first.
    fn reply(&mut self, seq: u16) -> R<Vec<u8>> {
        loop {
            let p = self.read_packet()?;
            match p[0] {
                0 => {
                    return Err(PlatformError::Protocol(format!(
                        "X error code {} for opcode {}",
                        p[1], p[10]
                    )))
                }
                1 if u16le(&p, 2) == seq => return Ok(p),
                1 => {}
                _ => {
                    if let Some(e) = self.decode(&p) {
                        self.pending.push_back(e);
                    }
                }
            }
        }
    }

    fn intern_atom(&mut self, name: &str) -> R<u32> {
        let s = self.send(
            Req::new(16, 0)
                .u16(name.len() as u16)
                .u16(0)
                .bytes(name.as_bytes()),
        )?;
        let r = self.reply(s)?;
        Ok(u32le(&r, 8))
    }

    fn load_keymap(&mut self, min: u8, max: u8) -> R<()> {
        let count = max - min + 1;
        let s = self.send(Req::new(101, 0).u8(min).u8(count).u16(0))?;
        let r = self.reply(s)?;
        let per = r[1];
        let syms = (32..r.len()).step_by(4).map(|o| u32le(&r, o)).collect();
        self.keymap = (min, per, syms);
        Ok(())
    }

    pub fn set_title(&mut self, title: &str) -> R<()> {
        let t = title.as_bytes();
        // ChangeProperty WM_NAME (39), type STRING (31), format 8. Non-Latin-1 titles are lossy.
        self.send(
            Req::new(18, 0)
                .u32(self.id)
                .u32(39)
                .u32(31)
                .u8(8)
                .u8(0)
                .u8(0)
                .u8(0)
                .u32(t.len() as u32)
                .bytes(t),
        )?;
        Ok(())
    }

    /// Present an RGBA8 (non-premultiplied, opaque) image at the window origin.
    pub fn present(&mut self, rgba: &[u8], w: u32, h: u32) -> R<()> {
        if rgba.len() != (w * h * 4) as usize {
            return Err(PlatformError::Protocol("image size mismatch".into()));
        }
        let row = (w * 4) as usize;
        let rows_per = ((self.max_req_bytes - 24) / row.max(1)).max(1);
        let mut y = 0;
        while y < h as usize {
            let n = rows_per.min(h as usize - y);
            let mut data = Vec::with_capacity(n * row);
            for px in rgba[y * row..(y + n) * row].as_chunks::<4>().0 {
                data.extend_from_slice(&[px[2], px[1], px[0], 0]);
            }
            self.send(
                Req::new(72, 2)
                    .u32(self.id)
                    .u32(self.gc)
                    .u16(w as u16)
                    .u16(n as u16)
                    .i16(0)
                    .i16(y as i16)
                    .u8(0)
                    .u8(24)
                    .u16(0)
                    .bytes(&data),
            )?;
            y += n;
        }
        Ok(())
    }

    /// Read back pixels from the window (used by the smoke test). Returns RGB triples.
    pub fn read_pixels(&mut self, x: i16, y: i16, w: u16, h: u16) -> R<Vec<[u8; 3]>> {
        let s = self.send(
            Req::new(73, 2)
                .u32(self.id)
                .i16(x)
                .i16(y)
                .u16(w)
                .u16(h)
                .u32(0xffff_ffff),
        )?;
        let r = self.reply(s)?;
        Ok(r[32..]
            .as_chunks::<4>()
            .0
            .iter()
            .take(w as usize * h as usize)
            .map(|p| [p[2], p[1], p[0]])
            .collect())
    }

    /// Round-trip to make sure all previous requests were processed.
    pub fn sync(&mut self) -> R<()> {
        let s = self.send(Req::new(43, 0))?;
        self.reply(s).map(|_| ())
    }

    /// Test aid: deliver a synthetic ButtonPress/ButtonRelease to this window through the X
    /// server (SendEvent), exercising the same event path as real input.
    pub fn send_test_button(&mut self, down: bool, button: u8, x: i16, y: i16) -> R<()> {
        let mut ev = [0u8; 32];
        ev[0] = if down { 4 } else { 5 };
        ev[1] = button;
        ev[12..16].copy_from_slice(&self.id.to_le_bytes()); // event window
        ev[24..26].copy_from_slice(&x.to_le_bytes());
        ev[26..28].copy_from_slice(&y.to_le_bytes());
        ev[30] = 1; // same-screen
                    // SendEvent(propagate=false, destination, event-mask=ButtonPress|ButtonRelease)
        let id = self.id;
        self.send(Req::new(25, 0).u32(id).u32(0x4 | 0x8).bytes(&ev))?;
        Ok(())
    }

    /// Test aid: deliver a synthetic MotionNotify to this window through the X server.
    pub fn send_test_motion(&mut self, x: i16, y: i16) -> R<()> {
        let mut ev = [0u8; 32];
        ev[0] = 6;
        ev[12..16].copy_from_slice(&self.id.to_le_bytes()); // event window
        ev[24..26].copy_from_slice(&x.to_le_bytes());
        ev[26..28].copy_from_slice(&y.to_le_bytes());
        ev[30] = 1; // same-screen
        let id = self.id;
        // SendEvent(propagate=false, destination, event-mask=PointerMotion)
        self.send(Req::new(25, 0).u32(id).u32(0x40).bytes(&ev))?;
        Ok(())
    }

    fn keysym(&self, keycode: u8, shift: bool) -> u32 {
        let (min, per, syms) = &self.keymap;
        let i = (keycode.saturating_sub(*min)) as usize * *per as usize;
        let base = syms.get(i).copied().unwrap_or(0);
        if shift && *per > 1 {
            match syms.get(i + 1).copied().unwrap_or(0) {
                0 => base,
                s => s,
            }
        } else {
            base
        }
    }

    fn key_of(&self, p: &[u8]) -> Key {
        // KeyPress/KeyRelease: state (modifier mask) at byte 28; bit 0 = Shift.
        let shift = u16le(p, 28) & 1 != 0;
        match self.keysym(p[1], shift) {
            0xff1b => Key::Escape,
            0xff52 => Key::Up,
            0xff54 => Key::Down,
            0xff55 => Key::PageUp,
            0xff56 => Key::PageDown,
            0xff50 => Key::Home,
            0xff57 => Key::End,
            0x20 => Key::Space,
            0x71 | 0x51 => Key::Q,
            0x72 | 0x52 => Key::R,
            k => Key::Other(k),
        }
    }

    /// Modifiers held during the last key or button event.
    pub fn modifiers(&self) -> crate::Modifiers {
        let s = self.last_state;
        crate::Modifiers {
            shift: s & 1 != 0,
            ctrl: s & 4 != 0,
            alt: s & 8 != 0,
        }
    }

    fn decode(&mut self, p: &[u8]) -> Option<Event> {
        if matches!(p[0] & 0x7f, 2..=5) {
            self.last_state = u16le(p, 28);
        }
        match p[0] & 0x7f {
            12 => Some(Event::Expose),
            22 => {
                let (w, h) = (u16le(p, 20) as u32, u16le(p, 22) as u32);
                if (w, h) != (self.width, self.height) {
                    self.width = w;
                    self.height = h;
                    Some(Event::Resized {
                        width: w,
                        height: h,
                    })
                } else {
                    None
                }
            }
            2 => Some(Event::Key(self.key_of(p))),
            3 => Some(Event::KeyRelease(self.key_of(p))),
            4 | 5 => {
                let down = p[0] & 0x7f == 4;
                // event-x/event-y at bytes 24/26 (INT16).
                let (x, y) = (u16le(p, 24) as i16 as i32, u16le(p, 26) as i16 as i32);
                match p[1] {
                    4 if down => Some(Event::Scroll { down: false }),
                    5 if down => Some(Event::Scroll { down: true }),
                    b @ 1..=3 => Some(Event::Button {
                        down,
                        button: b,
                        x,
                        y,
                    }),
                    _ => None,
                }
            }
            6 => Some(Event::Motion {
                x: u16le(p, 24) as i16 as i32,
                y: u16le(p, 26) as i16 as i32,
            }),
            // LeaveNotify with mode Normal (grab/ungrab crossings are ignored).
            8 if p[30] == 0 => Some(Event::PointerLeave),
            33 if u32le(p, 12) == self.wm_delete => Some(Event::Close),
            _ => None,
        }
    }

    /// Wait up to `ms` for the next event (None on timeout). The socket is only peeked
    /// with a timeout, so a timeout never splits a packet.
    pub fn next_event_timeout(&mut self, ms: u64) -> R<Option<Event>> {
        match self.next_event_timeout_raw(ms)? {
            Some(e) => Ok(Some(self.coalesce(e)?)),
            None => Ok(None),
        }
    }

    /// Replace a motion event by the latest of the motion events that follow it without
    /// another event in between (reads only what arrives within 1 ms).
    fn coalesce(&mut self, mut ev: Event) -> R<Event> {
        if !matches!(ev, Event::Motion { .. }) {
            return Ok(ev);
        }
        loop {
            match self.next_event_timeout_raw(1)? {
                Some(e @ Event::Motion { .. }) => ev = e,
                Some(e) => {
                    self.pending.push_front(e);
                    return Ok(ev);
                }
                None => return Ok(ev),
            }
        }
    }

    fn next_event_timeout_raw(&mut self, ms: u64) -> R<Option<Event>> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        loop {
            if let Some(e) = self.pending.pop_front() {
                return Ok(Some(e));
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            if self.inbuf.is_empty() {
                self.sock.set_read_timeout(Some(left))?;
                let mut tmp = [0u8; 4096];
                let r = self.sock.read(&mut tmp);
                self.sock.set_read_timeout(None)?;
                match r {
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        return Ok(None)
                    }
                    Err(e) => return Err(e.into()),
                    Ok(0) => {
                        return Err(PlatformError::Protocol(
                            "X server closed the connection".into(),
                        ))
                    }
                    Ok(k) => self.inbuf.extend_from_slice(&tmp[..k]),
                }
            }
            let p = self.read_packet()?;
            match p[0] {
                0 => {
                    return Err(PlatformError::Protocol(format!(
                        "X error code {} for opcode {}",
                        p[1], p[10]
                    )))
                }
                1 => {}
                _ => {
                    if let Some(e) = self.decode(&p) {
                        return Ok(Some(e));
                    }
                }
            }
        }
    }

    /// Block until the next event.
    pub fn next_event(&mut self) -> R<Event> {
        loop {
            if let Some(e) = self.pending.pop_front() {
                return Ok(e);
            }
            let p = self.read_packet()?;
            match p[0] {
                0 => {
                    return Err(PlatformError::Protocol(format!(
                        "X error code {} for opcode {}",
                        p[1], p[10]
                    )))
                }
                1 => {}
                _ => {
                    if let Some(e) = self.decode(&p) {
                        return Ok(e);
                    }
                }
            }
        }
    }
}
