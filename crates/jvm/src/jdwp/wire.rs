//! How the Java Debug Wire Protocol writes its values: big-endian numbers, texts that are a
//! length and bytes, and identifiers whose size the virtual machine reports.

use super::Error;

/// A thread, a string, an array or any other object of the program, as the machine numbers it.
pub type ObjectId = u64;
/// A class, an interface or an array type.
pub type TypeId = u64;
/// A method of a type.
pub type MethodId = u64;
/// A field of a type.
pub type FieldId = u64;
/// A frame of a thread's stack.
pub type FrameId = u64;

/// How many bytes each kind of identifier takes, which the machine says once connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    /// Fields.
    pub field: usize,
    /// Methods.
    pub method: usize,
    /// Objects.
    pub object: usize,
    /// Types.
    pub type_id: usize,
    /// Frames.
    pub frame: usize,
}

impl Default for Sizes {
    /// What every 64-bit machine uses, which is assumed until it says so.
    fn default() -> Self {
        Self {
            field: 8,
            method: 8,
            object: 8,
            type_id: 8,
            frame: 8,
        }
    }
}

/// A place in code: the method, and the index of the instruction in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Location {
    /// Whether the type is a class (1), an interface (2) or an array (3).
    pub type_tag: u8,
    /// The type.
    pub type_id: TypeId,
    /// The method.
    pub method: MethodId,
    /// The instruction.
    pub index: u64,
}

/// A value of the program, as the machine tags it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    /// Nothing, what a method of no result gives.
    Void,
    /// `boolean`.
    Boolean(bool),
    /// `byte`.
    Byte(i8),
    /// `char`, as a UTF-16 unit.
    Char(u16),
    /// `short`.
    Short(i16),
    /// `int`.
    Int(i32),
    /// `long`.
    Long(i64),
    /// `float`.
    Float(f32),
    /// `double`.
    Double(f64),
    /// An object, an array, a string, a thread or a class, with the tag that says which: zero
    /// is `null`.
    Object(u8, ObjectId),
}

impl Value {
    /// The tag of `null` for a reference of the type with tag `tag`.
    pub const fn null() -> Self {
        Self::Object(TAG_OBJECT, 0)
    }

    /// The tag byte that goes before the value.
    pub fn tag(&self) -> u8 {
        match self {
            Self::Void => b'V',
            Self::Boolean(_) => b'Z',
            Self::Byte(_) => b'B',
            Self::Char(_) => b'C',
            Self::Short(_) => b'S',
            Self::Int(_) => b'I',
            Self::Long(_) => b'J',
            Self::Float(_) => b'F',
            Self::Double(_) => b'D',
            Self::Object(tag, _) => *tag,
        }
    }

    /// Whether this is a reference to nothing.
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Object(_, 0))
    }
}

/// The tag of an object that is none of the special ones.
pub const TAG_OBJECT: u8 = b'L';
/// The tag of an array.
pub const TAG_ARRAY: u8 = b'[';
/// The tag of a string.
pub const TAG_STRING: u8 = b's';

/// Whether `tag` stands for a primitive type, whose values are written without a tag in a
/// list of one type.
pub fn is_primitive(tag: u8) -> bool {
    matches!(tag, b'Z' | b'B' | b'C' | b'S' | b'I' | b'J' | b'F' | b'D')
}

/// Reads the parts of a packet's data one after the other.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    sizes: Sizes,
}

