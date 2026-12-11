//! A client of the Java Debug Wire Protocol, which every Java virtual machine speaks when it
//! is started with the `jdwp` agent: the same protocol that `jdb` and the debuggers of the
//! big Java editors use, over a plain socket.
//!
//! [`Connection`] sends commands and waits for their replies on the calling thread, while a
//! thread of its own reads what the machine sends: replies go to whoever waits for them, and
//! the events (a breakpoint was hit, a class was loaded) go to a channel the caller owns.

mod commands;
mod events;
mod wire;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

pub use commands::kind;
pub use commands::{
    ClassEntry, Field, InvokeOptions, LineTable, Method, Modifier, Slot, Step, VmInfo,
};
pub use events::{Event, EventKind, EventSet, Suspend};
pub use wire::{
    FieldId, FrameId, Location, MethodId, ObjectId, Reader, Sizes, TAG_ARRAY, TAG_OBJECT,
    TAG_STRING, TypeId, Value, Writer, is_primitive,
};

use thiserror::Error as ThisError;

/// What the machine says to open a connection, which the debugger says back.
const HANDSHAKE: &[u8] = b"JDWP-Handshake";

/// How long a command waits for its reply: a machine that is busy with a very long method
/// call may take a while, but not minutes.
const REPLY_TIMEOUT: Duration = Duration::from_secs(60);

/// Failure of a command, or of the connection.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
pub enum Error {
    /// The machine answered the command with an error code.
    #[error("{}", describe(*.0))]
    Vm(u16),
    /// The connection ended.
    #[error("the Java virtual machine ended")]
    Closed,
    /// The machine did not answer in time.
    #[error("the Java virtual machine did not answer")]
    Timeout,
    /// The machine sent something that is not the protocol, or could not be reached.
    #[error("{0}")]
    Protocol(String),
}

impl Error {
    /// The machine's error code, when this is one.
    pub fn code(&self) -> Option<u16> {
        match self {
            Self::Vm(code) => Some(*code),
            _ => None,
        }
    }
}

/// The error codes of the protocol that people can meet.
pub mod code {
    /// A thread of no such name, or one that has ended.
    pub const INVALID_THREAD: u16 = 10;
    /// The thread was not stopped by the debugger.
    pub const THREAD_NOT_SUSPENDED: u16 = 13;
    /// The type is not loaded far enough yet.
    pub const CLASS_NOT_PREPARED: u16 = 22;
    /// The object was collected, or never was.
    pub const INVALID_OBJECT: u16 = 20;
    /// The frame is gone: the thread went on.
    pub const INVALID_FRAME: u16 = 30;
    /// The class was compiled without the information asked for.
    pub const ABSENT_INFORMATION: u16 = 101;
    /// The machine has ended.
    pub const VM_DEAD: u16 = 112;
}

fn describe(code: u16) -> String {
    let what = match code {
        10 => "no such thread",
        13 => "the thread is not stopped",
        20 => "the object no longer exists",
        21 | 22 => "the class is not ready",
        23 => "no such method",
        24 => "no such location",
        30 => "the stack frame is gone",
        31 => "the stack has no more frames",
        32 => "this stack frame cannot be inspected",
        34 => "the types do not match",
        35 => "no such variable",
        41 => "not found",
        99 => "the virtual machine cannot do that",
        100 => "a null reference",
        101 => "the code has no debug information",
        112 => "the virtual machine has ended",
        113 => "the virtual machine failed",
        _ => "the virtual machine refused",
    };
    format!("{what} (JDWP {code})")
}

/// What the machine sent on its own.
#[derive(Debug)]
pub enum Incoming {
    /// A set of events.
    Events(EventSet),
    /// The connection ended.
    Closed,
}

type Reply = Result<Vec<u8>, u16>;

