//! The commands of the protocol that a debugger needs, as methods of [`Connection`].

use super::events::Suspend;
use super::wire::{FieldId, FrameId, Location, MethodId, ObjectId, Sizes, TypeId, Value};
use super::{Connection, Error};

/// What the machine says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmInfo {
    /// Its description, which has the version of Java.
    pub description: String,
    /// The version of Java, as `java.version` has it.
    pub version: String,
}

/// A loaded type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassEntry {
    /// Whether it is a class (1), an interface (2) or an array (3).
    pub type_tag: u8,
    /// The type.
    pub id: TypeId,
    /// Its signature: `Lapp/Main;`.
    pub signature: String,
    /// Whether it is ready to run: loaded, linked and initialized.
    pub prepared: bool,
}

/// A method of a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    /// The method.
    pub id: MethodId,
    /// Its name; `<init>` for a constructor.
    pub name: String,
    /// Its signature: `(I)V`.
    pub signature: String,
    /// Its modifiers.
    pub modifiers: i32,
}

impl Method {
    /// Whether it is static.
    pub fn is_static(&self) -> bool {
        self.modifiers & 0x0008 != 0
    }
}

/// A field of a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The field.
    pub id: FieldId,
    /// Its name.
    pub name: String,
    /// Its signature: `I`, `Ljava/lang/String;`.
    pub signature: String,
    /// Its modifiers.
    pub modifiers: i32,
}

impl Field {
    /// Whether it is static.
    pub fn is_static(&self) -> bool {
        self.modifiers & 0x0008 != 0
    }

    /// Whether the compiler made it up.
    pub fn is_synthetic(&self) -> bool {
        self.modifiers & 0x1000 != 0
    }
}

/// The lines of a method: which instruction begins each.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineTable {
    /// The first instruction.
    pub start: u64,
    /// The last instruction.
    pub end: u64,
    /// The index of each line's first instruction, and the line, from one.
    pub lines: Vec<(u64, i32)>,
}

impl LineTable {
    /// The line of the instruction at `index`, which is the one that began last before it.
    pub fn line_at(&self, index: u64) -> Option<i32> {
        self.lines
            .iter()
            .filter(|(start, _)| *start <= index)
            .max_by_key(|(start, _)| *start)
            .map(|(_, line)| *line)
    }
}

/// A variable of a method, which holds its value in a slot of the frame while the code is
/// between two instructions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// Where its scope begins.
    pub first: u64,
    /// How many instructions the scope spans.
    pub length: u64,
    /// The name.
    pub name: String,
    /// The signature of its type.
    pub signature: String,
    /// The slot of the frame.
    pub slot: i32,
}

impl Slot {
    /// Whether the variable is in scope at the instruction `index`.
    pub fn covers(&self, index: u64) -> bool {
        self.first <= index && index < self.first + self.length
    }
}

/// How a step goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// To the next line, going into calls.
    Into,
    /// To the next line in this method.
    Over,
    /// Until the method returns.
    Out,
}

/// A condition of an event request.
#[derive(Debug, Clone, PartialEq)]
pub enum Modifier {
    /// It is dropped after this many events.
    Count(i32),
    /// Only this thread's.
    Thread(ObjectId),
    /// Only code of this class.
    ClassOnly(TypeId),
    /// Only code of a class whose name matches the pattern, which may start or end with `*`.
    ClassMatch(String),
    /// Not code of a class whose name matches.
    ClassExclude(String),
    /// Only at this place.
    Location(Location),
    /// Only code that runs in this object, as its `this`.
    InstanceOnly(ObjectId),
    /// Only exceptions of this class (zero is any), when caught and when not.
    Exception {
        /// The class.
        class: TypeId,
        /// Whether a caught one counts.
        caught: bool,
        /// Whether an uncaught one counts.
        uncaught: bool,
    },
    /// A step of this thread.
    Step {
        /// The thread.
        thread: ObjectId,
        /// How it goes.
        step: Step,
    },
    /// Only classes whose source file's name matches.
    SourceName(String),
}

/// How a method is called in the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvokeOptions {
    /// Only the thread that calls runs, the others stay stopped.
    pub single_threaded: bool,
    /// The method of the object's own class is called even when it is overridden.
    pub non_virtual: bool,
}

