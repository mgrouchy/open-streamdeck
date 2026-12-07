use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
    panic,
    process::{Command, Stdio},
    ptr,
    sync::{
        Once, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, PartialEq)]
pub enum Event {
    Char(char),
    Paste(String),
    Enter,
    Esc,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Save,
    ClearLine,
    Interrupt,
    Ctrl(char),
    Click(usize, usize),
    // Motion with the button held, then its release; xterm button-event tracking.
    Drag(usize, usize),
    Release(usize, usize),
    Resize,
    // Ctrl-L: repaint from scratch, including what the terminal may have lost.
    Redraw,
    Other,
}

#[repr(C)]
#[derive(Default, Copy, Clone)]
struct Kevent {
    ident: u64,
    filter: i16,
    flags: u16,
    fflags: u32,
    data: i64,
    udata: u64,
    ext: [u64; 2],
}
const _: () = assert!(size_of::<Kevent>() == 48);
#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}
const EVFILT_READ: i16 = -1;
const EVFILT_SIGNAL: i16 = -6;
const EV_ADD: u16 = 1;
const SIGHUP: i32 = 1;
const SIGTERM: i32 = 15;
const SIGWINCH: i32 = 28;
const SIG_DFL: usize = 0;
const SIG_IGN: usize = 1;
const ESRCH: i32 = 3;
// _IOR('t', 104, struct winsize): rows, columns, pixel width, pixel height.
const TIOCGWINSZ: usize = 0x40087468;
// _IOR('f', 127, int): bytes waiting to be read.
const FIONREAD: usize = 0x4004667f;
// Long enough for a terminal's escape sequence to arrive, short enough to feel immediate.
const ESC_WAIT: Timespec = Timespec {
    sec: 0,
    nsec: 45_000_000,
};
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

unsafe extern "C" {
    fn kqueue() -> i32;
    fn kevent64(
        kq: i32,
        changes: *const Kevent,
        n: i32,
        events: *mut Kevent,
        count: i32,
        flags: u32,
        timeout: *const Timespec,
    ) -> i32;
    fn ioctl(fd: i32, request: usize, ...) -> i32;
    fn signal(sig: i32, handler: usize) -> usize;
    fn kill(pid: i32, sig: i32) -> i32;
}