/// A connection to a Java virtual machine.
pub struct Connection {
    writer: Mutex<TcpStream>,
    next_id: AtomicU32,
    pending: Mutex<HashMap<u32, mpsc::Sender<Reply>>>,
    sizes: Mutex<Sizes>,
    closed: AtomicBool,
    /// The debugger has the program call a method: whatever stops it meanwhile is let go.
    invoking: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Connection {
    /// Connects to the machine that listens at `address`, and starts reading what it sends:
    /// the events go to `incoming`, which gets [`Incoming::Closed`] last.
    pub fn connect(
        address: SocketAddr,
        incoming: mpsc::Sender<Incoming>,
    ) -> Result<std::sync::Arc<Self>, Error> {
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))
            .map_err(|error| Error::Protocol(format!("cannot connect to {address}: {error}")))?;
        Self::start(stream, &address.to_string(), incoming)
    }

    /// Waits for a machine that was started to connect to `listener`, until it is `given_up`
    /// on or `wait` has passed, and starts reading what it sends. The machine is the one that
    /// connects, so no other program can take its place by being first to a port it is to
    /// listen on; a program that connects and does not speak the protocol is let go.
    pub fn accept(
        listener: &TcpListener,
        wait: Duration,
        mut given_up: impl FnMut() -> bool,
        incoming: &mpsc::Sender<Incoming>,
    ) -> Result<std::sync::Arc<Self>, Error> {
        let waiting =
            |what: &str| Error::Protocol(format!("{what} did not connect to the debugger"));
        listener
            .set_nonblocking(true)
            .map_err(|error| Error::Protocol(error.to_string()))?;
        let until = Instant::now() + wait;
        loop {
            match listener.accept() {
                Ok((stream, peer)) => {
                    stream.set_nonblocking(false).ok();
                    if let Ok(connection) = Self::start(stream, &peer.to_string(), incoming.clone())
                    {
                        return Ok(connection);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if given_up() || Instant::now() >= until {
                        return Err(waiting("The Java virtual machine"));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(error) => return Err(Error::Protocol(error.to_string())),
            }
        }
    }

    /// Shakes hands over `stream`, which leads to `peer`, and starts reading what comes.
    fn start(
        stream: TcpStream,
        peer: &str,
        incoming: mpsc::Sender<Incoming>,
    ) -> Result<std::sync::Arc<Self>, Error> {
        stream.set_nodelay(true).ok();
        let mut stream = stream;
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        stream
            .write_all(HANDSHAKE)
            .map_err(|error| Error::Protocol(error.to_string()))?;
        let mut answer = [0; HANDSHAKE.len()];
        stream
            .read_exact(&mut answer)
            .map_err(|error| Error::Protocol(format!("no handshake: {error}")))?;
        if answer != HANDSHAKE {
            return Err(Error::Protocol(format!("{peer} is not a JDWP port")));
        }
        stream.set_read_timeout(None).ok();
        let reader = stream
            .try_clone()
            .map_err(|error| Error::Protocol(error.to_string()))?;
        let connection = std::sync::Arc::new(Self {
            writer: Mutex::new(stream),
            next_id: AtomicU32::new(1),
            pending: Mutex::new(HashMap::new()),
            sizes: Mutex::new(Sizes::default()),
            closed: AtomicBool::new(false),
            invoking: AtomicBool::new(false),
        });
        let weak = std::sync::Arc::downgrade(&connection);
        std::thread::Builder::new()
            .name("jdwp-reader".to_owned())
            .spawn(move || read_packets(reader, &weak, &incoming))
            .map_err(|error| Error::Protocol(error.to_string()))?;
        Ok(connection)
    }

    /// The sizes of identifiers in use.
    pub fn sizes(&self) -> Sizes {
        *lock(&self.sizes)
    }

    fn set_sizes(&self, sizes: Sizes) {
        *lock(&self.sizes) = sizes;
    }

    /// A writer for the data of a command.
    pub fn writer(&self) -> Writer {
        Writer::new(self.sizes())
    }

    /// A reader of the data of a reply.
    pub fn reader<'a>(&self, data: &'a [u8]) -> Reader<'a> {
        Reader::new(data, self.sizes())
    }

    /// Whether the connection has ended.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Sends the command `command` of the set `set` with `data`, and waits for the reply's
    /// data.
    pub fn send(&self, set: u8, command: u8, data: &[u8]) -> Result<Vec<u8>, Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = mpsc::channel();
        lock(&self.pending).insert(id, sender);
        let length =
            u32::try_from(11 + data.len()).map_err(|_| Error::Protocol("too long".into()))?;
        let mut packet = Vec::with_capacity(11 + data.len());
        packet.extend_from_slice(&length.to_be_bytes());
        packet.extend_from_slice(&id.to_be_bytes());
        packet.extend_from_slice(&[0, set, command]);
        packet.extend_from_slice(data);
        let written = lock(&self.writer).write_all(&packet);
        if written.is_err() {
            lock(&self.pending).remove(&id);
            return Err(Error::Closed);
        }
        match receiver.recv_timeout(REPLY_TIMEOUT) {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(code)) => Err(Error::Vm(code)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                lock(&self.pending).remove(&id);
                Err(Error::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(Error::Closed),
        }
    }

    /// Says that the debugger has the program call a method, which lets go of whatever stops
    /// the program until it says it does not: a breakpoint inside the method would wait
    /// for ever for the debugger, which waits for the method.
    pub(crate) fn set_invoking(&self, invoking: bool) {
        self.invoking.store(invoking, Ordering::SeqCst);
    }

    /// Lets the machine go on, as the stop of `set` held it, without waiting for the reply.
    fn release(&self, set: &EventSet) {
        let (command_set, command, data) = match set.suspend {
            Suspend::None => return,
            Suspend::All => (1, 9, Vec::new()),
            Suspend::Thread => {
                let Some(thread) = set.events.iter().find_map(|event| event.kind.thread()) else {
                    return;
                };
                let mut writer = self.writer();
                writer.object(thread);
                (11, 3, writer.finish())
            }
        };
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let mut packet = Vec::with_capacity(11 + data.len());
        packet.extend_from_slice(&u32::try_from(11 + data.len()).unwrap_or(11).to_be_bytes());
        packet.extend_from_slice(&id.to_be_bytes());
        packet.extend_from_slice(&[0, command_set, command]);
        packet.extend_from_slice(&data);
        let _ = lock(&self.writer).write_all(&packet);
    }

    /// Ends the connection, which the machine takes as the debugger leaving.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = lock(&self.writer).shutdown(std::net::Shutdown::Both);
        lock(&self.pending).clear();
    }
}

