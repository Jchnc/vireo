//! Looking at the values of a stopped program: how they are written, and what is inside.

use crate::adapter::vm::Vm;
use crate::jdwp::{
    Error, FrameId, InvokeOptions, Location, MethodId, ObjectId, TAG_ARRAY, TAG_STRING, TypeId,
    Value,
};
use crate::signature::{java_name, simple_name, tag_of};

/// The longest text that is shown whole.
const TEXT_LIMIT: usize = 300;

/// How many elements of an array or a collection are listed.
pub const ELEMENT_LIMIT: usize = 200;

/// A frame of a stopped thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// How deep it is in the stack: zero is the innermost.
    pub depth: usize,
    /// The frame, which means nothing once the thread has run, as a call it makes for the
    /// debugger does: [`Inspector::current`] asks again.
    pub id: FrameId,
    /// Where it is.
    pub at: Location,
}

/// Where a value has more to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Children {
    /// Nothing more.
    None,
    /// The fields of an object.
    Object(ObjectId),
    /// The elements of an array of this length.
    Array(ObjectId, usize),
    /// The elements of a collection, which are asked of it.
    Collection(ObjectId),
    /// A few values with their names, such as the key and the value of an entry.
    Pairs(Vec<(String, Value)>),
}

/// A value as it is listed: how it is written, its type, and what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// The text.
    pub text: String,
    /// The type, as Java writes it.
    pub type_name: String,
    /// What more there is to see.
    pub children: Children,
}

/// The code of the program, at the place it stopped at: looks at its values and calls its
/// methods.
pub struct Inspector<'a> {
    /// The program.
    pub vm: &'a mut Vm,
    /// The thread that stopped.
    pub thread: ObjectId,
    /// The frame that is looked at, when one is.
    pub frame: Option<Frame>,
}

/// How a value is written in Java: a decimal number always has a point or an exponent.
pub fn java_double(number: f64) -> String {
    if number.is_nan() {
        return "NaN".to_owned();
    }
    if number.is_infinite() {
        return if number > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        }
        .to_owned();
    }
    let magnitude = number.abs();
    if magnitude == 0.0 || (1e-3..1e7).contains(&magnitude) {
        let plain = format!("{number}");
        return if plain.contains('.') {
            plain
        } else {
            format!("{plain}.0")
        };
    }
    scientific(&format!("{number:e}"))
}

/// A `float` the same way, from the shortest digits that tell it from its neighbours.
pub fn java_float(number: f32) -> String {
    if !number.is_finite() {
        return java_double(f64::from(number));
    }
    let magnitude = number.abs();
    if magnitude == 0.0 || (1e-3..1e7).contains(&magnitude) {
        let plain = format!("{number}");
        return if plain.contains('.') {
            plain
        } else {
            format!("{plain}.0")
        };
    }
    scientific(&format!("{number:e}"))
}

fn scientific(rust: &str) -> String {
    let (digits, exponent) = rust.split_once('e').unwrap_or((rust, "0"));
    let digits = if digits.contains('.') {
        digits.to_owned()
    } else {
        format!("{digits}.0")
    };
    format!("{digits}E{exponent}")
}

/// A character as Java prints it in a quoted literal.
fn escape(ch: char, quote: char) -> String {
    match ch {
        '\n' => "\\n".to_owned(),
        '\t' => "\\t".to_owned(),
        '\r' => "\\r".to_owned(),
        '\\' => "\\\\".to_owned(),
        '\0' => "\\0".to_owned(),
        ch if ch == quote => format!("\\{ch}"),
        ch if ch.is_control() => format!("\\u{:04x}", u32::from(ch)),
        ch => ch.to_string(),
    }
}

/// A text as a Java literal, cut when it is long.
pub fn quoted(text: &str) -> String {
    let mut out = String::from('"');
    for (count, ch) in text.chars().enumerate() {
        if count >= TEXT_LIMIT {
            out.push('…');
            break;
        }
        out.push_str(&escape(ch, '"'));
    }
    out.push('"');
    out
}