impl InvokeOptions {
    fn bits(self) -> i32 {
        i32::from(self.single_threaded) | (i32::from(self.non_virtual) << 1)
    }
}

impl Default for InvokeOptions {
    fn default() -> Self {
        Self {
            single_threaded: true,
            non_virtual: false,
        }
    }
}

const VM: u8 = 1;
const REFERENCE_TYPE: u8 = 2;
const CLASS_TYPE: u8 = 3;
const ARRAY_TYPE: u8 = 4;
const METHOD: u8 = 6;
const OBJECT: u8 = 9;
const STRING: u8 = 10;
const THREAD: u8 = 11;
const ARRAY: u8 = 13;
const EVENT_REQUEST: u8 = 15;
const STACK_FRAME: u8 = 16;

impl Connection {
    /// Learns how wide identifiers are, which has to come before anything else.
    pub fn learn_sizes(&self) -> Result<Sizes, Error> {
        let data = self.send(VM, 7, &[])?;
        let mut reader = self.reader(&data);
        let sizes = Sizes {
            field: reader.count()?,
            method: reader.count()?,
            object: reader.count()?,
            type_id: reader.count()?,
            frame: reader.count()?,
        };
        self.set_sizes(sizes);
        Ok(sizes)
    }

    /// The version of the machine.
    pub fn version(&self) -> Result<VmInfo, Error> {
        let data = self.send(VM, 1, &[])?;
        let mut reader = self.reader(&data);
        let description = reader.string()?;
        let (_major, _minor) = (reader.i32()?, reader.i32()?);
        Ok(VmInfo {
            description,
            version: reader.string()?,
        })
    }

    /// Every thread.
    pub fn all_threads(&self) -> Result<Vec<ObjectId>, Error> {
        let data = self.send(VM, 4, &[])?;
        let mut reader = self.reader(&data);
        (0..reader.count()?).map(|_| reader.object()).collect()
    }

    /// Stops every thread.
    pub fn suspend_all(&self) -> Result<(), Error> {
        self.send(VM, 8, &[]).map(drop)
    }

    /// Lets every thread go on, as many times as they were stopped.
    pub fn resume_all(&self) -> Result<(), Error> {
        self.send(VM, 9, &[]).map(drop)
    }

    /// Ends the program with `code`.
    pub fn exit(&self, code: i32) -> Result<(), Error> {
        let mut writer = self.writer();
        writer.i32(code);
        self.send(VM, 10, &writer.finish()).map(drop)
    }

    /// Makes a string in the machine.
    pub fn create_string(&self, text: &str) -> Result<ObjectId, Error> {
        let mut writer = self.writer();
        writer.string(text);
        let data = self.send(VM, 11, &writer.finish())?;
        self.reader(&data).object()
    }

    /// The types whose signature is `signature`.
    pub fn classes_by_signature(&self, signature: &str) -> Result<Vec<ClassEntry>, Error> {
        let mut writer = self.writer();
        writer.string(signature);
        let data = self.send(VM, 2, &writer.finish())?;
        let mut reader = self.reader(&data);
        let count = reader.count()?;
        (0..count)
            .map(|_| {
                let type_tag = reader.u8()?;
                let id = reader.type_id()?;
                let status = reader.i32()?;
                Ok(ClassEntry {
                    type_tag,
                    id,
                    signature: signature.to_owned(),
                    prepared: status & 2 != 0,
                })
            })
            .collect()
    }

    /// Every type that is loaded.
    pub fn all_classes(&self) -> Result<Vec<ClassEntry>, Error> {
        let data = self.send(VM, 20, &[])?;
        let mut reader = self.reader(&data);
        let count = reader.count()?;
        (0..count)
            .map(|_| {
                let type_tag = reader.u8()?;
                let id = reader.type_id()?;
                let signature = reader.string()?;
                let _generic = reader.string()?;
                let status = reader.i32()?;
                Ok(ClassEntry {
                    type_tag,
                    id,
                    signature,
                    prepared: status & 2 != 0,
                })
            })
            .collect()
    }

