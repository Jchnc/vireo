//! The names the machine gives types, and how people write them.

use crate::jdwp::{TAG_ARRAY, TAG_OBJECT};

/// The tag that goes with a value of the type `signature`: `I` for `int`, `[` for an array.
pub fn tag_of(signature: &str) -> u8 {
    match signature.as_bytes().first() {
        Some(b'L') | None => TAG_OBJECT,
        Some(b'[') => TAG_ARRAY,
        Some(tag) => *tag,
    }
}

/// How a type is written in Java: `Ljava/util/List;` is `java.util.List`, `[I` is `int[]`.
pub fn java_name(signature: &str) -> String {
    let mut dimensions = 0;
    let mut rest = signature;
    while let Some(inner) = rest.strip_prefix('[') {
        dimensions += 1;
        rest = inner;
    }
    let base = match rest {
        "Z" => "boolean".to_owned(),
        "B" => "byte".to_owned(),
        "C" => "char".to_owned(),
        "S" => "short".to_owned(),
        "I" => "int".to_owned(),
        "J" => "long".to_owned(),
        "F" => "float".to_owned(),
        "D" => "double".to_owned(),
        "V" => "void".to_owned(),
        class => class
            .strip_prefix('L')
            .and_then(|class| class.strip_suffix(';'))
            .unwrap_or(class)
            .replace('/', "."),
    };
    format!("{base}{}", "[]".repeat(dimensions))
}

/// The signature of the class `name`, written the way Java writes it: `java.util.List`.
pub fn class_signature(name: &str) -> String {
    format!("L{};", name.replace('.', "/"))
}

/// The name without its package, and without the classes around it: `app.Main$Inner` is
/// `Inner`.
pub fn simple_name(name: &str) -> &str {
    let mut parts = name.rsplit('.');
    let last = parts.next().unwrap_or(name);
    // The class of a lambda form is named with an address, `LambdaForm$MH.0x00007f`, which says
    // nothing: it is known by what comes before.
    if is_address(last)
        && let Some(before) = parts.next()
    {
        return before;
    }
    last.rsplit('$').next().unwrap_or(last)
}

/// Whether `part` is the address the machine gives a class it made on the way.
fn is_address(part: &str) -> bool {
    part.strip_prefix("0x")
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_hexdigit()))
}

/// The package of a class signature: `Lapp/util/Tool$Part;` is `app.util`; empty for the
/// default package.
pub fn package_of(signature: &str) -> String {
    let path = signature
        .strip_prefix('L')
        .and_then(|class| class.strip_suffix(';'))
        .unwrap_or(signature);
    path.rsplit_once('/')
        .map_or_else(String::new, |(package, _)| package.replace('/', "."))
}

/// The name of the top-level class that holds `class`: `app.Main$Inner$1` is `app.Main`.
pub fn outermost(class: &str) -> &str {
    class.split_once('$').map_or(class, |(outer, _)| outer)
}

/// The element signature of the array signature `array`: `[I` is `I`.
pub fn element_of(array: &str) -> &str {
    array.strip_prefix('[').unwrap_or(array)
}

/// Whether the signature stands for a type with no members of its own to show.
pub fn is_primitive(signature: &str) -> bool {
    signature.len() == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_are_written_as_java_writes_them() {
        assert_eq!(java_name("I"), "int");
        assert_eq!(java_name("[[D"), "double[][]");
        assert_eq!(java_name("Ljava/util/Map$Entry;"), "java.util.Map$Entry");
        assert_eq!(java_name("[Ljava/lang/String;"), "java.lang.String[]");
        assert_eq!(class_signature("app.Main"), "Lapp/Main;");
    }

    #[test]
    fn a_class_is_split_into_its_package_and_its_name() {
        assert_eq!(package_of("Lapp/util/Tool$Part;"), "app.util");
        assert_eq!(package_of("LMain;"), "");
        assert_eq!(simple_name("app.Main$Inner"), "Inner");
        assert_eq!(
            simple_name("java.lang.invoke.LambdaForm$MH.0x000000009a0c8000"),
            "LambdaForm$MH"
        );
        assert_eq!(simple_name("app.Main$0x"), "0x");
        assert_eq!(outermost("app.Main$Inner$1"), "app.Main");
        assert_eq!(outermost("app.Main"), "app.Main");
    }

    #[test]
    fn the_tag_of_a_value_follows_its_type() {
        assert_eq!(tag_of("I"), b'I');
        assert_eq!(tag_of("[I"), TAG_ARRAY);
        assert_eq!(tag_of("Ljava/lang/String;"), TAG_OBJECT);
        assert_eq!(element_of("[[I"), "[I");
    }
}