/// What the primitives and the references that need nothing asked are written as.
fn plain(value: &Value) -> Option<(String, &'static str)> {
    Some(match *value {
        Value::Boolean(flag) => (flag.to_string(), "boolean"),
        Value::Byte(number) => (number.to_string(), "byte"),
        Value::Short(number) => (number.to_string(), "short"),
        Value::Int(number) => (number.to_string(), "int"),
        Value::Long(number) => (number.to_string(), "long"),
        Value::Float(number) => (java_float(number), "float"),
        Value::Double(number) => (java_double(number), "double"),
        Value::Char(unit) => {
            let ch = char::from_u32(u32::from(unit)).unwrap_or('\u{fffd}');
            (format!("'{}' {unit}", escape(ch, '\'')), "char")
        }
        Value::Void => ("void".to_owned(), "void"),
        Value::Object(_, 0) => ("null".to_owned(), "null"),
        Value::Object(..) => return None,
    })
}

/// The wrappers of the primitives, which are written as what they wrap.
const BOXES: &[&str] = &[
    "java.lang.Integer",
    "java.lang.Long",
    "java.lang.Short",
    "java.lang.Byte",
    "java.lang.Character",
    "java.lang.Boolean",
    "java.lang.Float",
    "java.lang.Double",
];

/// Whether a variable is one that Kotlin adds to go on with a coroutine, or to mark where the
/// body of an inline function was put, which nobody wrote and nobody looks for.
fn is_compiler_variable(name: &str) -> bool {
    matches!(name, "$continuation" | "$completion" | "$result") || name.starts_with("$i$")
}