    /// Replaces the code of loaded classes with new bytes, the way hot code replace does.
    pub fn redefine_classes(&self, classes: &[(TypeId, Vec<u8>)]) -> Result<(), Error> {
        let mut writer = self.writer();
        writer.count(classes.len());
        for (id, bytes) in classes {
            writer.type_id(*id).count(bytes.len()).raw(bytes);
        }
        self.send(VM, 18, &writer.finish()).map(drop)
    }

    fn type_command(&self, set: u8, command: u8, id: TypeId) -> Result<Vec<u8>, Error> {
        let mut writer = self.writer();
        writer.type_id(id);
        self.send(set, command, &writer.finish())
    }

    /// The signature of a type.
    pub fn signature(&self, id: TypeId) -> Result<String, Error> {
        let data = self.type_command(REFERENCE_TYPE, 1, id)?;
        self.reader(&data).string()
    }

    /// The name of the source file a type was compiled from.
    pub fn source_file(&self, id: TypeId) -> Result<String, Error> {
        let data = self.type_command(REFERENCE_TYPE, 7, id)?;
        self.reader(&data).string()
    }

    /// The methods of a type, those it inherits not among them.
    pub fn methods(&self, id: TypeId) -> Result<Vec<Method>, Error> {
        let data = self.type_command(REFERENCE_TYPE, 5, id)?;
        let mut reader = self.reader(&data);
        let count = reader.count()?;
        (0..count)
            .map(|_| {
                Ok(Method {
                    id: reader.method()?,
                    name: reader.string()?,
                    signature: reader.string()?,
                    modifiers: reader.i32()?,
                })
            })
            .collect()
    }

    /// The fields of a type, those it inherits not among them.
    pub fn fields(&self, id: TypeId) -> Result<Vec<Field>, Error> {
        let data = self.type_command(REFERENCE_TYPE, 4, id)?;
        let mut reader = self.reader(&data);
        let count = reader.count()?;
        (0..count)
            .map(|_| {
                Ok(Field {
                    id: reader.field()?,
                    name: reader.string()?,
                    signature: reader.string()?,
                    modifiers: reader.i32()?,
                })
            })
            .collect()
    }

    /// The interfaces a type implements directly.
    pub fn interfaces(&self, id: TypeId) -> Result<Vec<TypeId>, Error> {
        let data = self.type_command(REFERENCE_TYPE, 10, id)?;
        let mut reader = self.reader(&data);
        (0..reader.count()?).map(|_| reader.type_id()).collect()
    }

    /// The class a class extends; zero for `Object`.
    pub fn superclass(&self, id: TypeId) -> Result<TypeId, Error> {
        let data = self.type_command(CLASS_TYPE, 1, id)?;
        self.reader(&data).type_id()
    }

    /// The values of the static `fields` of a type.
    pub fn static_values(&self, id: TypeId, fields: &[FieldId]) -> Result<Vec<Value>, Error> {
        let mut writer = self.writer();
        writer.type_id(id).count(fields.len());
        for field in fields {
            writer.field(*field);
        }
        let data = self.send(REFERENCE_TYPE, 6, &writer.finish())?;
        let mut reader = self.reader(&data);
        (0..reader.count()?).map(|_| reader.value()).collect()
    }

    /// Changes the value of a static field.
    pub fn set_static_value(&self, id: TypeId, field: FieldId, value: &Value) -> Result<(), Error> {
        let mut writer = self.writer();
        writer.type_id(id).count(1).field(field).untagged(value);
        self.send(CLASS_TYPE, 2, &writer.finish()).map(drop)
    }

    /// Which instructions begin which lines of a method.
    pub fn line_table(&self, class: TypeId, method: MethodId) -> Result<LineTable, Error> {
        let mut writer = self.writer();
        writer.type_id(class).method(method);
        let data = self.send(METHOD, 1, &writer.finish())?;
        let mut reader = self.reader(&data);
        let start = u64::try_from(reader.i64()?).unwrap_or(0);
        let end = u64::try_from(reader.i64()?).unwrap_or(0);
        let count = reader.count()?;
        let lines = (0..count)
            .map(|_| {
                let index = u64::try_from(reader.i64()?).unwrap_or(0);
                Ok((index, reader.i32()?))
            })
            .collect::<Result<_, Error>>()?;
        Ok(LineTable { start, end, lines })
    }

