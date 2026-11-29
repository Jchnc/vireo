//! What expressions ask of the stopped program: its variables, its fields, and the methods it
//! can be made to call.

use crate::adapter::inspect::{Inspector, java_double, java_float};
use crate::expr::Target;
use crate::jdwp::{Error, Method, ObjectId, TAG_ARRAY, TAG_OBJECT, TypeId, Value};
use crate::signature::{class_signature, java_name, outermost, package_of, tag_of};

/// The packages whose classes may be written without theirs.
const IMPLICIT_PACKAGES: &[&str] = &[
    "java.lang",
    "java.util",
    "java.io",
    "java.nio.file",
    "java.math",
];

fn failed(error: &Error) -> String {
    error.to_string()
}

/// The class a primitive is boxed in.
fn box_class(tag: u8) -> Option<&'static str> {
    Some(match tag {
        b'Z' => "java.lang.Boolean",
        b'B' => "java.lang.Byte",
        b'C' => "java.lang.Character",
        b'S' => "java.lang.Short",
        b'I' => "java.lang.Integer",
        b'J' => "java.lang.Long",
        b'F' => "java.lang.Float",
        b'D' => "java.lang.Double",
        _ => return None,
    })
}

/// The signature the parameters of `signature`, a method's, have, one for each.
pub fn parameters(signature: &str) -> Vec<String> {
    let Some(inner) = signature
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .map(|(inner, _)| inner)
    else {
        return Vec::new();
    };
    let mut parameters = Vec::new();
    let mut chars = inner.chars().peekable();
    while let Some(first) = chars.next() {
        let mut one = String::from(first);
        while one.ends_with('[') {
            let Some(next) = chars.next() else { break };
            one.push(next);
        }
        if one.ends_with('L') {
            for ch in chars.by_ref() {
                one.push(ch);
                if ch == ';' {
                    break;
                }
            }
        }
        parameters.push(one);
    }
    parameters
}

/// How well `value` fits a parameter of the type `parameter`: nothing when it does not, and
/// the higher the better.
fn fit(value: &Value, parameter: &str) -> Option<u32> {
    let tag = tag_of(parameter);
    Some(match (value, tag) {
        (Value::Boolean(_), b'Z')
        | (Value::Int(_), b'I')
        | (Value::Long(_), b'J')
        | (Value::Double(_), b'D')
        | (Value::Float(_), b'F')
        | (Value::Char(_), b'C')
        | (Value::Short(_), b'S')
        | (Value::Byte(_), b'B') => 10,
        (Value::Byte(_) | Value::Short(_) | Value::Char(_), b'I') => 8,
        (Value::Byte(_) | Value::Short(_) | Value::Char(_) | Value::Int(_), b'J') => 7,
        (
            Value::Byte(_) | Value::Short(_) | Value::Char(_) | Value::Int(_) | Value::Long(_),
            b'F' | b'D',
        ) => 5,
        (Value::Int(_), b'S' | b'B' | b'C') => 2,
        (Value::Object(_, 0), TAG_OBJECT | TAG_ARRAY) => 9,
        (Value::Float(_), b'D') | (Value::Object(..), TAG_OBJECT | TAG_ARRAY) => 6,
        // A primitive is boxed to be given to a reference.
        (value, TAG_OBJECT) if box_class(value.tag()).is_some() => 3,
        _ => return None,
    })
}

/// `value` as the primitive of the type `tag` says, widened as Java does.
fn widened(value: &Value, tag: u8) -> Value {
    let whole = match *value {
        Value::Byte(number) => i64::from(number),
        Value::Short(number) => i64::from(number),
        Value::Char(unit) => i64::from(unit),
        Value::Int(number) => i64::from(number),
        Value::Long(number) => number,
        _ => 0,
    };
    let decimal = match *value {
        Value::Float(number) => f64::from(number),
        Value::Double(number) => number,
        #[expect(clippy::cast_precision_loss, reason = "that is what Java does")]
        _ => whole as f64,
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "that is what Java does"
    )]
    match tag {
        b'B' => Value::Byte(whole as i8),
        b'S' => Value::Short(whole as i16),
        b'C' => Value::Char(whole as u16),
        b'I' => Value::Int(whole as i32),
        b'J' => Value::Long(whole),
        b'F' => Value::Float(decimal as f32),
        b'D' => Value::Double(decimal),
        _ => *value,
    }
}

