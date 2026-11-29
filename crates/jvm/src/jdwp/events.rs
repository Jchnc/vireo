//! The events a Java virtual machine sends: the ones that were asked for, and its own start
//! and end.

use super::Error;
use super::wire::{Location, ObjectId, Reader, Sizes, TypeId, Value};

/// How many threads an event stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suspend {
    /// None.
    None,
    /// Only the one the event is of.
    Thread,
    /// All of them.
    All,
}

impl Suspend {
    /// The byte that goes on the wire.
    pub fn byte(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Thread => 1,
            Self::All => 2,
        }
    }

    fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::None,
            1 => Self::Thread,
            _ => Self::All,
        }
    }
}

/// What happened.
#[derive(Debug, Clone, PartialEq)]
pub enum EventKind {
    /// The machine started, and waits for the debugger when it was told to.
    VmStart {
        /// The main thread.
        thread: ObjectId,
    },
    /// The machine ended.
    VmDeath,
    /// A thread reached a line it was told to stop at.
    Breakpoint {
        /// The thread.
        thread: ObjectId,
        /// The place.
        at: Location,
    },
    /// A thread finished a step.
    Step {
        /// The thread.
        thread: ObjectId,
        /// The place.
        at: Location,
    },
    /// An exception was thrown.
    Exception {
        /// The thread.
        thread: ObjectId,
        /// Where it was thrown.
        at: Location,
        /// The exception object.
        exception: ObjectId,
        /// Where it is caught, or `None` when nothing does.
        catch_at: Option<Location>,
    },
    /// A class was loaded.
    ClassPrepare {
        /// The thread that loaded it.
        thread: ObjectId,
        /// Whether it is a class (1), an interface (2) or an array (3).
        type_tag: u8,
        /// The class.
        type_id: TypeId,
        /// Its signature: `Lapp/Main;`.
        signature: String,
    },
    /// A method returned, with what it returned.
    MethodExit {
        /// The thread.
        thread: ObjectId,
        /// Where the method was left.
        at: Location,
        /// What it gave back.
        value: Value,
    },
    /// A thread began.
    ThreadStart(ObjectId),
    /// A thread ended.
    ThreadDeath(ObjectId),
    /// Something that was not asked for.
    Other(u8),
}

/// The events that came together, and what they stopped.
#[derive(Debug, Clone, PartialEq)]
pub struct EventSet {
    /// Which threads the machine stopped.
    pub suspend: Suspend,
    /// The events, each with the request that asked for it, or zero when it was nobody's.
    pub events: Vec<Event>,
    /// Whether the connection let the machine go on already, as it does for the events that
    /// come while the debugger has the program call a method.
    pub resumed: bool,
}

/// One event.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// The request that wanted it.
    pub request: i32,
    /// What it is.
    pub kind: EventKind,
}

impl EventKind {
    /// The thread the event happened in, when it has one.
    pub fn thread(&self) -> Option<ObjectId> {
        match self {
            Self::VmStart { thread }
            | Self::Breakpoint { thread, .. }
            | Self::Step { thread, .. }
            | Self::Exception { thread, .. }
            | Self::MethodExit { thread, .. }
            | Self::ClassPrepare { thread, .. }
            | Self::ThreadStart(thread)
            | Self::ThreadDeath(thread) => Some(*thread),
            Self::VmDeath | Self::Other(_) => None,
        }
    }
}

