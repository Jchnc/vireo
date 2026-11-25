//! What Java and Kotlin share in the way their tests are found: the
//! annotations that mark a method as a test, and how the classes nested in a
//! class are named.

/// The annotations that mark a method as a test, without their package.
const TEST_ANNOTATIONS: &[&str] = &[
    "Test",
    "ParameterizedTest",
    "RepeatedTest",
    "TestFactory",
    "TestTemplate",
];

/// Whether `name`, an annotation's name as written, with its package if it
/// has one, marks a test.
pub(super) fn is_test_annotation(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or(name);
    TEST_ANNOTATIONS.contains(&last)
}

/// The name the build tools know the class `name` by when it is declared in
/// the class `outer`, which is empty for a class of the file: `Outer$Inner`.
pub(super) fn class_name(outer: &str, name: &str) -> String {
    if outer.is_empty() {
        name.to_owned()
    } else {
        format!("{outer}${name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotations_are_known_by_their_last_name() {
        assert!(is_test_annotation("Test"));
        assert!(is_test_annotation(
            "org.junit.jupiter.api.ParameterizedTest"
        ));
        assert!(!is_test_annotation("TestHelper"));
        assert!(!is_test_annotation("org.junit.Test.Helper"));
    }

    #[test]
    fn a_nested_class_is_named_after_the_one_around_it() {
        assert_eq!(class_name("", "A"), "A");
        assert_eq!(class_name("A", "B"), "A$B");
        assert_eq!(class_name("A$B", "C"), "A$B$C");
    }
}