    /// The variables of a method that the compiler kept the names of.
    pub fn variable_table(&self, class: TypeId, method: MethodId) -> Result<Vec<Slot>, Error> {
        let mut writer = self.writer();
        writer.type_id(class).method(method);
        let data = self.send(METHOD, 2, &writer.finish())?;
        let mut reader = self.reader(&data);
        let _arguments = reader.i32()?;
        let count = reader.count()?;
        (0..count)
            .map(|_| {
                Ok(Slot {
                    first: u64::try_from(reader.i64()?).unwrap_or(0),
                    name: reader.string()?,
                    signature: reader.string()?,
                    length: u64::try_from(reader.i32()?).unwrap_or(0),
                    slot: reader.i32()?,
                })
            })
            .collect()
    }

    /// The type of an object: its tag and the type.
    pub fn object_type(&self, object: ObjectId) -> Result<(u8, TypeId), Error> {
        let mut writer = self.writer();
        writer.object(object);
        let data = self.send(OBJECT, 1, &writer.finish())?;
        let mut reader = self.reader(&data);
        Ok((reader.u8()?, reader.type_id()?))
    }

    /// The values of the `fields` of an object.
    pub fn object_values(&self, object: ObjectId, fields: &[FieldId]) -> Result<Vec<Value>, Error> {
        let mut writer = self.writer();
        writer.object(object).count(fields.len());
        for field in fields {
            writer.field(*field);
        }
        let data = self.send(OBJECT, 2, &writer.finish())?;
        let mut reader = self.reader(&data);
        (0..reader.count()?).map(|_| reader.value()).collect()
    }

    /// Changes the value of a field of an object.
    pub fn set_object_value(
        &self,
        object: ObjectId,
        field: FieldId,
        value: &Value,
    ) -> Result<(), Error> {
        let mut writer = self.writer();
        writer.object(object).count(1).field(field).untagged(value);
        self.send(OBJECT, 3, &writer.finish()).map(drop)
    }

    /// The characters of a string.
    pub fn string_value(&self, string: ObjectId) -> Result<String, Error> {
        let mut writer = self.writer();
        writer.object(string);
        let data = self.send(STRING, 1, &writer.finish())?;
        self.reader(&data).string()
    }

    /// The name of a thread.
    pub fn thread_name(&self, thread: ObjectId) -> Result<String, Error> {
        let mut writer = self.writer();
        writer.object(thread);
        let data = self.send(THREAD, 1, &writer.finish())?;
        self.reader(&data).string()
    }

    /// Whether the debugger has stopped a thread.
    pub fn is_suspended(&self, thread: ObjectId) -> Result<bool, Error> {
        let mut writer = self.writer();
        writer.object(thread);
        let data = self.send(THREAD, 4, &writer.finish())?;
        let mut reader = self.reader(&data);
        let _status = reader.i32()?;
        Ok(reader.i32()? & 1 != 0)
    }

    /// Lets one thread go on, once.
    pub fn resume_thread(&self, thread: ObjectId) -> Result<(), Error> {
        let mut writer = self.writer();
        writer.object(thread);
        self.send(THREAD, 3, &writer.finish()).map(drop)
    }

    /// The frames of a stopped thread, the innermost first: `length` of them from `start`, or
    /// all when `length` is `None`.
    pub fn frames(
        &self,
        thread: ObjectId,
        start: usize,
        length: Option<usize>,
    ) -> Result<Vec<(FrameId, Location)>, Error> {
        // The machine refuses more frames than the thread has.
        let length = match length {
            Some(length) => {
                let available = self.frame_count(thread)?.saturating_sub(start);
                if available == 0 {
                    return Ok(Vec::new());
                }
                Some(length.min(available))
            }
            None => None,
        };
        let mut writer = self.writer();
        writer
            .object(thread)
            .count(start)
            .i32(length.map_or(-1, |length| i32::try_from(length).unwrap_or(i32::MAX)));
        let data = self.send(THREAD, 6, &writer.finish())?;
        let mut reader = self.reader(&data);
        let count = reader.count()?;
        (0..count)
            .map(|_| Ok((reader.frame()?, reader.location()?)))
            .collect()
    }

