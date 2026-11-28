//! Working out the value of an expression in a stopped program, with what the program has:
//! its variables, its fields and the methods it can be asked to call.

use super::parse::Expr;
use crate::jdwp::{TAG_STRING, Value};

/// Where an expression's names are found, and what can be asked of the program.
pub trait Target {
    /// The local variable, or the field of `this`, or the static field of the class of the
    /// frame, called `name`; `None` when there is no such.
    fn variable(&mut self, name: &str) -> Result<Option<Value>, String>;
    /// `this`, which is `null` in a static method.
    fn this(&mut self) -> Result<Value, String>;
    /// Changes the variable called `name`, as [`variable`](Self::variable) finds it.
    fn assign_variable(&mut self, name: &str, value: &Value) -> Result<(), String>;
    /// The full name of the class `name` stands for, which may be written short: `Math`.
    fn class(&mut self, name: &str) -> Option<String>;
    /// The field `name` of an object, which also answers `length` of an array.
    fn field(&mut self, object: &Value, name: &str) -> Result<Value, String>;
    /// Changes the field `name` of an object.
    fn assign_field(&mut self, object: &Value, name: &str, value: &Value) -> Result<(), String>;
    /// The static field `name` of the class `class`.
    fn static_field(&mut self, class: &str, name: &str) -> Result<Value, String>;
    /// The element `index` of an array.
    fn element(&mut self, array: &Value, index: i32) -> Result<Value, String>;
    /// Changes an element of an array.
    fn assign_element(&mut self, array: &Value, index: i32, value: &Value) -> Result<(), String>;
    /// Calls the method `name` of an object, with the `arguments`.
    fn call(&mut self, object: &Value, name: &str, arguments: &[Value]) -> Result<Value, String>;
    /// Calls the static method `name` of the class `class`.
    fn call_static(
        &mut self,
        class: &str,
        name: &str,
        arguments: &[Value],
    ) -> Result<Value, String>;
    /// Makes a string of the program's own.
    fn make_string(&mut self, text: &str) -> Result<Value, String>;
    /// The primitive inside a box (`Integer`, `Boolean`), or `None` for anything else.
    fn unbox(&mut self, value: &Value) -> Result<Option<Value>, String>;
    /// How the program writes a value as text, which concatenation uses.
    fn text(&mut self, value: &Value) -> Result<String, String>;
    /// Whether an object is an instance of the type `kind`: a class by its full name, or an
    /// array type as it is written, with its `[]`.
    fn instance_of(&mut self, object: &Value, kind: &str) -> Result<bool, String>;
    /// A new object of the class `class`, made by the constructor that fits `arguments`.
    fn construct(&mut self, class: &str, arguments: &[Value]) -> Result<Value, String>;
    /// A new array of `length` elements of the type `element`, as it is written: `int`,
    /// `String`, `java.util.List`, `int[]`.
    fn new_array(&mut self, element: &str, length: i32) -> Result<Value, String>;
}

/// What a name may stand for before it is known which.
enum Val {
    /// A value of the program.
    Value(Value),
    /// A class, by its full name.
    Class(String),
    /// The start of a qualified name: `java.util`.
    Package(String),
}

/// Works out `expression` in `target`.
pub fn evaluate(expression: &Expr, target: &mut dyn Target) -> Result<Value, String> {
    match eval(expression, target)? {
        Val::Value(value) => Ok(value),
        Val::Class(name) | Val::Package(name) => Err(format!("\"{name}\" is not a value.")),
    }
}

fn value(expression: &Expr, target: &mut dyn Target) -> Result<Value, String> {
    evaluate(expression, target)
}