impl Inspector<'_> {
    /// `value` fit to be stored in something of the type `signature`, boxing it when that is
    /// a reference.
    fn coerced(&mut self, value: &Value, signature: &str) -> Result<Value, String> {
        let tag = tag_of(signature);
        if tag != TAG_OBJECT && tag != TAG_ARRAY {
            return Ok(widened(value, tag));
        }
        if matches!(value, Value::Object(..)) {
            return Ok(*value);
        }
        // `Object` takes the value's own box; a box takes what it boxes.
        let wrapper = match box_class(tag_of_box(signature)) {
            Some(class)
                if signature != "Ljava/lang/Object;" && signature != "Ljava/lang/Number;" =>
            {
                class
            }
            _ => box_class(value.tag()).ok_or("That cannot be boxed.")?,
        };
        let class = self
            .vm
            .find_class(wrapper)
            .map_err(|error| failed(&error))?
            .ok_or_else(|| format!("{wrapper} is not loaded."))?;
        let tag = tag_of_box(&class_signature(wrapper));
        let converted = widened(value, tag);
        let wanted = format!(
            "({})L{};",
            char::from(converted.tag()),
            wrapper.replace('.', "/")
        );
        let (owner, method) = self
            .vm
            .find_method(class, "valueOf", &mut |method| method.signature == wanted)
            .map_err(|error| failed(&error))?
            .ok_or_else(|| format!("{wrapper}.valueOf is missing."))?;
        let (boxed, thrown) = self
            .vm
            .conn
            .invoke_static(
                owner,
                self.thread,
                method.id,
                &[converted],
                crate::jdwp::InvokeOptions::default(),
            )
            .map_err(|error| failed(&error))?;
        self.thrown(&thrown)?;
        Ok(boxed)
    }

    /// Picks, among the methods named `name` that `class` has, the one whose parameters fit
    /// `arguments` best. Without a `receiver` only the static ones are asked, and a
    /// constructor is one of the class itself, which no other class passes on.
    fn best_method(
        &mut self,
        receiver: Option<ObjectId>,
        class: TypeId,
        name: &str,
        arguments: &[Value],
    ) -> Result<(TypeId, Method), String> {
        let constructor = name == "<init>";
        let mut best: Option<(u32, TypeId, Method)> = None;
        let mut queue = vec![class];
        let mut seen = Vec::new();
        while let Some(current) = queue.pop() {
            if current == 0 || seen.contains(&current) {
                continue;
            }
            seen.push(current);
            for method in self
                .vm
                .methods(current)
                .map_err(|error| failed(&error))?
                .iter()
            {
                if method.name != name
                    || (receiver.is_none() && !constructor && !method.is_static())
                {
                    continue;
                }
                let wanted = parameters(&method.signature);
                if wanted.len() != arguments.len() {
                    continue;
                }
                let scores: Option<Vec<u32>> = arguments
                    .iter()
                    .zip(&wanted)
                    .map(|(argument, parameter)| fit(argument, parameter))
                    .collect();
                let Some(scores) = scores else { continue };
                let score = scores.iter().sum::<u32>() + 1;
                if best.as_ref().is_none_or(|(top, ..)| score > *top) {
                    best = Some((score, current, method.clone()));
                }
            }
            if !constructor {
                queue.push(self.vm.superclass(current));
                queue.extend(self.vm.interfaces(current).iter().copied());
            }
        }
        best.map(|(_, owner, method)| (owner, method))
            .ok_or_else(|| {
                let what = if constructor {
                    "constructor".to_owned()
                } else {
                    format!("method {name}")
                };
                format!(
                    "There is no {what} that takes {} argument(s) like these.",
                    arguments.len()
                )
            })
    }

    /// `arguments` as the parameters of `method` take them.
    fn converted(&mut self, method: &Method, arguments: &[Value]) -> Result<Vec<Value>, String> {
        arguments
            .iter()
            .zip(parameters(&method.signature))
            .map(|(argument, parameter)| self.coerced(argument, &parameter))
            .collect()
    }

    /// Picks, among the methods named `name` that `class` has, the one whose parameters fit
    /// `arguments` best, and calls it.
    fn call_method(
        &mut self,
        receiver: Option<ObjectId>,
        class: TypeId,
        name: &str,
        arguments: &[Value],
    ) -> Result<Value, String> {
        let (owner, method) = self.best_method(receiver, class, name, arguments)?;
        let converted = self.converted(&method, arguments)?;
        let (value, thrown) = match receiver {
            Some(object) => self.vm.conn.invoke(
                object,
                self.thread,
                owner,
                method.id,
                &converted,
                crate::jdwp::InvokeOptions::default(),
            ),
            None => self.vm.conn.invoke_static(
                owner,
                self.thread,
                method.id,
                &converted,
                crate::jdwp::InvokeOptions::default(),
            ),
        }
        .map_err(|error| failed(&error))?;
        self.thrown(&thrown)?;
        Ok(value)
    }

    /// Makes an object of `class` with the constructor that fits `arguments` best.
    fn make_object(&mut self, class: TypeId, arguments: &[Value]) -> Result<Value, String> {
        let (owner, method) = self.best_method(None, class, "<init>", arguments)?;
        let converted = self.converted(&method, arguments)?;
        let (object, thrown) = self
            .vm
            .conn
            .new_instance(
                owner,
                self.thread,
                method.id,
                &converted,
                crate::jdwp::InvokeOptions::default(),
            )
            .map_err(|error| failed(&error))?;
        self.thrown(&thrown)?;
        Ok(object)
    }

    /// The signature of the type `name` writes, which is a primitive, a class by its name
    /// or by what it is called short, or any of them as an array.
    fn type_signature(&mut self, name: &str) -> Result<String, String> {
        let mut base = name;
        let mut dimensions = 0;
        while let Some(inner) = base.strip_suffix("[]") {
            base = inner;
            dimensions += 1;
        }
        let element = if let Some(signature) = primitive_signature(base) {
            signature.to_owned()
        } else {
            let full = self
                .class(base)
                .ok_or_else(|| format!("There is no class \"{base}\" in the program."))?;
            class_signature(&full)
        };
        Ok(format!("{}{element}", "[".repeat(dimensions)))
    }

    /// The local variable called `name` that is in scope: its slot and signature.
    fn local_slot(&mut self, name: &str) -> Option<(i32, String)> {
        let frame = self.current()?;
        let slots = self.vm.slots(frame.at.type_id, frame.at.method).ok()??;
        slots
            .iter()
            .filter(|slot| slot.name == name && slot.covers(frame.at.index))
            .max_by_key(|slot| slot.first)
            .map(|slot| (slot.slot, slot.signature.clone()))
    }

    /// The object of the frame, when it has one.
    fn this_id(&mut self) -> Option<ObjectId> {
        let frame = self.current()?;
        match self.vm.conn.this_object(self.thread, frame.id).ok()? {
            Value::Object(_, id) if id != 0 => Some(id),
            _ => None,
        }
    }

    /// The field `name` of the class `class` or what it extends: its owner and the field.
    fn find_field(&mut self, class: TypeId, name: &str) -> Option<(TypeId, crate::jdwp::Field)> {
        let mut queue = vec![class];
        let mut seen = Vec::new();
        while !queue.is_empty() {
            let current = queue.remove(0);
            if current == 0 || seen.contains(&current) {
                continue;
            }
            seen.push(current);
            let fields = self.vm.fields(current).ok()?;
            if let Some(field) = fields.iter().find(|field| field.name == name) {
                return Some((current, field.clone()));
            }
            queue.push(self.vm.superclass(current));
            queue.extend(self.vm.interfaces(current).iter().copied());
        }
        None
    }

    fn class_named(&mut self, name: &str) -> Result<TypeId, String> {
        self.vm
            .find_class(name)
            .map_err(|error| failed(&error))?
            .ok_or_else(|| format!("The class {name} is not loaded."))
    }
}

