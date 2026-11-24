//! Reading what Cargo and libtest print when listing tests.

use std::path::PathBuf;

use serde::Deserialize;

/// A test binary Cargo built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Binary {
    /// The file the crate starts in.
    pub src_path: PathBuf,
    pub exe: PathBuf,
}

#[derive(Deserialize)]
struct Message {
    reason: String,
    #[serde(default)]
    executable: Option<PathBuf>,
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    target: Option<Target>,
}

#[derive(Deserialize)]
struct Profile {
    #[serde(default)]
    test: bool,
}

#[derive(Deserialize)]
struct Target {
    src_path: PathBuf,
}

/// The test binaries in the JSON messages of `cargo test --no-run
/// --message-format=json`, one for each executable.
pub(crate) fn binaries(json: &str) -> Vec<Binary> {
    let mut found: Vec<Binary> = Vec::new();
    for message in json
        .lines()
        .filter_map(|line| serde_json::from_str::<Message>(line).ok())
    {
        if message.reason != "compiler-artifact" || !message.profile.is_some_and(|p| p.test) {
            continue;
        }
        let (Some(exe), Some(target)) = (message.executable, message.target) else {
            continue;
        };
        if !found.iter().any(|binary| binary.exe == exe) {
            found.push(Binary {
                src_path: target.src_path,
                exe,
            });
        }
    }
    found
}

/// The tests in the output of a test binary run with `--list --format
/// terse`: the lines that end in `: test`.
pub(crate) fn terse(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.trim_end().strip_suffix(": test"))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESSAGES: &str = r#"{"reason":"compiler-artifact","package_id":"x","target":{"kind":["lib"],"name":"core","src_path":"C:\\p\\core\\src\\lib.rs"},"profile":{"opt_level":"0","test":false},"executable":null,"fresh":true}
{"reason":"compiler-artifact","package_id":"x","target":{"kind":["lib"],"name":"core","src_path":"C:\\p\\core\\src\\lib.rs"},"profile":{"opt_level":"0","test":true},"executable":"C:\\p\\target\\debug\\deps\\core-aa.exe","fresh":false}
{"reason":"compiler-artifact","package_id":"y","target":{"kind":["test"],"name":"api","src_path":"C:\\p\\core\\tests\\api.rs"},"profile":{"test":true},"executable":"C:\\p\\target\\debug\\deps\\api-bb.exe"}
{"reason":"compiler-artifact","package_id":"y","target":{"kind":["test"],"name":"api","src_path":"C:\\p\\core\\tests\\api.rs"},"profile":{"test":true},"executable":"C:\\p\\target\\debug\\deps\\api-bb.exe"}
{"reason":"build-script-executed","package_id":"z"}
{"reason":"build-finished","success":true}
"#;

    #[test]
    fn only_test_executables_are_binaries_and_each_is_listed_once() {
        let binaries = binaries(MESSAGES);

        assert_eq!(
            binaries,
            [
                Binary {
                    src_path: PathBuf::from(r"C:\p\core\src\lib.rs"),
                    exe: PathBuf::from(r"C:\p\target\debug\deps\core-aa.exe"),
                },
                Binary {
                    src_path: PathBuf::from(r"C:\p\core\tests\api.rs"),
                    exe: PathBuf::from(r"C:\p\target\debug\deps\api-bb.exe"),
                },
            ]
        );
    }

    #[test]
    fn lines_that_are_not_json_are_skipped() {
        assert_eq!(binaries("warning: something\nnot json\n"), []);
    }

    #[test]
    fn the_terse_list_has_one_test_a_line() {
        let output = "tests::adds: test\ntests::slow: test\nbench::speed: benchmark\n\n3 tests, 1 benchmarks\n";

        assert_eq!(terse(output), ["tests::adds", "tests::slow"]);
        assert_eq!(terse("0 tests, 0 benchmarks\n"), Vec::<String>::new());
    }
}