/// Reads the data of a composite event.
pub fn parse(data: &[u8], sizes: Sizes) -> Result<EventSet, Error> {
    let mut reader = Reader::new(data, sizes);
    let suspend = Suspend::from_byte(reader.u8()?);
    let count = reader.count()?;
    let mut events = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = reader.u8()?;
        let request = reader.i32()?;
        let kind = match kind {
            90 => EventKind::VmStart {
                thread: reader.object()?,
            },
            99 => EventKind::VmDeath,
            1 | 2 => {
                let thread = reader.object()?;
                let at = reader.location()?;
                if kind == 2 {
                    EventKind::Breakpoint { thread, at }
                } else {
                    EventKind::Step { thread, at }
                }
            }
            4 => {
                let thread = reader.object()?;
                let at = reader.location()?;
                let _tag = reader.u8()?;
                let exception = reader.object()?;
                let catch = reader.location()?;
                EventKind::Exception {
                    thread,
                    at,
                    exception,
                    catch_at: (catch.type_id != 0).then_some(catch),
                }
            }
            8 => {
                let thread = reader.object()?;
                let type_tag = reader.u8()?;
                let type_id = reader.type_id()?;
                let signature = reader.string()?;
                let _status = reader.i32()?;
                EventKind::ClassPrepare {
                    thread,
                    type_tag,
                    type_id,
                    signature,
                }
            }
            42 => EventKind::MethodExit {
                thread: reader.object()?,
                at: reader.location()?,
                value: reader.value()?,
            },
            6 => EventKind::ThreadStart(reader.object()?),
            7 => EventKind::ThreadDeath(reader.object()?),
            other => {
                // The others were not asked for, and their size is not known to skip them.
                events.push(Event {
                    request,
                    kind: EventKind::Other(other),
                });
                break;
            }
        };
        events.push(Event { request, kind });
    }
    Ok(EventSet {
        suspend,
        events,
        resumed: false,
    })
}

#[cfg(test)]
mod tests {
    use super::super::wire::Writer;
    use super::*;

    #[test]
    fn a_breakpoint_and_a_class_prepare_are_read_from_a_composite() {
        let at = Location {
            type_tag: 1,
            type_id: 4,
            method: 6,
            index: 12,
        };
        let mut writer = Writer::new(Sizes::default());
        writer.u8(2).count(2);
        writer.u8(2).i32(17).object(900).location(&at);
        writer
            .u8(8)
            .i32(3)
            .object(901)
            .u8(1)
            .type_id(55)
            .string("Lapp/Main;")
            .i32(7);
        let set = parse(&writer.finish(), Sizes::default()).expect("events");

        assert_eq!(set.suspend, Suspend::All);
        assert_eq!(
            set.events[0],
            Event {
                request: 17,
                kind: EventKind::Breakpoint { thread: 900, at }
            }
        );
        assert!(matches!(
            &set.events[1].kind,
            EventKind::ClassPrepare { type_id: 55, signature, .. } if signature == "Lapp/Main;"
        ));
    }

    #[test]
    fn a_method_that_returned_tells_what_it_gave_back() {
        let at = Location {
            type_tag: 1,
            type_id: 4,
            method: 6,
            index: 9,
        };
        let mut writer = Writer::new(Sizes::default());
        writer.u8(1).count(1);
        writer.u8(42).i32(8).object(900).location(&at);
        writer.u8(b'L').object(31);
        let set = parse(&writer.finish(), Sizes::default()).expect("events");
        assert_eq!(set.events[0].request, 8);
        assert_eq!(
            set.events[0].kind,
            EventKind::MethodExit {
                thread: 900,
                at,
                value: Value::Object(b'L', 31)
            }
        );
        assert_eq!(set.events[0].kind.thread(), Some(900));
    }

    #[test]
    fn an_exception_that_nothing_catches_has_no_catch_location() {
        let at = Location {
            type_tag: 1,
            type_id: 4,
            method: 6,
            index: 1,
        };
        let none = Location {
            type_tag: 1,
            type_id: 0,
            method: 0,
            index: 0,
        };
        let mut writer = Writer::new(Sizes::default());
        writer.u8(1).count(1);
        writer.u8(4).i32(2).object(5).location(&at);
        writer.u8(b'L').object(77).location(&none);
        let set = parse(&writer.finish(), Sizes::default()).expect("events");
        assert!(matches!(
            set.events[0].kind,
            EventKind::Exception {
                exception: 77,
                catch_at: None,
                ..
            }
        ));
        assert_eq!(set.suspend, Suspend::Thread);
    }
}