fn eval(expression: &Expr, target: &mut dyn Target) -> Result<Val, String> {
    Ok(Val::Value(match expression {
        Expr::Null => Value::null(),
        Expr::Bool(flag) => Value::Boolean(*flag),
        Expr::Int(number, true) => Value::Long(*number),
        Expr::Int(number, false) => Value::Int(
            i32::try_from(*number)
                // A hexadecimal number of eight digits wraps to a negative one.
                .or_else(|_| u32::try_from(*number).map(u32::cast_signed))
                .map_err(|_| format!("{number} is too big for an int."))?,
        ),
        #[expect(clippy::cast_possible_truncation, reason = "a float is narrower")]
        Expr::Float(number, true) => Value::Float(*number as f32),
        Expr::Float(number, false) => Value::Double(*number),
        Expr::Char(unit) => Value::Char(*unit),
        Expr::Str(text) => target.make_string(text)?,
        Expr::This => target.this()?,
        Expr::Name(name) => return name_of(name, target),
        Expr::Field(inner, name) => return field_of(inner, name, target),
        Expr::Index(array, index) => {
            let array = value(array, target)?;
            let index = as_int(&value(index, target)?, target)?;
            target.element(&array, index)?
        }
        Expr::Call(receiver, name, arguments) => {
            call(receiver.as_deref(), name, arguments, target)?
        }
        Expr::Unary(op, operand) => unary(op, &value(operand, target)?, target)?,
        Expr::Binary("&&", left, right) => {
            let left = as_bool(&value(left, target)?, target)?;
            Value::Boolean(left && as_bool(&value(right, target)?, target)?)
        }
        Expr::Binary("||", left, right) => {
            let left = as_bool(&value(left, target)?, target)?;
            Value::Boolean(left || as_bool(&value(right, target)?, target)?)
        }
        Expr::Binary(op, left, right) => {
            let (left, right) = (value(left, target)?, value(right, target)?);
            binary(op, &left, &right, target)?
        }
        Expr::Conditional(condition, then, otherwise) => {
            let chosen = if as_bool(&value(condition, target)?, target)? {
                then
            } else {
                otherwise
            };
            return eval(chosen, target);
        }
        Expr::Cast(kind, operand) => cast(kind, &value(operand, target)?, target)?,
        Expr::Assign(place, new) => {
            let new = value(new, target)?;
            assign(place, &new, target)?;
            new
        }
        Expr::InstanceOf(operand, kind) => instance_of(operand, kind, target)?,
        Expr::New(kind, arguments) => {
            let class = known_class(kind, target)?;
            let arguments = values(arguments, target)?;
            target.construct(&class, &arguments)?
        }
        Expr::NewArray(kind, length, items) => new_array(kind, length.as_deref(), items, target)?,
    }))
}

/// The full name of the class `name` stands for, or why there is none.
fn known_class(name: &str, target: &mut dyn Target) -> Result<String, String> {
    target
        .class(name)
        .ok_or_else(|| format!("There is no class \"{name}\" in the program."))
}

/// The values of `expressions`, in order.
fn values(expressions: &[Expr], target: &mut dyn Target) -> Result<Vec<Value>, String> {
    expressions
        .iter()
        .map(|expression| value(expression, target))
        .collect()
}

/// `operand instanceof kind`: false for `null`, as in Java.
fn instance_of(operand: &Expr, kind: &str, target: &mut dyn Target) -> Result<Value, String> {
    let object = value(operand, target)?;
    if !matches!(object, Value::Object(..)) {
        return Err("Only an object can be tested for its type.".to_owned());
    }
    if object.is_null() {
        return Ok(Value::Boolean(false));
    }
    let kind = if kind.ends_with("[]") {
        kind.to_owned()
    } else {
        known_class(kind, target)?
    };
    Ok(Value::Boolean(target.instance_of(&object, &kind)?))
}