pub fn size() -> (usize, usize) {
    let mut winsize = [0u16; 4];
    let rc = unsafe { ioctl(1, TIOCGWINSZ, winsize.as_mut_ptr()) };
    if rc == 0 && winsize[0] > 0 && winsize[1] > 0 {
        (winsize[0] as usize, winsize[1] as usize)
    } else {
        (24, 80)
    }
}
pub fn process_gone(pid: i32) -> bool {
    pid > 0
        && unsafe { kill(pid, 0) } != 0
        && io::Error::last_os_error().raw_os_error() == Some(ESRCH)
}
fn stty(args: &[&str]) -> io::Result<String> {
    let out = Command::new("/bin/stty")
        .args(args)
        .stdin(Stdio::inherit())
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other("cannot configure terminal"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
pub fn output(s: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(s.as_bytes())?;
    out.flush()
}

// Process-wide so the panic hook can restore the terminal when release builds abort.
static ORIGINAL: OnceLock<String> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
const STOP: [i32; 2] = [SIGHUP, SIGTERM];

fn restore() -> io::Result<()> {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return Ok(());
    }
    let mut restore = String::new();
    super::graphics::release(&mut restore);
    restore.push_str("\x1b[?2004l\x1b[?1006l\x1b[?1002l\x1b[?1000l\x1b[0m\x1b[?25h\x1b[?1049l");
    let out = output(&restore);
    if let Some(original) = ORIGINAL.get() {
        stty(&[original])?;
    }
    out
}

pub struct Terminal {
    queue: OwnedFd,
    input: File,
    pending: Vec<u8>,
    // A paste whose end marker arrived, held until input pauses; see event.
    paste: Option<String>,
    stopped: bool,
    dispositions: [usize; 2],
}
impl Terminal {
    pub fn enter() -> io::Result<Self> {
        static HOOK: Once = Once::new();
        HOOK.call_once(|| {
            let default = panic::take_hook();
            panic::set_hook(Box::new(move |info| {
                let _ = restore();
                default(info)
            }))
        });
        if ORIGINAL.get().is_none() {
            let _ = ORIGINAL.set(stty(&["-g"])?);
        }
        let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let mut t = Self::reading(input)?;
        // kqueue still reports ignored signals, so stop requests arrive as events.
        t.dispositions = STOP.map(|sig| unsafe { signal(sig, SIG_IGN) });
        t.resume()?;
        Ok(t)
    }
    fn reading(input: File) -> io::Result<Self> {
        let fd = unsafe { kqueue() };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let queue = unsafe { OwnedFd::from_raw_fd(fd) };
        // Sleep until input or a signal; no idle redraw timer or signal handler.
        let watch = |ident: u64, filter| Kevent {
            ident,
            filter,
            flags: EV_ADD,
            ..Default::default()
        };
        let changes = [
            watch(input.as_raw_fd() as u64, EVFILT_READ),
            watch(SIGWINCH as u64, EVFILT_SIGNAL),
            watch(SIGHUP as u64, EVFILT_SIGNAL),
            watch(SIGTERM as u64, EVFILT_SIGNAL),
        ];
        let n = changes.len() as i32;
        if unsafe { kevent64(fd, changes.as_ptr(), n, ptr::null_mut(), 0, 0, ptr::null()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            queue,
            input,
            pending: vec![],
            paste: None,
            stopped: false,
            dispositions: [SIG_DFL; 2],
        })
    }
    pub fn resume(&mut self) -> io::Result<()> {
        ACTIVE.store(true, Ordering::SeqCst);
        stty(&["raw", "-echo"])?;
        output("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?2004h")
    }
    fn wait(&self, timeout: Option<&Timespec>) -> io::Result<Option<Kevent>> {
        let mut ev = Kevent::default();
        let timeout = timeout.map_or(ptr::null(), |t| t as *const _);
        loop {
            let fd = self.queue.as_raw_fd();
            match unsafe { kevent64(fd, ptr::null(), 0, &mut ev, 1, 0, timeout) } {
                n if n > 0 => return Ok(Some(ev)),
                0 => return Ok(None),
                _ => {
                    let e = io::Error::last_os_error();
                    if e.kind() != io::ErrorKind::Interrupted {
                        return Err(e);
                    }
                }
            }
        }
    }
    // True when more input is already queued, so an expensive redraw can wait for it.
    pub fn typeahead(&self) -> bool {
        let mut queued: i32 = 0;
        !self.pending.is_empty()
            || unsafe { ioctl(self.input.as_raw_fd(), FIONREAD, &mut queued) } == 0 && queued > 0
    }
    pub fn event(&mut self) -> io::Result<Event> {
        loop {
            if self.stopped {
                return Err(io::Error::other("stopped by signal"));
            }
            if self.paste.is_some() {
                self.absorb_paste()
            } else if let Some((event, used)) = parse(&self.pending) {
                self.pending.drain(..used);
                match event {
                    Event::Paste(text) => self.paste = Some(text),
                    event => return Ok(event),
                }
                continue;
            }
            // An incomplete sequence other than a paste's start is given up after ESC_WAIT,
            // so Option-[ and the like never swallow the next key.
            let incomplete = !self.pending.is_empty() && !self.pending.starts_with(PASTE_START);
            let timeout = (self.paste.is_some() || incomplete).then_some(&ESC_WAIT);
            let Some(ev) = self.wait(timeout)? else {
                return Ok(self.timed_out());
            };
            if ev.filter == EVFILT_SIGNAL {
                if ev.ident == SIGWINCH as u64 {
                    return Ok(Event::Resize);
                }
                self.stopped = true;
                continue;
            }
            let mut buf = [0; 4096];
            let n = self.input.read(&mut buf)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.pending.extend_from_slice(&buf[..n]);
        }
    }
    // Pasted data can itself contain the end marker. A terminal writes a paste all at once,
    // so input that follows the marker before ESC_WAIT of quiet is the rest of the paste:
    // text, never keystrokes. A partial UTF-8 char waits for its remaining bytes.
    fn absorb_paste(&mut self) {
        let Some(text) = &mut self.paste else {
            return;
        };
        let whole = match std::str::from_utf8(&self.pending) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => self.pending.len(),
        };
        text.push_str(&unbracket(&self.pending[..whole]));
        self.pending.drain(..whole);
    }
    // Input paused: a held paste is complete, and an incomplete sequence is given up.
    fn timed_out(&mut self) -> Event {
        if let Some(text) = self.paste.take() {
            return Event::Paste(text);
        }
        let lone_esc = self.pending == [27];
        self.pending.clear();
        if lone_esc { Event::Esc } else { Event::Other }
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = restore();
        for (sig, old) in STOP.into_iter().zip(self.dispositions) {
            unsafe { signal(sig, old) };
        }
    }
}