impl Inspector<'_> {
    /// The frame that is looked at, with the number the machine knows it by now.
    pub fn current(&mut self) -> Option<Frame> {
        let known = self.frame?;
        let (id, at) = self
            .vm
            .conn
            .frames(self.thread, known.depth, Some(1))
            .ok()?
            .into_iter()
            .next()?;
        self.frame = Some(Frame {
            depth: known.depth,
            id,
            at,
        });
        self.frame
    }

    /// How a failure of the machine is told to people.
    pub fn failure(error: &Error) -> String {
        error.to_string()
    }

    /// Calls a method of `object`, which has to have been looked up in `class`; the value it
    /// gives, or what it threw as an `Err`.
    pub fn invoke(
        &mut self,
        object: ObjectId,
        class: TypeId,
        method: MethodId,
        arguments: &[Value],
    ) -> Result<Value, String> {
        let (value, thrown) = self
            .vm
            .conn
            .invoke(
                object,
                self.thread,
                class,
                method,
                arguments,
                InvokeOptions::default(),
            )
            .map_err(|error| Self::failure(&error))?;
        self.thrown(&thrown)?;
        Ok(value)
    }

    /// An `Err` that says what `thrown` is, unless it is null.
    pub fn thrown(&mut self, thrown: &Value) -> Result<(), String> {
        let Value::Object(_, id) = *thrown else {
            return Ok(());
        };
        if id == 0 {
            return Ok(());
        }
        let name = self
            .vm
            .conn
            .object_type(id)
            .and_then(|(_, class)| self.vm.name(class))
            .unwrap_or_else(|_| "an exception".to_owned());
        let message = self.message_of(id);
        Err(match message {
            Some(message) => format!("{name}: {message}"),
            None => name,
        })
    }

    /// The message of an exception, when it has one.
    pub fn message_of(&mut self, exception: ObjectId) -> Option<String> {
        let (_, class) = self.vm.conn.object_type(exception).ok()?;
        let (owner, method) = self
            .vm
            .find_method(class, "getMessage", &mut |method| {
                method.signature == "()Ljava/lang/String;"
            })
            .ok()??;
        let value = self.invoke(exception, owner, method.id, &[]).ok()?;
        self.string_of(&value)
    }

    /// The characters of a string value.
    pub fn string_of(&mut self, value: &Value) -> Option<String> {
        match *value {
            Value::Object(_, id) if id != 0 => self.vm.conn.string_value(id).ok(),
            _ => None,
        }
    }

    /// The text `toString` gives, when the class has a `toString` of its own: those that
    /// only the base class has say nothing of the object.
    fn custom_text(&mut self, object: ObjectId, class: TypeId) -> Option<String> {
        let (owner, method) = self
            .vm
            .find_method(class, "toString", &mut |method| {
                method.signature == "()Ljava/lang/String;"
            })
            .ok()??;
        if self.vm.name(owner).ok()? == "java.lang.Object" {
            return None;
        }
        let value = self.invoke(object, owner, method.id, &[]).ok()?;
        self.string_of(&value)
    }

    /// The number a collection or a map reports as its size.
    fn size_of(&mut self, object: ObjectId, class: TypeId) -> Option<i32> {
        let (owner, method) = self
            .vm
            .find_method(class, "size", &mut |method| method.signature == "()I")
            .ok()??;
        match self.invoke(object, owner, method.id, &[]).ok()? {
            Value::Int(size) => Some(size),
            _ => None,
        }
    }

    /// The value inside a box, when `value` is one.
    pub fn unboxed(&mut self, value: &Value) -> Option<Value> {
        let Value::Object(_, id) = *value else {
            return None;
        };
        if id == 0 {
            return None;
        }
        let (_, class) = self.vm.conn.object_type(id).ok()?;
        let name = self.vm.name(class).ok()?;
        if !BOXES.contains(&name.as_str()) {
            return None;
        }
        let fields = self.vm.fields(class).ok()?;
        let field = fields.iter().find(|field| field.name == "value")?;
        self.vm.conn.object_values(id, &[field.id]).ok()?.pop()
    }

    /// Writes `value` for a list of variables.
    pub fn show(&mut self, value: &Value) -> Shown {
        if let Some((text, type_name)) = plain(value) {
            return Shown {
                text,
                type_name: type_name.to_owned(),
                children: Children::None,
            };
        }
        let Value::Object(tag, id) = *value else {
            unreachable!("`plain` writes the others")
        };
        self.show_object(tag, id).unwrap_or_else(|error| Shown {
            text: format!("<{}>", Self::failure(&error)),
            type_name: String::new(),
            children: Children::None,
        })
    }

    fn show_object(&mut self, tag: u8, id: ObjectId) -> Result<Shown, Error> {
        if tag == TAG_STRING {
            let text = self.vm.conn.string_value(id)?;
            return Ok(Shown {
                text: quoted(&text),
                type_name: "java.lang.String".to_owned(),
                children: Children::None,
            });
        }
        let (_, class) = self.vm.conn.object_type(id)?;
        let signature = self.vm.signature(class)?;
        let type_name = java_name(&signature);
        if tag == TAG_ARRAY || signature.starts_with('[') {
            let length = self.vm.conn.array_length(id)?;
            let element = java_name(crate::signature::element_of(&signature));
            return Ok(Shown {
                text: format!("{element}[{length}]"),
                type_name,
                children: if length > 0 {
                    Children::Array(id, length)
                } else {
                    Children::None
                },
            });
        }
        if let Some(inner) = self.unboxed(&Value::Object(tag, id)) {
            let text = plain(&inner).map_or_else(String::new, |(text, _)| text);
            return Ok(Shown {
                text,
                type_name,
                children: Children::None,
            });
        }
        let simple = simple_name(&type_name).to_owned();
        if let Some(shown) = self.show_special(id, class, &type_name, &simple) {
            return Ok(shown);
        }
        let text = match self.custom_text(id, class) {
            Some(text) => format!("{simple}@{id} {}", quoted(&text)),
            None => format!("{simple}@{id}"),
        };
        Ok(Shown {
            text,
            type_name,
            children: Children::Object(id),
        })
    }

    /// Enums, collections, maps and the entries of maps, which say more than their fields.
    fn show_special(
        &mut self,
        id: ObjectId,
        class: TypeId,
        type_name: &str,
        simple: &str,
    ) -> Option<Shown> {
        if let Some(name) = self.enum_name(id, class) {
            return Some(Shown {
                text: format!("{simple}.{name}"),
                type_name: type_name.to_owned(),
                children: Children::Object(id),
            });
        }
        if self.vm.is_a(class, "java.util.Map$Entry").ok()? {
            let pairs = self.entry_pairs(id, class)?;
            let key = self.show(&pairs[0].1).text;
            let value = self.show(&pairs[1].1).text;
            return Some(Shown {
                text: format!("{key} → {value}"),
                type_name: type_name.to_owned(),
                children: Children::Pairs(pairs),
            });
        }
        let collection = self.vm.is_a(class, "java.util.Collection").ok()?;
        let map = !collection && self.vm.is_a(class, "java.util.Map").ok()?;
        if !(collection || map) {
            return None;
        }
        let size = self.size_of(id, class)?;
        Some(Shown {
            text: format!("{simple}@{id} size = {size}"),
            type_name: type_name.to_owned(),
            children: if size > 0 {
                Children::Collection(id)
            } else {
                Children::None
            },
        })
    }

    /// The name of the constant of an enum, when `object` is one.
    fn enum_name(&mut self, object: ObjectId, class: TypeId) -> Option<String> {
        // A constant with a body is of a class that extends the enum's own.
        let lineage = self.vm.lineage(class);
        let base = lineage.iter().copied().find(|class| {
            self.vm
                .signature(*class)
                .is_ok_and(|signature| &*signature == "Ljava/lang/Enum;")
        })?;
        let fields = self.vm.fields(base).ok()?;
        let name = fields.iter().find(|field| field.name == "name")?;
        let value = self.vm.conn.object_values(object, &[name.id]).ok()?.pop()?;
        self.string_of(&value)
    }

    /// The key and the value of a map's entry, read with `getKey` and `getValue`.
    fn entry_pairs(&mut self, id: ObjectId, class: TypeId) -> Option<Vec<(String, Value)>> {
        let mut read = |name: &str| -> Option<Value> {
            let (owner, method) = self
                .vm
                .find_method(class, name, &mut |method| {
                    method.signature == "()Ljava/lang/Object;"
                })
                .ok()??;
            self.invoke(id, owner, method.id, &[]).ok()
        };
        let key = read("getKey")?;
        let value = read("getValue")?;
        Some(vec![("key".to_owned(), key), ("value".to_owned(), value)])
    }

    /// The fields of an object, those of its class first, then of what it extends: the
    /// name, the value and whether the field is static.
    pub fn object_fields(&mut self, object: ObjectId) -> Result<Vec<(String, Value, bool)>, Error> {
        let (_, class) = self.vm.conn.object_type(object)?;
        let mut listed = Vec::new();
        for class in self.vm.lineage(class) {
            let fields = self.vm.fields(class)?;
            let wanted: Vec<_> = fields
                .iter()
                .filter(|field| !field.is_static() && !field.name.starts_with("$assertions"))
                .collect();
            if wanted.is_empty() {
                continue;
            }
            let ids: Vec<_> = wanted.iter().map(|field| field.id).collect();
            let values = self.vm.conn.object_values(object, &ids)?;
            listed.extend(
                wanted
                    .iter()
                    .zip(values)
                    .map(|(field, value)| (field.name.clone(), value, false)),
            );
        }
        Ok(listed)
    }

    /// The static fields a class declares, with their values; none for what the compiler made.
    pub fn static_fields(&mut self, class: TypeId) -> Result<Vec<(String, Value)>, Error> {
        let fields = self.vm.fields(class)?;
        let wanted: Vec<_> = fields
            .iter()
            .filter(|field| {
                field.is_static() && !field.is_synthetic() && !field.name.starts_with('$')
            })
            .collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = wanted.iter().map(|field| field.id).collect();
        let values = self.vm.conn.static_values(class, &ids)?;
        Ok(wanted
            .iter()
            .zip(values)
            .map(|(field, value)| (field.name.clone(), value))
            .collect())
    }

    /// The elements of an array from `first`, at most [`ELEMENT_LIMIT`] of them.
    pub fn array_elements(
        &mut self,
        array: ObjectId,
        first: usize,
        length: usize,
    ) -> Result<Vec<Value>, Error> {
        let count = length.saturating_sub(first).min(ELEMENT_LIMIT);
        if count == 0 {
            return Ok(Vec::new());
        }
        self.vm.conn.array_values(array, first, count)
    }

    /// The elements of a collection, or of a map's entries, as the array `toArray` makes.
    pub fn collection_elements(&mut self, object: ObjectId) -> Result<Vec<Value>, String> {
        let (_, class) = self
            .vm
            .conn
            .object_type(object)
            .map_err(|error| Self::failure(&error))?;
        let is_map = self
            .vm
            .is_a(class, "java.util.Map")
            .map_err(|error| Self::failure(&error))?;
        let (source, source_class) = if is_map {
            let entries = self.call_named(object, class, "entrySet")?;
            let Value::Object(_, id) = entries else {
                return Err("The map has no entries.".to_owned());
            };
            let (_, class) = self
                .vm
                .conn
                .object_type(id)
                .map_err(|error| Self::failure(&error))?;
            (id, class)
        } else {
            (object, class)
        };
        let array = self.call_named(source, source_class, "toArray")?;
        let Value::Object(_, id) = array else {
            return Ok(Vec::new());
        };
        let length = self
            .vm
            .conn
            .array_length(id)
            .map_err(|error| Self::failure(&error))?;
        self.array_elements(id, 0, length)
            .map_err(|error| Self::failure(&error))
    }

    /// Calls the method `name` that takes nothing.
    fn call_named(&mut self, object: ObjectId, class: TypeId, name: &str) -> Result<Value, String> {
        let (owner, method) = self
            .vm
            .find_method(class, name, &mut |method| {
                method.signature.starts_with("()")
            })
            .map_err(|error| Self::failure(&error))?
            .ok_or_else(|| format!("There is no {name}() to call."))?;
        self.invoke(object, owner, method.id, &[])
    }

    /// The variables of the frame, with their values: `this` first, then those whose scope
    /// has begun, in the order of the code. `None` when the code was compiled without the
    /// names of variables.
    pub fn locals(&mut self) -> Result<Option<Vec<(String, Value)>>, Error> {
        let Some(frame) = self.current() else {
            return Ok(Some(Vec::new()));
        };
        let mut listed = Vec::new();
        if let Ok(this @ Value::Object(_, id)) = self.vm.conn.this_object(self.thread, frame.id)
            && id != 0
        {
            listed.push(("this".to_owned(), this));
        }
        let Some(slots) = self.vm.slots(frame.at.type_id, frame.at.method)? else {
            return Ok(None);
        };
        // The compiler's table lists `this` too, which is listed already.
        let has_this = !listed.is_empty();
        let mut visible: Vec<_> = slots
            .iter()
            .filter(|slot| {
                slot.covers(frame.at.index)
                    && !(has_this && slot.name == "this")
                    && !is_compiler_variable(&slot.name)
            })
            .collect();
        visible.sort_by_key(|slot| (slot.first, slot.slot));
        if visible.is_empty() {
            return Ok(Some(listed));
        }
        let wanted: Vec<(i32, u8)> = visible
            .iter()
            .map(|slot| (slot.slot, tag_of(&slot.signature)))
            .collect();
        let values = self.vm.conn.frame_values(self.thread, frame.id, &wanted)?;
        listed.extend(
            visible
                .iter()
                .zip(values)
                .map(|(slot, value)| (slot.name.clone(), value)),
        );
        Ok(Some(listed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variables_kotlin_adds_for_coroutines_and_inline_calls_are_not_listed() {
        for name in [
            "$continuation",
            "$completion",
            "$result",
            "$i$a$-run-MainKt$main$1",
        ] {
            assert!(is_compiler_variable(name), "{name}");
        }
        for name in ["$this$apply", "result", "continuation", "i"] {
            assert!(!is_compiler_variable(name), "{name}");
        }
    }

    #[test]
    fn decimals_are_written_as_java_writes_them() {
        assert_eq!(java_double(1.0), "1.0");
        assert_eq!(java_double(0.1), "0.1");
        assert_eq!(java_double(-2.5), "-2.5");
        assert_eq!(java_double(1.0e7), "1.0E7");
        assert_eq!(java_double(1.5e-5), "1.5E-5");
        assert_eq!(java_double(f64::NAN), "NaN");
        assert_eq!(java_double(f64::NEG_INFINITY), "-Infinity");
        assert_eq!(java_float(3.0), "3.0");
        assert_eq!(java_float(0.25), "0.25");
        assert_eq!(java_double(0.0), "0.0");
    }

    #[test]
    fn texts_are_quoted_with_escapes_and_cut_when_long() {
        assert_eq!(quoted("a\"b\n"), "\"a\\\"b\\n\"");
        let long = "x".repeat(400);
        let shown = quoted(&long);
        assert!(shown.ends_with("…\""));
        assert!(shown.chars().count() < 310);
    }

    #[test]
    fn primitives_need_nothing_asked_of_the_program() {
        assert_eq!(plain(&Value::Int(-4)), Some(("-4".to_owned(), "int")));
        assert_eq!(plain(&Value::Char(65)), Some(("'A' 65".to_owned(), "char")));
        assert_eq!(
            plain(&Value::Boolean(true)),
            Some(("true".to_owned(), "boolean"))
        );
        assert_eq!(plain(&Value::null()), Some(("null".to_owned(), "null")));
        assert_eq!(plain(&Value::Object(b'L', 5)), None);
    }
}