/// The names the machine may know the class `name` by when it is inside another class, which
/// it writes with `$` where Java writes a dot: `java.util.Map.Entry` is `java.util.Map$Entry`.
fn nested_spellings(name: &str) -> Vec<String> {
    let dots: Vec<usize> = name.match_indices('.').map(|(at, _)| at).collect();
    (1..=dots.len().min(2))
        .map(|count| {
            let mut spelled = name.to_owned();
            for at in dots.iter().rev().take(count) {
                spelled.replace_range(*at..=*at, "$");
            }
            spelled
        })
        .collect()
}

/// The signature of the primitive type `name`.
fn primitive_signature(name: &str) -> Option<&'static str> {
    Some(match name {
        "boolean" => "Z",
        "byte" => "B",
        "char" => "C",
        "short" => "S",
        "int" => "I",
        "long" => "J",
        "float" => "F",
        "double" => "D",
        _ => return None,
    })
}

/// The tag of the primitive a box class of that signature holds, or zero.
fn tag_of_box(signature: &str) -> u8 {
    match signature {
        "Ljava/lang/Boolean;" => b'Z',
        "Ljava/lang/Byte;" => b'B',
        "Ljava/lang/Character;" => b'C',
        "Ljava/lang/Short;" => b'S',
        "Ljava/lang/Integer;" => b'I',
        "Ljava/lang/Long;" => b'J',
        "Ljava/lang/Float;" => b'F',
        "Ljava/lang/Double;" => b'D',
        _ => 0,
    }
}