    /// How many frames a stopped thread has.
    pub fn frame_count(&self, thread: ObjectId) -> Result<usize, Error> {
        let mut writer = self.writer();
        writer.object(thread);
        let data = self.send(THREAD, 7, &writer.finish())?;
        self.reader(&data).count()
    }

    /// The values of the variables in `slots` of a frame, each with the tag of its type.
    pub fn frame_values(
        &self,
        thread: ObjectId,
        frame: FrameId,
        slots: &[(i32, u8)],
    ) -> Result<Vec<Value>, Error> {
        let mut writer = self.writer();
        writer.object(thread).frame(frame).count(slots.len());
        for (slot, tag) in slots {
            writer.i32(*slot).u8(*tag);
        }
        let data = self.send(STACK_FRAME, 1, &writer.finish())?;
        let mut reader = self.reader(&data);
        (0..reader.count()?).map(|_| reader.value()).collect()
    }

    /// Changes a variable of a frame.
    pub fn set_frame_value(
        &self,
        thread: ObjectId,
        frame: FrameId,
        slot: i32,
        value: &Value,
    ) -> Result<(), Error> {
        let mut writer = self.writer();
        writer
            .object(thread)
            .frame(frame)
            .count(1)
            .i32(slot)
            .value(value);
        self.send(STACK_FRAME, 2, &writer.finish()).map(drop)
    }

    /// The object a frame's method belongs to: `this`; null in a static method.
    pub fn this_object(&self, thread: ObjectId, frame: FrameId) -> Result<Value, Error> {
        let mut writer = self.writer();
        writer.object(thread).frame(frame);
        let data = self.send(STACK_FRAME, 3, &writer.finish())?;
        self.reader(&data).value()
    }

    /// The length of an array.
    pub fn array_length(&self, array: ObjectId) -> Result<usize, Error> {
        let mut writer = self.writer();
        writer.object(array);
        let data = self.send(ARRAY, 1, &writer.finish())?;
        self.reader(&data).count()
    }

    /// `length` elements of an array from `first`.
    pub fn array_values(
        &self,
        array: ObjectId,
        first: usize,
        length: usize,
    ) -> Result<Vec<Value>, Error> {
        let mut writer = self.writer();
        writer.object(array).count(first).count(length);
        let data = self.send(ARRAY, 2, &writer.finish())?;
        let mut reader = self.reader(&data);
        let tag = reader.u8()?;
        let count = reader.count()?;
        (0..count)
            .map(|_| {
                if super::wire::is_primitive(tag) {
                    reader.untagged(tag)
                } else {
                    reader.value()
                }
            })
            .collect()
    }

    /// Changes one element of an array.
    pub fn set_array_value(
        &self,
        array: ObjectId,
        index: usize,
        value: &Value,
    ) -> Result<(), Error> {
        let mut writer = self.writer();
        writer.object(array).count(index).count(1).untagged(value);
        self.send(ARRAY, 3, &writer.finish()).map(drop)
    }

    /// Calls a method of an object in `thread`, which must be stopped by an event: the value
    /// it returns, and the exception it throws instead, which is `null` when none.
    pub fn invoke(
        &self,
        object: ObjectId,
        thread: ObjectId,
        class: TypeId,
        method: MethodId,
        arguments: &[Value],
        options: InvokeOptions,
    ) -> Result<(Value, Value), Error> {
        let mut writer = self.writer();
        writer
            .object(object)
            .object(thread)
            .type_id(class)
            .method(method)
            .count(arguments.len());
        for argument in arguments {
            writer.value(argument);
        }
        writer.i32(options.bits());
        self.set_invoking(true);
        let data = self.send(OBJECT, 6, &writer.finish());
        self.set_invoking(false);
        let data = data?;
        let mut reader = self.reader(&data);
        Ok((reader.value()?, reader.value()?))
    }