/// `new kind[length]`, or `new kind[] {items}` when the items are listed.
fn new_array(
    kind: &str,
    length: Option<&Expr>,
    items: &[Expr],
    target: &mut dyn Target,
) -> Result<Value, String> {
    let element = if kind.ends_with("[]") || is_primitive(kind) {
        kind.to_owned()
    } else {
        known_class(kind, target)?
    };
    let size = match length {
        Some(length) => {
            let size = as_int(&value(length, target)?, target)?;
            if size < 0 {
                return Err(format!("An array cannot have {size} elements."));
            }
            size
        }
        None => i32::try_from(items.len()).map_err(|_| "There are too many items.".to_owned())?,
    };
    let array = target.new_array(&element, size)?;
    for (index, item) in (0..).zip(items) {
        let item = value(item, target)?;
        target.assign_element(&array, index, &item)?;
    }
    Ok(array)
}

/// Whether `name` is one of the types that are no objects.
fn is_primitive(name: &str) -> bool {
    matches!(
        name,
        "boolean" | "byte" | "char" | "short" | "int" | "long" | "float" | "double"
    )
}

/// A name alone: a variable, else a class, else the start of a package.
fn name_of(name: &str, target: &mut dyn Target) -> Result<Val, String> {
    if let Some(found) = target.variable(name)? {
        return Ok(Val::Value(found));
    }
    if let Some(class) = target.class(name) {
        return Ok(Val::Class(class));
    }
    if name.chars().next().is_some_and(char::is_lowercase) {
        // It may begin a package, such as `java`; a call or a field will tell.
        return Ok(Val::Package(name.to_owned()));
    }
    Err(format!("\"{name}\" is not a variable here."))
}

fn field_of(inner: &Expr, name: &str, target: &mut dyn Target) -> Result<Val, String> {
    match eval(inner, target)? {
        Val::Value(object) => Ok(Val::Value(target.field(&object, name)?)),
        Val::Class(class) => {
            if let Ok(found) = target.static_field(&class, name) {
                return Ok(Val::Value(found));
            }
            let nested = format!("{class}${name}");
            target
                .class(&nested)
                .map(Val::Class)
                .ok_or_else(|| format!("{class} has no static field \"{name}\"."))
        }
        Val::Package(package) => {
            let full = format!("{package}.{name}");
            Ok(match target.class(&full) {
                Some(class) => Val::Class(class),
                None => Val::Package(full),
            })
        }
    }
}

fn call(
    receiver: Option<&Expr>,
    name: &str,
    arguments: &[Expr],
    target: &mut dyn Target,
) -> Result<Value, String> {
    let arguments = values(arguments, target)?;
    let Some(receiver) = receiver else {
        // Kotlin makes an object by calling its class, which no method of the program is
        // called like.
        if name.chars().next().is_some_and(char::is_uppercase)
            && let Some(class) = target.class(name)
        {
            return target.construct(&class, &arguments);
        }
        let this = target.this()?;
        return target.call(&this, name, &arguments);
    };
    match eval(receiver, target)? {
        Val::Value(object) => target.call(&object, name, &arguments),
        Val::Class(class) => target.call_static(&class, name, &arguments),
        Val::Package(package) => Err(format!("\"{package}\" is not a variable or a class here.")),
    }
}

fn assign(place: &Expr, new: &Value, target: &mut dyn Target) -> Result<(), String> {
    match place {
        Expr::Name(name) => target.assign_variable(name, new),
        Expr::Field(inner, name) => match eval(inner, target)? {
            Val::Value(object) => target.assign_field(&object, name, new),
            _ => Err(format!("\"{name}\" cannot be set here.")),
        },
        Expr::Index(array, index) => {
            let array = value(array, target)?;
            let index = as_int(&value(index, target)?, target)?;
            target.assign_element(&array, index, new)
        }
        _ => Err("Only a variable, a field or an element can be set.".to_owned()),
    }
}

/// A primitive value, unboxed when it is a box.
fn primitive(value: &Value, target: &mut dyn Target) -> Result<Value, String> {
    if matches!(value, Value::Object(..)) {
        if value.is_null() {
            return Err("The value is null.".to_owned());
        }
        return target
            .unbox(value)?
            .ok_or_else(|| "That is not a number.".to_owned());
    }
    Ok(*value)
}