/// Reads packets until the connection ends: replies go to the command that waits for them,
/// the machine's own commands (the events) to `incoming`.
fn read_packets(
    mut stream: TcpStream,
    connection: &std::sync::Weak<Connection>,
    incoming: &mpsc::Sender<Incoming>,
) {
    loop {
        let mut header = [0; 11];
        if stream.read_exact(&mut header).is_err() {
            break;
        }
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let id = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
        let flags = header[8];
        let mut data = vec![0; length.saturating_sub(11)];
        if stream.read_exact(&mut data).is_err() {
            break;
        }
        let Some(connection) = connection.upgrade() else {
            return;
        };
        if flags & 0x80 != 0 {
            let code = u16::from_be_bytes([header[9], header[10]]);
            let reply = if code == 0 { Ok(data) } else { Err(code) };
            if let Some(waiting) = lock(&connection.pending).remove(&id) {
                let _ = waiting.send(reply);
            }
        } else if header[9] == 64 && header[10] == 100 {
            match events::parse(&data, connection.sizes()) {
                Ok(mut set) => {
                    if connection.invoking.load(Ordering::SeqCst) && set.suspend != Suspend::None {
                        connection.release(&set);
                        set.events
                            .retain(|event| matches!(event.kind, EventKind::ClassPrepare { .. }));
                        set.resumed = true;
                        if set.events.is_empty() {
                            continue;
                        }
                    }
                    if incoming.send(Incoming::Events(set)).is_err() {
                        return;
                    }
                }
                Err(error) => tracing::warn!(%error, "an event of the Java machine was not read"),
            }
        }
    }
    if let Some(connection) = connection.upgrade() {
        connection.closed.store(true, Ordering::SeqCst);
        lock(&connection.pending).clear();
    }
    let _ = incoming.send(Incoming::Closed);
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    /// A machine that answers the handshake and then what `script` does with the stream.
    fn machine(script: impl FnOnce(TcpStream) + Send + 'static) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("an address");
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a client");
            let mut hello = [0; HANDSHAKE.len()];
            stream.read_exact(&mut hello).expect("the handshake");
            stream.write_all(HANDSHAKE).expect("the answer");
            script(stream);
        });
        address
    }

    fn reply(stream: &mut TcpStream, id: u32, code: u16, data: &[u8]) {
        let mut packet = Vec::new();
        packet.extend_from_slice(&u32::try_from(11 + data.len()).expect("short").to_be_bytes());
        packet.extend_from_slice(&id.to_be_bytes());
        packet.push(0x80);
        packet.extend_from_slice(&code.to_be_bytes());
        packet.extend_from_slice(data);
        stream.write_all(&packet).expect("a reply");
    }

    /// The id, the set and the command of the packet that comes next.
    fn read_command(stream: &mut TcpStream) -> (u32, u8, u8) {
        let mut header = [0; 11];
        stream.read_exact(&mut header).expect("a command");
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let mut rest = vec![0; length - 11];
        stream.read_exact(&mut rest).expect("its data");
        (
            u32::from_be_bytes([header[4], header[5], header[6], header[7]]),
            header[9],
            header[10],
        )
    }

    #[test]
    fn a_command_waits_for_its_reply_and_a_code_is_an_error() {
        let address = machine(|mut stream| {
            let (id, set, command) = read_command(&mut stream);
            assert_eq!((set, command), (1, 4));
            reply(&mut stream, id, 0, &[0, 0, 0, 0]);
            let (id, ..) = read_command(&mut stream);
            reply(&mut stream, id, 112, &[]);
            std::thread::sleep(Duration::from_millis(100));
        });
        let (sender, receiver) = mpsc::channel();
        let connection = Connection::connect(address, sender).expect("connects");

        let threads = connection.send(1, 4, &[]).expect("a reply");
        assert_eq!(threads, [0, 0, 0, 0]);
        let error = connection.send(1, 4, &[]).expect_err("an error");
        assert_eq!(error.code(), Some(code::VM_DEAD));
        // The machine going away ends the connection and says so.
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(2)),
            Ok(Incoming::Closed)
        ));
        assert_eq!(connection.send(1, 4, &[]), Err(Error::Closed));
    }

    #[test]
    fn something_that_does_not_answer_the_handshake_is_not_a_machine() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("an address");
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a client");
            let mut hello = [0; HANDSHAKE.len()];
            stream.read_exact(&mut hello).expect("the handshake");
            stream.write_all(b"HTTP/1.1 400 Bad").expect("an answer");
        });
        let (sender, _receiver) = mpsc::channel();
        let error = Connection::connect(address, sender).err().expect("refused");
        assert!(matches!(error, Error::Protocol(_)), "{error}");
    }

    /// A machine that connects to `address` and shakes hands, as one that was started to
    /// connect back does.
    fn connects_to(address: SocketAddr, first: &'static [u8]) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).expect("the debugger");
            stream.write_all(first).expect("a hello");
            let mut hello = [0; HANDSHAKE.len()];
            let answered = stream.read_exact(&mut hello).is_ok() && hello == *HANDSHAKE;
            if answered && first == HANDSHAKE {
                let (id, ..) = read_command(&mut stream);
                reply(&mut stream, id, 0, &[7]);
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    }

    #[test]
    fn the_machine_that_connects_back_is_the_one_that_is_waited_for() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("an address");
        // Whatever gets to the port first without speaking the protocol is let go.
        let stranger = connects_to(address, b"GET / HTTP/1.1 ");
        let machine = connects_to(address, HANDSHAKE);
        let (sender, _receiver) = mpsc::channel();
        let connection =
            Connection::accept(&listener, Duration::from_secs(5), || false, &sender).expect("it");
        assert_eq!(connection.send(1, 4, &[]).expect("a reply"), [7]);
        // A stranger that was not reached is let go with the port.
        drop(listener);
        stranger.join().expect("done");
        machine.join().expect("done");
    }

    #[test]
    fn waiting_for_a_machine_ends_when_it_is_given_up_on_or_late() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let (sender, _receiver) = mpsc::channel();
        let error = Connection::accept(&listener, Duration::from_secs(30), || true, &sender)
            .err()
            .expect("given up");
        assert!(matches!(error, Error::Protocol(_)), "{error}");
        let error = Connection::accept(&listener, Duration::from_millis(50), || false, &sender)
            .err()
            .expect("late");
        assert!(matches!(error, Error::Protocol(_)), "{error}");
    }
}