    /// Calls a static method of a class, as [`invoke`](Self::invoke) does.
    pub fn invoke_static(
        &self,
        class: TypeId,
        thread: ObjectId,
        method: MethodId,
        arguments: &[Value],
        options: InvokeOptions,
    ) -> Result<(Value, Value), Error> {
        let mut writer = self.writer();
        writer
            .type_id(class)
            .object(thread)
            .method(method)
            .count(arguments.len());
        for argument in arguments {
            writer.value(argument);
        }
        writer.i32(options.bits());
        self.set_invoking(true);
        let data = self.send(CLASS_TYPE, 3, &writer.finish());
        self.set_invoking(false);
        let data = data?;
        let mut reader = self.reader(&data);
        Ok((reader.value()?, reader.value()?))
    }

    /// Makes an object of a class in `thread`, which must be stopped by an event, with the
    /// constructor `method`: the object, and the exception the constructor throws instead,
    /// which is `null` when none.
    pub fn new_instance(
        &self,
        class: TypeId,
        thread: ObjectId,
        method: MethodId,
        arguments: &[Value],
        options: InvokeOptions,
    ) -> Result<(Value, Value), Error> {
        let mut writer = self.writer();
        writer
            .type_id(class)
            .object(thread)
            .method(method)
            .count(arguments.len());
        for argument in arguments {
            writer.value(argument);
        }
        writer.i32(options.bits());
        self.set_invoking(true);
        let data = self.send(CLASS_TYPE, 4, &writer.finish());
        self.set_invoking(false);
        let data = data?;
        let mut reader = self.reader(&data);
        Ok((reader.value()?, reader.value()?))
    }

    /// Makes an array of the array type `class`, with `length` elements that are zero.
    pub fn new_array(&self, class: TypeId, length: usize) -> Result<Value, Error> {
        let mut writer = self.writer();
        writer.type_id(class).count(length);
        let data = self.send(ARRAY_TYPE, 1, &writer.finish())?;
        self.reader(&data).value()
    }

    /// Asks the machine for events of `kind` (the numbers of the protocol) that meet the
    /// `modifiers`; answers the number of the request.
    pub fn request_events(
        &self,
        kind: u8,
        suspend: Suspend,
        modifiers: &[Modifier],
    ) -> Result<i32, Error> {
        let mut writer = self.writer();
        writer.u8(kind).u8(suspend.byte()).count(modifiers.len());
        for modifier in modifiers {
            match modifier {
                Modifier::Count(count) => writer.u8(1).i32(*count),
                Modifier::Thread(thread) => writer.u8(3).object(*thread),
                Modifier::ClassOnly(class) => writer.u8(4).type_id(*class),
                Modifier::ClassMatch(pattern) => writer.u8(5).string(pattern),
                Modifier::ClassExclude(pattern) => writer.u8(6).string(pattern),
                Modifier::Location(at) => writer.u8(7).location(at),
                Modifier::Exception {
                    class,
                    caught,
                    uncaught,
                } => writer.u8(8).type_id(*class).bool(*caught).bool(*uncaught),
                Modifier::Step { thread, step } => writer
                    .u8(10)
                    .object(*thread)
                    // Lines, not instructions.
                    .i32(1)
                    .i32(match step {
                        Step::Into => 0,
                        Step::Over => 1,
                        Step::Out => 2,
                    }),
                Modifier::InstanceOnly(object) => writer.u8(11).object(*object),
                Modifier::SourceName(pattern) => writer.u8(12).string(pattern),
            };
        }
        let data = self.send(EVENT_REQUEST, 1, &writer.finish())?;
        self.reader(&data).i32()
    }

    /// Cancels an event request.
    pub fn clear_event(&self, kind: u8, request: i32) -> Result<(), Error> {
        let mut writer = self.writer();
        writer.u8(kind).i32(request);
        self.send(EVENT_REQUEST, 2, &writer.finish()).map(drop)
    }
}

/// The numbers of the kinds of events the protocol has, as `request_events` takes them.
pub mod kind {
    /// A step ended.
    pub const STEP: u8 = 1;
    /// A breakpoint was hit.
    pub const BREAKPOINT: u8 = 2;
    /// An exception was thrown.
    pub const EXCEPTION: u8 = 4;
    /// A class was loaded.
    pub const CLASS_PREPARE: u8 = 8;
    /// A method returned, and what it gave back is told.
    pub const METHOD_EXIT_WITH_VALUE: u8 = 42;
}