fn as_bool(value: &Value, target: &mut dyn Target) -> Result<bool, String> {
    match primitive(value, target)? {
        Value::Boolean(flag) => Ok(flag),
        _ => Err("A condition has to be true or false.".to_owned()),
    }
}

fn as_int(value: &Value, target: &mut dyn Target) -> Result<i32, String> {
    match numeric(&primitive(value, target)?)? {
        Number::Int(number) => Ok(number),
        Number::Long(number) => {
            i32::try_from(number).map_err(|_| "The number is too big.".to_owned())
        }
        _ => Err("An index has to be a whole number.".to_owned()),
    }
}

/// What arithmetic works on, after the promotion Java does: nothing is smaller than an `int`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Number {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
}

fn numeric(value: &Value) -> Result<Number, String> {
    Ok(match *value {
        Value::Byte(number) => Number::Int(i32::from(number)),
        Value::Short(number) => Number::Int(i32::from(number)),
        Value::Char(unit) => Number::Int(i32::from(unit)),
        Value::Int(number) => Number::Int(number),
        Value::Long(number) => Number::Long(number),
        Value::Float(number) => Number::Float(number),
        Value::Double(number) => Number::Double(number),
        _ => return Err("That is not a number.".to_owned()),
    })
}

fn is_string(value: &Value) -> bool {
    matches!(value, Value::Object(TAG_STRING, id) if *id != 0)
}

fn unary(op: &str, operand: &Value, target: &mut dyn Target) -> Result<Value, String> {
    if op == "!" {
        return Ok(Value::Boolean(!as_bool(operand, target)?));
    }
    let number = numeric(&primitive(operand, target)?)?;
    Ok(match (op, number) {
        ("+", number) => number_value(number),
        ("-", Number::Int(number)) => Value::Int(number.wrapping_neg()),
        ("-", Number::Long(number)) => Value::Long(number.wrapping_neg()),
        ("-", Number::Float(number)) => Value::Float(-number),
        ("-", Number::Double(number)) => Value::Double(-number),
        ("~", Number::Int(number)) => Value::Int(!number),
        ("~", Number::Long(number)) => Value::Long(!number),
        _ => return Err(format!("\"{op}\" does not apply to that.")),
    })
}

fn number_value(number: Number) -> Value {
    match number {
        Number::Int(number) => Value::Int(number),
        Number::Long(number) => Value::Long(number),
        Number::Float(number) => Value::Float(number),
        Number::Double(number) => Value::Double(number),
    }
}

fn binary(op: &str, left: &Value, right: &Value, target: &mut dyn Target) -> Result<Value, String> {
    if op == "+" && (is_string(left) || is_string(right)) {
        let text = format!("{}{}", target.text(left)?, target.text(right)?);
        return target.make_string(&text);
    }
    // Two references are the same when they are the same object.
    if matches!(op, "==" | "!=")
        && matches!(left, Value::Object(..))
        && matches!(right, Value::Object(..))
    {
        let same = matches!((left, right), (Value::Object(_, a), Value::Object(_, b)) if a == b);
        return Ok(Value::Boolean(same == (op == "==")));
    }
    let (left, right) = (primitive(left, target)?, primitive(right, target)?);
    if let (Value::Boolean(left), Value::Boolean(right)) = (left, right) {
        return Ok(Value::Boolean(match op {
            "==" => left == right,
            "!=" => left != right,
            "&" => left & right,
            "|" => left | right,
            "^" => left ^ right,
            _ => return Err(format!("\"{op}\" does not apply to true and false.")),
        }));
    }
    match (numeric(&left)?, numeric(&right)?) {
        (Number::Double(_), _) | (_, Number::Double(_)) => {
            floating(op, widen(&left), widen(&right), false)
        }
        (Number::Float(_), _) | (_, Number::Float(_)) => {
            floating(op, widen(&left), widen(&right), true)
        }
        (Number::Long(_), _) | (_, Number::Long(_)) => {
            let shift = matches!(op, "<<" | ">>" | ">>>");
            let (a, b) = (whole(&left), whole(&right));
            // A shift has the type of its left operand only.
            let int_left = matches!(numeric(&left)?, Number::Int(_));
            if shift && int_left {
                return integer(op, a, b, false);
            }
            integer(op, a, b, true)
        }
        _ => integer(op, whole(&left), whole(&right), false),
    }
}