// The rest of a paste after an end marker inside it, as text without paste markers.
fn unbracket(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    [PASTE_START, PASTE_END]
        .iter()
        .fold(text.into_owned(), |text, marker| {
            text.replace(std::str::from_utf8(marker).unwrap(), "")
        })
}

// Returns the next event and bytes consumed, or None until more input arrives.
fn parse(buf: &[u8]) -> Option<(Event, usize)> {
    let &b = buf.first()?;
    Some(match b {
        27 => match buf.get(1)? {
            b'[' => {
                // An X10 mouse report: three raw bytes follow, whatever their values.
                if buf.get(2) == Some(&b'M') {
                    return buf.get(5).map(|_| (Event::Other, 6));
                }
                if let Some(body) = buf.strip_prefix(PASTE_START) {
                    let end = body.windows(PASTE_END.len()).position(|w| w == PASTE_END)?;
                    let text = String::from_utf8_lossy(&body[..end]).into_owned();
                    return Some((
                        Event::Paste(text),
                        PASTE_START.len() + end + PASTE_END.len(),
                    ));
                }
                let Some(len) = buf[2..].iter().position(|c| !(0x20..0x40).contains(c)) else {
                    return (buf.len() > 64).then_some((Event::Other, buf.len()));
                };
                let last = buf[2 + len];
                if (0x40..=0x7e).contains(&last) {
                    (sequence(&buf[2..=2 + len]), 3 + len)
                } else {
                    (Event::Other, 2 + len)
                }
            }
            b'O' => (sequence(buf.get(2..3)?), 3),
            27 => (Event::Esc, 1),
            _ => (Event::Other, 2),
        },
        b'\r' | b'\n' => (Event::Enter, 1),
        127 | 8 => (Event::Backspace, 1),
        3 | 4 => (Event::Interrupt, 1),
        12 => (Event::Redraw, 1),
        19 => (Event::Save, 1),
        21 => (Event::ClearLine, 1),
        1..=26 => (Event::Ctrl(char::from(b'a' + b - 1)), 1),
        32..=126 => (Event::Char(b as char), 1),
        0xc2..=0xf4 => {
            let n = match b {
                0xc2..0xe0 => 2,
                0xe0..0xf0 => 3,
                _ => 4,
            };
            if buf[1..].iter().take(n - 1).any(|c| c & 0xc0 != 0x80) {
                return Some((Event::Other, 1));
            }
            let decoded = std::str::from_utf8(buf.get(..n)?).ok();
            decoded
                .and_then(|s| s.chars().next())
                .map_or((Event::Other, 1), |c| (Event::Char(c), n))
        }
        _ => (Event::Other, 1),
    })
}
fn sequence(s: &[u8]) -> Event {
    match s {
        b"A" => Event::Up,
        b"B" => Event::Down,
        b"C" => Event::Right,
        b"D" => Event::Left,
        b"H" | b"1~" => Event::Home,
        b"F" | b"4~" => Event::End,
        b"3~" => Event::Delete,
        b"5~" => Event::PageUp,
        b"6~" => Event::PageDown,
        _ => {
            let Some((body, pressed)) = s.strip_prefix(b"<").and_then(|x| {
                let (&last, body) = x.split_last()?;
                Some((std::str::from_utf8(body).ok()?, last == b'M'))
            }) else {
                return Event::Other;
            };
            let mut v = body.split(';');
            match (
                v.next(),
                v.next().and_then(|s| s.parse::<u16>().ok()),
                v.next().and_then(|s| s.parse::<u16>().ok()),
                v.next(),
                pressed,
            ) {
                (Some(b), Some(x), Some(y), None, pressed) if x > 0 && y > 0 => {
                    let (x, y) = (x.into(), y.into());
                    match (b, pressed) {
                        ("0", true) => Event::Click(x, y),
                        ("32", true) => Event::Drag(x, y),
                        ("0", false) => Event::Release(x, y),
                        ("64", true) => Event::Up,
                        ("65", true) => Event::Down,
                        _ => Event::Other,
                    }
                }
                _ => Event::Other,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(chunks: &[&[u8]]) -> Vec<Event> {
        let mut pending = vec![];
        let mut events = vec![];
        for chunk in chunks {
            pending.extend_from_slice(chunk);
            while let Some((event, used)) = parse(&pending) {
                pending.drain(..used);
                events.push(event);
            }
        }
        assert!(pending.is_empty(), "left {pending:?}");
        events
    }

    #[test]
    fn reassembles_sequences_split_across_reads() {
        assert_eq!(
            feed(&[
                b"\x1b",
                b"[<0;1",
                b"2;7",
                b"M\x1b[<0;12;7m\x1b",
                b"[A",
                b"\x1bO",
                b"B"
            ]),
            [
                Event::Click(12, 7),
                Event::Release(12, 7),
                Event::Up,
                Event::Down
            ]
        );
        assert_eq!(
            feed(&[b"\x1b[<32;14;9M\x1b[<0;15;9m\x1b[<64;1;1M\x1b[<2;3;4M\x16"]),
            [
                Event::Drag(14, 9),
                Event::Release(15, 9),
                Event::Up,
                Event::Other,
                Event::Ctrl('v')
            ]
        );
        assert_eq!(feed(&[b"\x1b[3", b"~x"]), [Event::Delete, Event::Char('x')]);
        assert_eq!(
            feed(&[b"\x1b[5~\x1b[6", b"~"]),
            [Event::PageUp, Event::PageDown]
        );
        assert_eq!(parse(b"\x1b"), None);
        assert_eq!(parse(b"\x1b\x1b[A"), Some((Event::Esc, 1)));
        assert_eq!(parse(b"\x1bq"), Some((Event::Other, 2)));
        assert_eq!(parse(b"\x0c"), Some((Event::Redraw, 1)));
    }

    #[test]
    fn validates_utf8_without_waiting_on_bad_continuations() {
        assert_eq!(
            feed(&[b"\xc3", b"\xa9\xe2\x82", b"\xac"]),
            [Event::Char('é'), Event::Char('€')]
        );
        assert_eq!(feed(&[b"\xc3a"]), [Event::Other, Event::Char('a')]);
        assert_eq!(
            feed(&[b"\xe0\x80\x80"]),
            [Event::Other, Event::Other, Event::Other]
        );
        assert_eq!(parse(b"\xf0\x9f"), None);
    }

    #[test]
    fn paste_is_text_even_when_split() {
        assert_eq!(
            feed(&[b"\x1b[20", b"0~run\r", b"caf\xc3", b"\xa9\x1b[20", b"1~\r"]),
            [Event::Paste("run\rcafé".into()), Event::Enter]
        );
        assert_eq!(parse(b"\x1b[200~partial"), None);
    }

    #[test]
    fn x10_mouse_reports_are_ignored_whole() {
        // Press at column 1, row 81 ('q' is 32 + 81), then a real key.
        assert_eq!(
            feed(&[b"\x1b[M", b" !", b"q\x1b[M#qqx"]),
            [Event::Other, Event::Other, Event::Char('x')]
        );
        assert_eq!(parse(b"\x1b[M q"), None);
    }

    fn piped() -> (Terminal, io::PipeWriter) {
        let (reader, writer) = io::pipe().unwrap();
        let reader = File::from(OwnedFd::from(reader));
        (Terminal::reading(reader).unwrap(), writer)
    }

    #[test]
    fn incomplete_sequences_time_out_without_swallowing_the_next_key() {
        let (mut t, mut w) = piped();
        for (typed, event) in [
            (&b"\x1b"[..], Event::Esc),
            (b"\x1b[", Event::Other),
            (b"\x1bO", Event::Other),
            (b"\x1b[1;5", Event::Other),
            (b"\x1b[M ", Event::Other),
            (b"\xe2\x82", Event::Other),
        ] {
            w.write_all(typed).unwrap();
            assert_eq!(t.event().unwrap(), event, "{typed:?}");
            w.write_all(b"q").unwrap();
            assert_eq!(t.event().unwrap(), Event::Char('q'), "{typed:?}");
        }
    }

    #[test]
    fn input_soon_after_a_paste_end_is_pasted_text_not_keys() {
        let (mut t, mut w) = piped();
        // The pasted data holds an end marker, then keys that would run commands.
        w.write_all(b"\x1b[200~abc\x1b[201~q\x1b[A\r\x1b[201~")
            .unwrap();
        assert_eq!(t.event().unwrap(), Event::Paste("abcq\x1b[A\r".into()));
        let typing = std::thread::spawn(move || {
            let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
            // A slow paste never times out before its end marker.
            w.write_all(b"\x1b[200~par").unwrap();
            pause(100);
            w.write_all(b"t\x1b[201~i").unwrap();
            pause(5);
            w.write_all(b"al \xc3").unwrap();
            pause(5);
            w.write_all(b"\xa9").unwrap();
            pause(150);
            w.write_all(b"q").unwrap();
        });
        assert_eq!(t.event().unwrap(), Event::Paste("partial é".into()));
        assert_eq!(t.event().unwrap(), Event::Char('q'));
        typing.join().unwrap();
    }
}
