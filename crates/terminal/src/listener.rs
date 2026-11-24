use std::borrow::Cow;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoopSender, Msg};
use alacritty_terminal::vte::ansi::Rgb;

use crate::program::Program;

/// What the terminal tells its owner. Delivered on the thread that produced
/// it, so handlers must be quick and must not call back into the
/// [`Terminal`](crate::Terminal): they are for waking the UI up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// New output is ready to draw. Coalesced: after one `Wakeup`, the next
    /// only arrives once [`Terminal::snapshot`](crate::Terminal::snapshot)
    /// has been called.
    Wakeup,
    /// The program set the window title.
    Title(String),
    /// The program asked for the default title again.
    ResetTitle,
    /// The program rang the bell.
    Bell,
    /// The program asked to store text in the clipboard (OSC 52).
    ClipboardStore(String),
    /// The shell process ended, with its exit code when known. The screen
    /// holds the final output; redraw it.
    Exited(Option<i32>),
}

pub(crate) type Callback = Box<dyn Fn(TerminalEvent) + Send>;

/// Answers for color queries until the UI reports its theme with
/// `set_default_colors`.
const FALLBACK_FOREGROUND: Rgb = Rgb {
    r: 0xd4,
    g: 0xd4,
    b: 0xd4,
};
const FALLBACK_BACKGROUND: Rgb = Rgb {
    r: 0x1e,
    g: 0x1e,
    b: 0x1e,
};

#[derive(Clone, Copy)]
enum ExitState {
    Running,
    /// The code is `None` when it could not be determined.
    Exited(Option<i32>),
}

/// State shared between the UI thread, the I/O loop thread and the emulator.
pub(crate) struct Shared {
    callback: Mutex<Callback>,
    wakeup_pending: AtomicBool,
    title: Mutex<Option<String>>,
    child_status: Mutex<Option<ExitStatus>>,
    exit: Mutex<ExitState>,
    window_size: Mutex<WindowSize>,
    default_colors: Mutex<(Rgb, Rgb)>,
    sender: Mutex<Option<EventLoopSender>>,
    /// Where input goes when the program is not on a pseudo-terminal of this machine.
    link: Mutex<Option<Arc<dyn Program>>>,
    captured: Mutex<Vec<u8>>,
}

/// A poisoned lock only means a handler panicked; the data is still usable.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub(crate) fn new(callback: Callback, window_size: WindowSize) -> Self {
        Self {
            callback: Mutex::new(callback),
            wakeup_pending: AtomicBool::new(false),
            title: Mutex::new(None),
            child_status: Mutex::new(None),
            exit: Mutex::new(ExitState::Running),
            window_size: Mutex::new(window_size),
            default_colors: Mutex::new((FALLBACK_FOREGROUND, FALLBACK_BACKGROUND)),
            sender: Mutex::new(None),
            link: Mutex::new(None),
            captured: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn emit(&self, event: TerminalEvent) {
        (lock(&self.callback))(event);
    }

    /// Lets the next `Wakeup` through; called when the UI takes a snapshot.
    pub(crate) fn acknowledge_wakeup(&self) {
        self.wakeup_pending.store(false, Ordering::Release);
    }

    /// Where input goes: the loop of the shell that runs now.
    pub(crate) fn set_sender(&self, sender: EventLoopSender) {
        *lock(&self.sender) = Some(sender);
    }

    /// Where input goes: the program a link leads to.
    pub(crate) fn set_link(&self, link: Arc<dyn Program>) {
        *lock(&self.link) = Some(link);
    }

    /// Forgets the ended shell, before another one takes its place.
    pub(crate) fn reset_for_new_shell(&self) {
        *lock(&self.exit) = ExitState::Running;
        *lock(&self.child_status) = None;
        *lock(&self.title) = None;
        self.acknowledge_wakeup();
    }

    /// Sends bytes to the shell, or keeps them when there is no shell
    /// (headless terminals), so tests can look at what would have been sent.
    pub(crate) fn write(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        match &*lock(&self.sender) {
            Some(sender) => {
                // The loop only goes away on shutdown, when input is moot.
                let _ = sender.send(Msg::Input(Cow::Owned(bytes)));
            }
            None => match &*lock(&self.link) {
                Some(link) => link.send(&bytes),
                None => lock(&self.captured).extend_from_slice(&bytes),
            },
        }
    }

    pub(crate) fn take_captured(&self) -> Vec<u8> {
        std::mem::take(&mut *lock(&self.captured))
    }

    pub(crate) fn title(&self) -> Option<String> {
        lock(&self.title).clone()
    }

    pub(crate) fn exit_code(&self) -> Option<i32> {
        match *lock(&self.exit) {
            ExitState::Running => None,
            ExitState::Exited(code) => Some(code.unwrap_or(-1)),
        }
    }

    /// Records the end of the process. Returns `false` if it was already recorded.
    pub(crate) fn mark_exited(&self, code: Option<i32>) -> bool {
        let mut exit = lock(&self.exit);
        if matches!(*exit, ExitState::Exited(_)) {
            return false;
        }
        *exit = ExitState::Exited(code);
        true
    }

    pub(crate) fn window_size(&self) -> WindowSize {
        *lock(&self.window_size)
    }

    pub(crate) fn set_window_size(&self, size: WindowSize) {
        *lock(&self.window_size) = size;
    }

    pub(crate) fn set_default_colors(&self, foreground: Rgb, background: Rgb) {
        *lock(&self.default_colors) = (foreground, background);
    }

    fn color(&self, index: usize) -> Rgb {
        let (foreground, background) = *lock(&self.default_colors);
        match index {
            0..=255 => palette(index),
            257 => background,
            _ => foreground,
        }
    }
}