fn whole(value: &Value) -> i64 {
    match numeric(value) {
        Ok(Number::Int(number)) => i64::from(number),
        Ok(Number::Long(number)) => number,
        _ => 0,
    }
}

fn widen(value: &Value) -> f64 {
    match numeric(value) {
        Ok(Number::Int(number)) => f64::from(number),
        #[expect(clippy::cast_precision_loss, reason = "that is what Java does")]
        Ok(Number::Long(number)) => number as f64,
        Ok(Number::Float(number)) => f64::from(number),
        Ok(Number::Double(number)) => number,
        Err(_) => 0.0,
    }
}

#[expect(clippy::float_cmp, reason = "Java compares decimal numbers exactly")]
fn floating(op: &str, a: f64, b: f64, single: bool) -> Result<Value, String> {
    let make = |number: f64| {
        if single {
            #[expect(clippy::cast_possible_truncation, reason = "that is what Java does")]
            Value::Float(number as f32)
        } else {
            Value::Double(number)
        }
    };
    Ok(match op {
        "+" => make(a + b),
        "-" => make(a - b),
        "*" => make(a * b),
        "/" => make(a / b),
        "%" => make(a % b),
        "<" => Value::Boolean(a < b),
        ">" => Value::Boolean(a > b),
        "<=" => Value::Boolean(a <= b),
        ">=" => Value::Boolean(a >= b),
        "==" => Value::Boolean(a == b),
        "!=" => Value::Boolean(a != b),
        _ => return Err(format!("\"{op}\" does not apply to decimal numbers.")),
    })
}