impl Target for Inspector<'_> {
    fn variable(&mut self, name: &str) -> Result<Option<Value>, String> {
        let Some(frame) = self.current() else {
            return Ok(None);
        };
        if let Some((slot, signature)) = self.local_slot(name) {
            let values = self
                .vm
                .conn
                .frame_values(self.thread, frame.id, &[(slot, tag_of(&signature))])
                .map_err(|error| failed(&error))?;
            return Ok(values.into_iter().next());
        }
        if let Some(this) = self.this_id() {
            let (_, class) = self
                .vm
                .conn
                .object_type(this)
                .map_err(|error| failed(&error))?;
            if let Some((owner, field)) = self.find_field(class, name) {
                let values = if field.is_static() {
                    self.vm.conn.static_values(owner, &[field.id])
                } else {
                    self.vm.conn.object_values(this, &[field.id])
                };
                return Ok(values.map_err(|error| failed(&error))?.into_iter().next());
            }
        }
        if let Some((owner, field)) = self.find_field(frame.at.type_id, name)
            && field.is_static()
        {
            let values = self.vm.conn.static_values(owner, &[field.id]);
            return Ok(values.map_err(|error| failed(&error))?.into_iter().next());
        }
        Ok(None)
    }

    fn this(&mut self) -> Result<Value, String> {
        let frame = self.current().ok_or("There is no frame to look at.")?;
        self.vm
            .conn
            .this_object(self.thread, frame.id)
            .map_err(|error| failed(&error))
    }

    fn assign_variable(&mut self, name: &str, value: &Value) -> Result<(), String> {
        let frame = self.current().ok_or("There is no frame to look at.")?;
        if let Some((slot, signature)) = self.local_slot(name) {
            let value = self.coerced(value, &signature)?;
            return self
                .vm
                .conn
                .set_frame_value(self.thread, frame.id, slot, &value)
                .map_err(|error| failed(&error));
        }
        if let Some(this) = self.this_id() {
            return self.assign_field(&Value::Object(TAG_OBJECT, this), name, value);
        }
        let (owner, field) = self
            .find_field(frame.at.type_id, name)
            .filter(|(_, field)| field.is_static())
            .ok_or_else(|| format!("\"{name}\" is not a variable here."))?;
        let value = self.coerced(value, &field.signature)?;
        self.vm
            .conn
            .set_static_value(owner, field.id, &value)
            .map_err(|error| failed(&error))
    }

    fn class(&mut self, name: &str) -> Option<String> {
        let mut candidates = vec![name.to_owned()];
        candidates.extend(nested_spellings(name));
        if !name.contains('.') {
            candidates.extend(
                IMPLICIT_PACKAGES
                    .iter()
                    .map(|package| format!("{package}.{name}")),
            );
            if let Some(frame) = self.current() {
                let own = self
                    .vm
                    .signature(frame.at.type_id)
                    .map(|signature| java_name(&signature))
                    .unwrap_or_default();
                let package = package_of(&class_signature(&own));
                if !package.is_empty() {
                    candidates.push(format!("{package}.{name}"));
                }
                // The classes inside the one the frame is in, and inside the one around it.
                if !own.is_empty() {
                    candidates.push(format!("{own}${name}"));
                    let outer = outermost(&own);
                    if outer != own {
                        candidates.push(format!("{outer}${name}"));
                    }
                }
            }
        }
        candidates
            .into_iter()
            .find(|candidate| self.vm.find_class(candidate).ok().flatten().is_some())
    }

    fn field(&mut self, object: &Value, name: &str) -> Result<Value, String> {
        let Value::Object(tag, id) = *object else {
            return Err(format!("A primitive has no field \"{name}\"."));
        };
        if id == 0 {
            return Err(format!("Cannot read \"{name}\" of null."));
        }
        let (_, class) = self
            .vm
            .conn
            .object_type(id)
            .map_err(|error| failed(&error))?;
        if (tag == TAG_ARRAY || self.vm.signature(class).is_ok_and(|s| s.starts_with('[')))
            && name == "length"
        {
            let length = self
                .vm
                .conn
                .array_length(id)
                .map_err(|error| failed(&error))?;
            return Ok(Value::Int(i32::try_from(length).unwrap_or(i32::MAX)));
        }
        let (owner, field) = self
            .find_field(class, name)
            .ok_or_else(|| format!("There is no field \"{name}\"."))?;
        let values = if field.is_static() {
            self.vm.conn.static_values(owner, &[field.id])
        } else {
            self.vm.conn.object_values(id, &[field.id])
        };
        values
            .map_err(|error| failed(&error))?
            .into_iter()
            .next()
            .ok_or_else(|| "The program gave no value.".to_owned())
    }

    fn assign_field(&mut self, object: &Value, name: &str, value: &Value) -> Result<(), String> {
        let Value::Object(_, id) = *object else {
            return Err(format!("A primitive has no field \"{name}\"."));
        };
        let (_, class) = self
            .vm
            .conn
            .object_type(id)
            .map_err(|error| failed(&error))?;
        let (owner, field) = self
            .find_field(class, name)
            .ok_or_else(|| format!("There is no field \"{name}\"."))?;
        let value = self.coerced(value, &field.signature)?;
        if field.is_static() {
            self.vm.conn.set_static_value(owner, field.id, &value)
        } else {
            self.vm.conn.set_object_value(id, field.id, &value)
        }
        .map_err(|error| failed(&error))
    }

    fn static_field(&mut self, class: &str, name: &str) -> Result<Value, String> {
        let id = self.class_named(class)?;
        let (owner, field) = self
            .find_field(id, name)
            .filter(|(_, field)| field.is_static())
            .ok_or_else(|| format!("{class} has no static field \"{name}\"."))?;
        self.vm
            .conn
            .static_values(owner, &[field.id])
            .map_err(|error| failed(&error))?
            .into_iter()
            .next()
            .ok_or_else(|| "The program gave no value.".to_owned())
    }

    fn element(&mut self, array: &Value, index: i32) -> Result<Value, String> {
        let Value::Object(_, id) = *array else {
            return Err("Only an array has elements.".to_owned());
        };
        if id == 0 {
            return Err("Cannot read an element of null.".to_owned());
        }
        let length = self
            .vm
            .conn
            .array_length(id)
            .map_err(|error| failed(&error))?;
        let at = usize::try_from(index)
            .ok()
            .filter(|at| *at < length)
            .ok_or_else(|| format!("Index {index} is out of bounds for length {length}."))?;
        self.vm
            .conn
            .array_values(id, at, 1)
            .map_err(|error| failed(&error))?
            .into_iter()
            .next()
            .ok_or_else(|| "The program gave no value.".to_owned())
    }

    fn assign_element(&mut self, array: &Value, index: i32, value: &Value) -> Result<(), String> {
        let Value::Object(_, id) = *array else {
            return Err("Only an array has elements.".to_owned());
        };
        let (_, class) = self
            .vm
            .conn
            .object_type(id)
            .map_err(|error| failed(&error))?;
        let signature = self.vm.signature(class).map_err(|error| failed(&error))?;
        let value = self.coerced(value, crate::signature::element_of(&signature))?;
        let at = usize::try_from(index).map_err(|_| format!("Index {index} is out of bounds."))?;
        self.vm
            .conn
            .set_array_value(id, at, &value)
            .map_err(|error| failed(&error))
    }

    fn call(&mut self, object: &Value, name: &str, arguments: &[Value]) -> Result<Value, String> {
        let Value::Object(_, id) = *object else {
            return Err(format!("A primitive has no method \"{name}\"."));
        };
        if id == 0 {
            return Err(format!("Cannot call \"{name}\" on null."));
        }
        let (_, class) = self
            .vm
            .conn
            .object_type(id)
            .map_err(|error| failed(&error))?;
        self.call_method(Some(id), class, name, arguments)
    }

    fn call_static(
        &mut self,
        class: &str,
        name: &str,
        arguments: &[Value],
    ) -> Result<Value, String> {
        let id = self.class_named(class)?;
        self.call_method(None, id, name, arguments)
    }

    fn make_string(&mut self, text: &str) -> Result<Value, String> {
        self.vm
            .conn
            .create_string(text)
            .map(|id| Value::Object(crate::jdwp::TAG_STRING, id))
            .map_err(|error| failed(&error))
    }

    fn unbox(&mut self, value: &Value) -> Result<Option<Value>, String> {
        Ok(self.unboxed(value))
    }

    fn text(&mut self, value: &Value) -> Result<String, String> {
        Ok(match *value {
            Value::Boolean(flag) => flag.to_string(),
            Value::Byte(number) => number.to_string(),
            Value::Short(number) => number.to_string(),
            Value::Int(number) => number.to_string(),
            Value::Long(number) => number.to_string(),
            Value::Float(number) => java_float(number),
            Value::Double(number) => java_double(number),
            Value::Char(unit) => char::from_u32(u32::from(unit))
                .unwrap_or('\u{fffd}')
                .to_string(),
            Value::Void => String::new(),
            Value::Object(_, 0) => "null".to_owned(),
            Value::Object(crate::jdwp::TAG_STRING, id) => self
                .vm
                .conn
                .string_value(id)
                .map_err(|error| failed(&error))?,
            Value::Object(_, id) => {
                let (_, class) = self
                    .vm
                    .conn
                    .object_type(id)
                    .map_err(|error| failed(&error))?;
                let result = self.call_method(Some(id), class, "toString", &[])?;
                self.string_of(&result).unwrap_or_else(|| "null".to_owned())
            }
        })
    }

    fn instance_of(&mut self, object: &Value, kind: &str) -> Result<bool, String> {
        let Value::Object(_, id) = *object else {
            return Err("Only an object can be tested for its type.".to_owned());
        };
        let (_, class) = self
            .vm
            .conn
            .object_type(id)
            .map_err(|error| failed(&error))?;
        if kind.ends_with("[]") {
            let wanted = self.type_signature(kind)?;
            return Ok(*self.vm.signature(class).map_err(|error| failed(&error))? == *wanted);
        }
        let wanted = self.class_named(kind)?;
        let mut queue = vec![class];
        let mut seen = Vec::new();
        while let Some(current) = queue.pop() {
            if current == wanted {
                return Ok(true);
            }
            if current == 0 || seen.contains(&current) {
                continue;
            }
            seen.push(current);
            queue.push(self.vm.superclass(current));
            queue.extend(self.vm.interfaces(current).iter().copied());
        }
        Ok(false)
    }

    fn construct(&mut self, class: &str, arguments: &[Value]) -> Result<Value, String> {
        let id = self.class_named(class)?;
        self.make_object(id, arguments)
    }

    fn new_array(&mut self, element: &str, length: i32) -> Result<Value, String> {
        let signature = format!("[{}", self.type_signature(element)?);
        let class = self
            .vm
            .conn
            .classes_by_signature(&signature)
            .map_err(|error| failed(&error))?
            .into_iter()
            .next()
            .ok_or_else(|| {
                format!(
                    "The program has not used arrays of {element} yet, so the debugger cannot make one."
                )
            })?;
        let length =
            usize::try_from(length).map_err(|_| "The length cannot be negative.".to_owned())?;
        self.vm
            .conn
            .new_array(class.id, length)
            .map_err(|error| failed(&error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parameters_of_a_signature_are_split() {
        assert_eq!(parameters("()V"), Vec::<String>::new());
        assert_eq!(
            parameters("(I[JLjava/lang/String;[[D)V"),
            ["I", "[J", "Ljava/lang/String;", "[[D"]
        );
        assert_eq!(
            parameters("(Ljava/util/List;Z)Ljava/lang/Object;"),
            ["Ljava/util/List;", "Z"]
        );
    }

    #[test]
    fn an_argument_fits_a_parameter_by_how_little_it_changes() {
        assert!(fit(&Value::Int(1), "I") > fit(&Value::Int(1), "J"));
        assert!(fit(&Value::Int(1), "J") > fit(&Value::Int(1), "D"));
        assert_eq!(fit(&Value::Boolean(true), "I"), None);
        assert_eq!(fit(&Value::Double(1.0), "I"), None);
        assert!(fit(&Value::null(), "Ljava/lang/String;").is_some());
        // A number is boxed to be given as an object.
        assert!(fit(&Value::Int(1), "Ljava/lang/Object;").is_some());
        assert_eq!(fit(&Value::Object(b'L', 4), "I"), None);
    }

    #[test]
    fn a_class_inside_another_is_known_by_the_name_with_a_dollar() {
        assert_eq!(
            nested_spellings("java.util.Map.Entry"),
            ["java.util.Map$Entry", "java.util$Map$Entry"]
        );
        assert_eq!(nested_spellings("Demo.Person"), ["Demo$Person"]);
        assert_eq!(nested_spellings("Person"), Vec::<String>::new());
    }

    #[test]
    fn widening_follows_java() {
        assert_eq!(widened(&Value::Int(3), b'J'), Value::Long(3));
        assert_eq!(widened(&Value::Char(66), b'I'), Value::Int(66));
        assert_eq!(widened(&Value::Int(2), b'D'), Value::Double(2.0));
        assert_eq!(widened(&Value::Long(7), b'F'), Value::Float(7.0));
    }
}