/// The emulator's handle on the outside world.
#[derive(Clone)]
pub(crate) struct Proxy(pub(crate) Arc<Shared>);

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        let shared = &self.0;
        match event {
            Event::Wakeup => {
                if !shared.wakeup_pending.swap(true, Ordering::AcqRel) {
                    shared.emit(TerminalEvent::Wakeup);
                }
            }
            Event::Title(title) => {
                *lock(&shared.title) = Some(title.clone());
                shared.emit(TerminalEvent::Title(title));
            }
            Event::ResetTitle => {
                *lock(&shared.title) = None;
                shared.emit(TerminalEvent::ResetTitle);
            }
            Event::Bell => shared.emit(TerminalEvent::Bell),
            Event::ClipboardStore(_, text) => shared.emit(TerminalEvent::ClipboardStore(text)),
            Event::PtyWrite(text) => shared.write(text.into_bytes()),
            Event::TextAreaSizeRequest(format) => {
                shared.write(format(shared.window_size()).into_bytes());
            }
            Event::ColorRequest(index, format) => {
                shared.write(format(shared.color(index)).into_bytes());
            }
            // The status arrives first; `Exit` follows once the output has been drained.
            Event::ChildExit(status) => {
                *lock(&shared.child_status) = Some(status);
                // ConPTY flushes the last output a few milliseconds after the
                // process ends, and the loop drains the pipe right after this
                // event; without a pause a short command loses its final lines.
                #[cfg(windows)]
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Event::Exit => {
                let code = lock(&shared.child_status).take().map(exit_code);
                if shared.mark_exited(code) {
                    shared.emit(TerminalEvent::Exited(code));
                }
            }
            // Pasting from the clipboard via OSC 52 is off, and the UI owns
            // mouse cursor and blink timing.
            Event::ClipboardLoad(..) | Event::MouseCursorDirty | Event::CursorBlinkingChange => {}
        }
    }
}

fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        // The shell died from a signal; report it the way shells do.
        status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal))
            .unwrap_or(-1)
    }
    #[cfg(not(unix))]
    {
        status.code().unwrap_or(-1)
    }
}

/// xterm's default palette, for programs that query a color.
fn palette(index: usize) -> Rgb {
    const ANSI: [(u8, u8, u8); 16] = [
        (0x00, 0x00, 0x00),
        (0xcd, 0x31, 0x31),
        (0x0d, 0xbc, 0x79),
        (0xe5, 0xe5, 0x10),
        (0x24, 0x72, 0xc8),
        (0xbc, 0x3f, 0xbc),
        (0x11, 0xa8, 0xcd),
        (0xe5, 0xe5, 0xe5),
        (0x66, 0x66, 0x66),
        (0xf1, 0x4c, 0x4c),
        (0x23, 0xd1, 0x8b),
        (0xf5, 0xf5, 0x43),
        (0x3b, 0x8e, 0xea),
        (0xd6, 0x70, 0xd6),
        (0x29, 0xb8, 0xdb),
        (0xff, 0xff, 0xff),
    ];
    let level = |step: usize| {
        if step == 0 {
            0
        } else {
            u8::try_from(55 + 40 * step).unwrap_or(255)
        }
    };
    match index {
        0..=15 => {
            let (r, g, b) = ANSI[index];
            Rgb { r, g, b }
        }
        16..=231 => {
            let cube = index - 16;
            Rgb {
                r: level(cube / 36),
                g: level(cube / 6 % 6),
                b: level(cube % 6),
            }
        }
        _ => {
            let gray = u8::try_from(8 + 10 * (index - 232)).unwrap_or(255);
            Rgb {
                r: gray,
                g: gray,
                b: gray,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_matches_xterm_cube_and_ramp() {
        assert_eq!(palette(16), Rgb { r: 0, g: 0, b: 0 });
        assert_eq!(palette(21), Rgb { r: 0, g: 0, b: 255 });
        assert_eq!(palette(196), Rgb { r: 255, g: 0, b: 0 });
        assert_eq!(
            palette(231),
            Rgb {
                r: 255,
                g: 255,
                b: 255
            }
        );
        assert_eq!(palette(232), Rgb { r: 8, g: 8, b: 8 });
        assert_eq!(
            palette(255),
            Rgb {
                r: 238,
                g: 238,
                b: 238
            }
        );
    }
}