fn integer(op: &str, a: i64, b: i64, long: bool) -> Result<Value, String> {
    let make = |number: i64| {
        if long {
            Value::Long(number)
        } else {
            #[expect(clippy::cast_possible_truncation, reason = "an int wraps")]
            Value::Int(number as i32)
        }
    };
    let bits = if long { 63 } else { 31 };
    let amount = u32::try_from(b & bits).unwrap_or(0);
    Ok(match op {
        "+" => make(a.wrapping_add(b)),
        "-" => make(a.wrapping_sub(b)),
        "*" => make(a.wrapping_mul(b)),
        "/" | "%" if b == 0 => return Err("/ by zero".to_owned()),
        "/" => make(a.wrapping_div(b)),
        "%" => make(a.wrapping_rem(b)),
        "&" => make(a & b),
        "|" => make(a | b),
        "^" => make(a ^ b),
        "<<" => make(a.wrapping_shl(amount)),
        ">>" => make(a.wrapping_shr(amount)),
        ">>>" if long => make(a.cast_unsigned().wrapping_shr(amount).cast_signed()),
        ">>>" => make(i64::from(
            #[expect(clippy::cast_possible_truncation, reason = "an int wraps")]
            (a as i32)
                .cast_unsigned()
                .wrapping_shr(amount)
                .cast_signed(),
        )),
        "<" => Value::Boolean(a < b),
        ">" => Value::Boolean(a > b),
        "<=" => Value::Boolean(a <= b),
        ">=" => Value::Boolean(a >= b),
        "==" => Value::Boolean(a == b),
        "!=" => Value::Boolean(a != b),
        _ => return Err(format!("\"{op}\" does not apply to whole numbers.")),
    })
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a cast does that"
)]
fn cast(kind: &str, operand: &Value, target: &mut dyn Target) -> Result<Value, String> {
    let from = primitive(operand, target)?;
    if kind == "boolean" {
        return match from {
            Value::Boolean(_) => Ok(from),
            _ => Err("Only true and false are a boolean.".to_owned()),
        };
    }
    let number = numeric(&from)?;
    let whole = match number {
        Number::Int(number) => i64::from(number),
        Number::Long(number) => number,
        Number::Float(number) => number as i64,
        Number::Double(number) => number as i64,
    };
    let decimal = widen(&from);
    Ok(match kind {
        "byte" => Value::Byte(whole as i8),
        "short" => Value::Short(whole as i16),
        "char" => Value::Char(whole as u16),
        "int" => Value::Int(whole as i32),
        "long" => Value::Long(whole),
        "float" => Value::Float(decimal as f32),
        "double" => Value::Double(decimal),
        _ => return Err(format!("\"{kind}\" is not a type to cast to.")),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::parse::parse;
    use super::*;

    /// A program with a few variables and strings.
    #[derive(Default)]
    struct Fake {
        variables: HashMap<String, Value>,
        strings: Vec<String>,
        /// What was made with `new`, as it was asked for.
        made: Vec<String>,
    }

    /// The place of a string in the program's list.
    fn to_index(id: u64) -> usize {
        usize::try_from(id).expect("small") - 1
    }

    impl Fake {
        fn string(&mut self, text: &str) -> Value {
            self.strings.push(text.to_owned());
            Value::Object(TAG_STRING, u64::try_from(self.strings.len()).expect("few"))
        }
    }

    impl Target for Fake {
        fn variable(&mut self, name: &str) -> Result<Option<Value>, String> {
            Ok(self.variables.get(name).copied())
        }
        fn this(&mut self) -> Result<Value, String> {
            Ok(Value::null())
        }
        fn assign_variable(&mut self, name: &str, value: &Value) -> Result<(), String> {
            self.variables.insert(name.to_owned(), *value);
            Ok(())
        }
        fn class(&mut self, name: &str) -> Option<String> {
            match name {
                "Math" => Some("java.lang.Math".to_owned()),
                "String" => Some("java.lang.String".to_owned()),
                "StringBuilder" => Some("java.lang.StringBuilder".to_owned()),
                "CharSequence" => Some("java.lang.CharSequence".to_owned()),
                "java.lang.Math" | "java.lang.String" | "java.lang.CharSequence" => {
                    Some(name.to_owned())
                }
                _ => None,
            }
        }
        fn field(&mut self, _: &Value, name: &str) -> Result<Value, String> {
            if name == "length" {
                Ok(Value::Int(3))
            } else {
                Err(format!("no field {name}"))
            }
        }
        fn assign_field(&mut self, _: &Value, _: &str, _: &Value) -> Result<(), String> {
            Err("no".to_owned())
        }
        fn static_field(&mut self, class: &str, name: &str) -> Result<Value, String> {
            match (class, name) {
                ("java.lang.Math", "PI") => Ok(Value::Double(3.0)),
                _ => Err("no".to_owned()),
            }
        }
        fn element(&mut self, _: &Value, index: i32) -> Result<Value, String> {
            Ok(Value::Int(index * 10))
        }
        fn assign_element(&mut self, _: &Value, _: i32, _: &Value) -> Result<(), String> {
            Ok(())
        }
        fn call(&mut self, object: &Value, name: &str, _: &[Value]) -> Result<Value, String> {
            match (object, name) {
                (Value::Object(TAG_STRING, id), "length") => Ok(Value::Int(
                    i32::try_from(self.strings[to_index(*id)].len()).expect("short"),
                )),
                _ => Err(format!("no method {name}")),
            }
        }
        fn call_static(
            &mut self,
            class: &str,
            name: &str,
            arguments: &[Value],
        ) -> Result<Value, String> {
            match (class, name, arguments) {
                ("java.lang.Math", "max", [Value::Int(a), Value::Int(b)]) => {
                    Ok(Value::Int(*a.max(b)))
                }
                _ => Err("no".to_owned()),
            }
        }
        fn make_string(&mut self, text: &str) -> Result<Value, String> {
            Ok(self.string(text))
        }
        fn unbox(&mut self, _: &Value) -> Result<Option<Value>, String> {
            Ok(None)
        }
        fn text(&mut self, value: &Value) -> Result<String, String> {
            Ok(match value {
                Value::Int(number) => number.to_string(),
                Value::Object(TAG_STRING, id) => self.strings[to_index(*id)].clone(),
                other => format!("{other:?}"),
            })
        }
        fn instance_of(&mut self, object: &Value, kind: &str) -> Result<bool, String> {
            // Strings are `java.lang.String` and `java.lang.CharSequence`, and nothing else.
            Ok(matches!(
                (object, kind),
                (
                    Value::Object(TAG_STRING, _),
                    "java.lang.String" | "java.lang.CharSequence" | "java.lang.Object"
                )
            ))
        }
        fn construct(&mut self, class: &str, arguments: &[Value]) -> Result<Value, String> {
            self.made.push(format!("{class}{arguments:?}"));
            Ok(Value::Object(b'L', 100 + self.made.len() as u64))
        }
        fn new_array(&mut self, element: &str, length: i32) -> Result<Value, String> {
            self.made.push(format!("{element}[{length}]"));
            Ok(Value::Object(b'[', 200 + self.made.len() as u64))
        }
    }

    fn run(text: &str, fake: &mut Fake) -> Result<Value, String> {
        evaluate(&parse(text).expect("parses"), fake)
    }

    fn with(variables: &[(&str, Value)]) -> Fake {
        Fake {
            variables: variables
                .iter()
                .map(|(name, value)| ((*name).to_owned(), *value))
                .collect(),
            ..Fake::default()
        }
    }

    #[test]
    fn arithmetic_promotes_as_java_does() {
        let mut fake = with(&[
            ("i", Value::Int(7)),
            ("l", Value::Long(2)),
            ("d", Value::Double(0.5)),
        ]);
        assert_eq!(run("i / 2", &mut fake), Ok(Value::Int(3)));
        assert_eq!(run("i % 4", &mut fake), Ok(Value::Int(3)));
        assert_eq!(run("i * l", &mut fake), Ok(Value::Long(14)));
        assert_eq!(run("i + d", &mut fake), Ok(Value::Double(7.5)));
        assert_eq!(run("2147483647 + 1", &mut fake), Ok(Value::Int(i32::MIN)));
        assert_eq!(run("-i", &mut fake), Ok(Value::Int(-7)));
        assert_eq!(run("1 << 3", &mut fake), Ok(Value::Int(8)));
        assert_eq!(run("-1 >>> 28", &mut fake), Ok(Value::Int(15)));
        assert_eq!(run("i / 0", &mut fake), Err("/ by zero".to_owned()));
    }

    #[test]
    fn comparisons_and_logic_give_booleans() {
        let mut fake = with(&[("n", Value::Int(5)), ("ok", Value::Boolean(true))]);
        assert_eq!(run("n > 3 && n < 10", &mut fake), Ok(Value::Boolean(true)));
        assert_eq!(run("n == 4 || !ok", &mut fake), Ok(Value::Boolean(false)));
        assert_eq!(run("n >= 5 ? 1 : 2", &mut fake), Ok(Value::Int(1)));
        assert_eq!(run("ok & false", &mut fake), Ok(Value::Boolean(false)));
        assert_eq!(run("n != 5", &mut fake), Ok(Value::Boolean(false)));
        assert_eq!(run("1.5 < 2", &mut fake), Ok(Value::Boolean(true)));
    }

    #[test]
    fn casts_convert_the_way_java_converts() {
        let mut fake = with(&[("d", Value::Double(3.9)), ("c", Value::Char(65))]);
        assert_eq!(run("(int) d", &mut fake), Ok(Value::Int(3)));
        assert_eq!(run("(char) (c + 1)", &mut fake), Ok(Value::Char(66)));
        assert_eq!(run("(double) 1 / 2", &mut fake), Ok(Value::Double(0.5)));
        assert_eq!(run("(byte) 300", &mut fake), Ok(Value::Byte(44)));
    }

    #[test]
    fn names_are_variables_then_classes_then_packages() {
        let mut fake = with(&[("n", Value::Int(4))]);
        assert_eq!(run("Math.max(n, 9)", &mut fake), Ok(Value::Int(9)));
        assert_eq!(
            run("java.lang.Math.max(1, 2)", &mut fake),
            Ok(Value::Int(2))
        );
        assert_eq!(run("Math.PI", &mut fake), Ok(Value::Double(3.0)));
        assert!(run("nobody", &mut fake).is_err());
        assert!(run("Nobody", &mut fake).is_err());
        assert!(run("Math", &mut fake).is_err());
    }

    #[test]
    fn strings_are_joined_and_arrays_are_indexed() {
        let mut fake = with(&[("n", Value::Int(4)), ("a", Value::Object(b'[', 9))]);
        let joined = run("\"n=\" + n", &mut fake).expect("a string");
        assert_eq!(fake.text(&joined), Ok("n=4".to_owned()));
        assert_eq!(run("a[2] + a.length", &mut fake), Ok(Value::Int(23)));
        assert_eq!(run("\"abc\".length()", &mut fake), Ok(Value::Int(3)));
    }

    #[test]
    fn instanceof_tests_the_type_and_is_false_for_null() {
        let mut fake = with(&[("n", Value::Int(1)), ("none", Value::null())]);
        let text = run("\"a\"", &mut fake).expect("a string");
        fake.variables.insert("s".to_owned(), text);
        assert_eq!(
            run("s instanceof String", &mut fake),
            Ok(Value::Boolean(true))
        );
        assert_eq!(
            run("s is CharSequence", &mut fake),
            Ok(Value::Boolean(true))
        );
        assert_eq!(
            run("s instanceof Math", &mut fake),
            Ok(Value::Boolean(false))
        );
        assert_eq!(
            run("none instanceof String", &mut fake),
            Ok(Value::Boolean(false))
        );
        assert_eq!(
            run("s instanceof String && n > 0", &mut fake),
            Ok(Value::Boolean(true))
        );
        assert!(run("n instanceof String", &mut fake).is_err());
        assert!(run("s instanceof Nobody", &mut fake).is_err());
    }

    #[test]
    fn new_makes_an_object_with_the_arguments_or_an_array_of_a_length_or_of_items() {
        let mut fake = with(&[("n", Value::Int(2))]);
        assert!(matches!(
            run("new StringBuilder(n + 1)", &mut fake),
            Ok(Value::Object(b'L', _))
        ));
        assert_eq!(fake.made, ["java.lang.StringBuilder[Int(3)]"]);
        // Kotlin calls the class.
        assert!(run("StringBuilder()", &mut fake).is_ok());
        assert_eq!(fake.made[1], "java.lang.StringBuilder[]");
        assert!(run("new int[n]", &mut fake).is_ok());
        assert_eq!(fake.made[2], "int[2]");
        assert!(run("new String[] {\"a\", \"b\"}", &mut fake).is_ok());
        assert_eq!(fake.made[3], "java.lang.String[2]");
        assert!(run("new int[-1]", &mut fake).is_err());
        assert!(run("new Nobody()", &mut fake).is_err());
    }

    #[test]
    fn an_assignment_sets_a_variable_and_gives_its_value() {
        let mut fake = with(&[("n", Value::Int(4))]);
        assert_eq!(run("n = n * 2", &mut fake), Ok(Value::Int(8)));
        assert_eq!(fake.variables["n"], Value::Int(8));
        assert!(run("1 = 2", &mut fake).is_err());
    }
}