impl<'a> Reader<'a> {
    /// A reader of `data` whose identifiers have the `sizes`.
    pub fn new(data: &'a [u8], sizes: Sizes) -> Self {
        Self { data, at: 0, sizes }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let end = self
            .at
            .checked_add(count)
            .filter(|end| *end <= self.data.len())
            .ok_or_else(|| Error::Protocol("a packet ends too soon".to_owned()))?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    /// Whether everything was read.
    pub fn is_done(&self) -> bool {
        self.at >= self.data.len()
    }

    /// A byte.
    pub fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    /// A boolean.
    pub fn bool(&mut self) -> Result<bool, Error> {
        Ok(self.u8()? != 0)
    }

    /// A 16-bit number.
    pub fn u16(&mut self) -> Result<u16, Error> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    /// A 32-bit number.
    pub fn i32(&mut self) -> Result<i32, Error> {
        let bytes = self.take(4)?;
        Ok(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// A count or a length, which is never negative.
    pub fn count(&mut self) -> Result<usize, Error> {
        usize::try_from(self.i32()?).map_err(|_| Error::Protocol("a count is negative".to_owned()))
    }

    /// A 64-bit number.
    pub fn i64(&mut self) -> Result<i64, Error> {
        let bytes = self.take(8)?;
        let mut array = [0; 8];
        array.copy_from_slice(bytes);
        Ok(i64::from_be_bytes(array))
    }

    /// A text.
    pub fn string(&mut self) -> Result<String, Error> {
        let length = self.count()?;
        Ok(decode_modified_utf8(self.take(length)?))
    }

    /// An identifier of `size` bytes.
    fn id(&mut self, size: usize) -> Result<u64, Error> {
        let bytes = self.take(size)?;
        Ok(bytes
            .iter()
            .fold(0, |id, byte| (id << 8) | u64::from(*byte)))
    }

    /// An object.
    pub fn object(&mut self) -> Result<ObjectId, Error> {
        self.id(self.sizes.object)
    }

    /// A type.
    pub fn type_id(&mut self) -> Result<TypeId, Error> {
        self.id(self.sizes.type_id)
    }

    /// A method.
    pub fn method(&mut self) -> Result<MethodId, Error> {
        self.id(self.sizes.method)
    }

    /// A field.
    pub fn field(&mut self) -> Result<FieldId, Error> {
        self.id(self.sizes.field)
    }

    /// A frame.
    pub fn frame(&mut self) -> Result<FrameId, Error> {
        self.id(self.sizes.frame)
    }

    /// A location.
    pub fn location(&mut self) -> Result<Location, Error> {
        Ok(Location {
            type_tag: self.u8()?,
            type_id: self.type_id()?,
            method: self.method()?,
            index: u64::try_from(self.i64()?).unwrap_or(0),
        })
    }

    /// A value that carries its tag.
    pub fn value(&mut self) -> Result<Value, Error> {
        let tag = self.u8()?;
        self.untagged(tag)
    }

    /// A value of the type `tag` says.
    pub fn untagged(&mut self, tag: u8) -> Result<Value, Error> {
        Ok(match tag {
            b'V' => Value::Void,
            b'Z' => Value::Boolean(self.bool()?),
            b'B' => Value::Byte(i8::from_be_bytes([self.u8()?])),
            b'C' => Value::Char(self.u16()?),
            b'S' => Value::Short(i16::from_be_bytes([self.u8()?, self.u8()?])),
            b'I' => Value::Int(self.i32()?),
            b'J' => Value::Long(self.i64()?),
            b'F' => Value::Float(f32::from_bits(self.i32()?.cast_unsigned())),
            b'D' => Value::Double(f64::from_bits(self.i64()?.cast_unsigned())),
            tag => Value::Object(tag, self.object()?),
        })
    }
}

/// Builds the data of a packet.
pub struct Writer {
    data: Vec<u8>,
    sizes: Sizes,
}

impl Writer {
    /// An empty writer whose identifiers have the `sizes`.
    pub fn new(sizes: Sizes) -> Self {
        Self {
            data: Vec::new(),
            sizes,
        }
    }

    /// What was written.
    pub fn finish(self) -> Vec<u8> {
        self.data
    }

    /// A byte.
    pub fn u8(&mut self, byte: u8) -> &mut Self {
        self.data.push(byte);
        self
    }

    /// A boolean.
    pub fn bool(&mut self, value: bool) -> &mut Self {
        self.u8(u8::from(value))
    }

    /// A 32-bit number.
    pub fn i32(&mut self, value: i32) -> &mut Self {
        self.data.extend_from_slice(&value.to_be_bytes());
        self
    }

    /// A count or a length.
    pub fn count(&mut self, value: usize) -> &mut Self {
        self.i32(i32::try_from(value).unwrap_or(i32::MAX))
    }

    /// A 64-bit number.
    pub fn i64(&mut self, value: i64) -> &mut Self {
        self.data.extend_from_slice(&value.to_be_bytes());
        self
    }

    /// Bytes as they are.
    pub fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.data.extend_from_slice(bytes);
        self
    }

    /// A text.
    pub fn string(&mut self, text: &str) -> &mut Self {
        let bytes = encode_modified_utf8(text);
        self.count(bytes.len());
        self.data.extend_from_slice(&bytes);
        self
    }

    fn id(&mut self, id: u64, size: usize) -> &mut Self {
        let bytes = id.to_be_bytes();
        self.data
            .extend_from_slice(&bytes[bytes.len().saturating_sub(size)..]);
        self
    }

    /// An object.
    pub fn object(&mut self, id: ObjectId) -> &mut Self {
        self.id(id, self.sizes.object)
    }

    /// A type.
    pub fn type_id(&mut self, id: TypeId) -> &mut Self {
        self.id(id, self.sizes.type_id)
    }

    /// A method.
    pub fn method(&mut self, id: MethodId) -> &mut Self {
        self.id(id, self.sizes.method)
    }

    /// A field.
    pub fn field(&mut self, id: FieldId) -> &mut Self {
        self.id(id, self.sizes.field)
    }

    /// A frame.
    pub fn frame(&mut self, id: FrameId) -> &mut Self {
        self.id(id, self.sizes.frame)
    }

    /// A location.
    pub fn location(&mut self, at: &Location) -> &mut Self {
        self.u8(at.type_tag)
            .type_id(at.type_id)
            .method(at.method)
            .i64(i64::try_from(at.index).unwrap_or(0))
    }

    /// A value with its tag.
    pub fn value(&mut self, value: &Value) -> &mut Self {
        self.u8(value.tag());
        self.untagged(value)
    }

    /// A value without its tag.
    pub fn untagged(&mut self, value: &Value) -> &mut Self {
        match *value {
            Value::Void => self,
            Value::Boolean(flag) => self.bool(flag),
            Value::Byte(number) => self.u8(number.to_be_bytes()[0]),
            Value::Char(unit) => {
                self.data.extend_from_slice(&unit.to_be_bytes());
                self
            }
            Value::Short(number) => {
                self.data.extend_from_slice(&number.to_be_bytes());
                self
            }
            Value::Int(number) => self.i32(number),
            Value::Long(number) => self.i64(number),
            Value::Float(number) => self.i32(number.to_bits().cast_signed()),
            Value::Double(number) => self.i64(number.to_bits().cast_signed()),
            Value::Object(_, id) => self.object(id),
        }
    }
}

/// Encodes `text` as "modified UTF-8", which the machine reads: the usual encoding, except
/// for the null character and the characters outside the basic plane.
pub fn encode_modified_utf8(text: &str) -> Vec<u8> {
    if !text.contains('\0') && text.chars().all(|ch| u32::from(ch) <= 0xFFFF) {
        return text.as_bytes().to_vec();
    }
    let mut out = Vec::with_capacity(text.len());
    for unit in text.encode_utf16() {
        let low = |bits: u16| 0x80 | u8::try_from(bits & 0x3F).unwrap_or(0);
        match unit {
            0 => out.extend_from_slice(&[0xC0, 0x80]),
            1..=0x7F => out.push(u8::try_from(unit).unwrap_or(b'?')),
            0x80..=0x7FF => {
                out.extend_from_slice(&[0xC0 | u8::try_from(unit >> 6).unwrap_or(0), low(unit)]);
            }
            _ => out.extend_from_slice(&[
                0xE0 | u8::try_from(unit >> 12).unwrap_or(0),
                low(unit >> 6),
                low(unit),
            ]),
        }
    }
    out
}

/// Decodes the "modified UTF-8" that the machine writes texts in: the usual encoding, except
/// that the null character is two bytes and a character outside the basic plane is two
/// surrogates of three bytes each.
pub fn decode_modified_utf8(bytes: &[u8]) -> String {
    // What is plain UTF-8 has neither the two-byte null nor surrogates, which are not UTF-8.
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let first = u16::from(bytes[at]);
        let next = |offset: usize| {
            bytes
                .get(at + offset)
                .map_or(0, |byte| u16::from(*byte) & 0x3F)
        };
        if first < 0x80 {
            units.push(first);
            at += 1;
        } else if first & 0xE0 == 0xC0 {
            units.push(((first & 0x1F) << 6) | next(1));
            at += 2;
        } else if first & 0xF0 == 0xE0 {
            units.push(((first & 0x0F) << 12) | (next(1) << 6) | next(2));
            at += 3;
        } else {
            units.push(0xFFFD);
            at += 1;
        }
    }
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_identifiers_are_big_endian_and_as_wide_as_the_machine_says() {
        let narrow = Sizes {
            object: 4,
            ..Sizes::default()
        };
        let mut writer = Writer::new(narrow);
        writer.i32(-2).object(0x0102_0304).string("hi");
        let bytes = writer.finish();
        assert_eq!(
            bytes,
            [0xFF, 0xFF, 0xFF, 0xFE, 1, 2, 3, 4, 0, 0, 0, 2, b'h', b'i']
        );

        let mut reader = Reader::new(&bytes, narrow);
        assert_eq!(reader.i32().expect("a number"), -2);
        assert_eq!(reader.object().expect("an object"), 0x0102_0304);
        assert_eq!(reader.string().expect("a text"), "hi");
        assert!(reader.is_done());
        assert!(reader.u8().is_err());
    }

    #[test]
    fn values_round_trip_with_their_tags() {
        let values = [
            Value::Boolean(true),
            Value::Byte(-3),
            Value::Char(0x41),
            Value::Short(-300),
            Value::Int(i32::MIN),
            Value::Long(1 << 40),
            Value::Float(1.5),
            Value::Double(-2.25),
            Value::Object(TAG_STRING, 77),
            Value::null(),
        ];
        let mut writer = Writer::new(Sizes::default());
        for value in &values {
            writer.value(value);
        }
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes, Sizes::default());
        for value in values {
            assert_eq!(reader.value().expect("a value"), value);
        }
        assert!(reader.is_done());
    }

    #[test]
    fn a_location_is_a_type_a_method_and_an_index() {
        let at = Location {
            type_tag: 1,
            type_id: 5,
            method: 9,
            index: 33,
        };
        let mut writer = Writer::new(Sizes::default());
        writer.location(&at);
        let bytes = writer.finish();
        assert_eq!(bytes.len(), 1 + 8 + 8 + 8);
        assert_eq!(Reader::new(&bytes, Sizes::default()).location(), Ok(at));
    }

    #[test]
    fn modified_utf8_has_the_null_and_the_surrogates_of_its_own() {
        assert_eq!(decode_modified_utf8(b"plain"), "plain");
        assert_eq!(decode_modified_utf8("año".as_bytes()), "año");
        assert_eq!(decode_modified_utf8(&[b'a', 0xC0, 0x80, b'b']), "a\0b");
        // U+1F600 is the surrogates D83D DE00, three bytes each.
        let smile = [0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80];
        assert_eq!(decode_modified_utf8(&smile), "\u{1F600}");
        assert_eq!(encode_modified_utf8("\u{1F600}"), smile);
        assert_eq!(encode_modified_utf8("a\0"), [b'a', 0xC0, 0x80]);
    }
}
