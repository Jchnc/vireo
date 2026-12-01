//! `vireo ext build-grammar`: building the WebAssembly grammar of a language with the tree-sitter
//! command line tool, into the place the extension's manifest points at, and checking the
//! extension with it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::extension::Extension;

/// What to tell someone who does not have the tool.
pub(crate) const MISSING: &str = "the tree-sitter command line tool is not installed. Get it with \
`npm install -g tree-sitter-cli` or `cargo install tree-sitter-cli --locked` (version 0.27 \
reads what Vireo reads), or from https://github.com/tree-sitter/tree-sitter/releases, and \
make sure `tree-sitter` can be run from a terminal; then run this again";

/// Where a grammar goes: the language that names it, and the file the manifest points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    /// The language the grammar is for.
    pub language: String,
    /// The `.wasm` file, in the extension's folder.
    pub wasm: PathBuf,
}

/// The grammar of the extension in `dir` that is built, as its manifest says, or the one of the
/// language called `language` when the extension has several.
pub(crate) fn target(dir: &Path, language: Option<&str>) -> Result<Target, String> {
    let extension = Extension::load(dir).map_err(|error| error.to_string())?;
    let with_grammar: Vec<_> = extension
        .manifest
        .languages
        .iter()
        .filter_map(|contribution| {
            let grammar = contribution.grammar.as_ref()?;
            Some((contribution.name.as_str(), grammar.wasm.as_str()))
        })
        .collect();
    let (name, wasm) = match (language, with_grammar.as_slice()) {
        (_, []) => {
            return Err(format!(
                "{} has no language with a `[languages.grammar]` to build: add `wasm = \"grammar/<name>.wasm\"` to it",
                extension.manifest.id
            ));
        }
        (Some(wanted), many) => many
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| {
                let names: Vec<&str> = many.iter().map(|(name, _)| *name).collect();
                format!(
                    "no language `{wanted}` has a grammar; the grammars are of {}",
                    names.join(", ")
                )
            })?,
        (None, [one]) => one,
        (None, many) => {
            let names: Vec<&str> = many.iter().map(|(name, _)| *name).collect();
            return Err(format!(
                "the extension has the grammars of {}; name one with --language",
                names.join(", ")
            ));
        }
    };
    Ok(Target {
        language: (*name).to_owned(),
        wasm: dir.join(wasm),
    })
}

/// The `tree-sitter` program in one of `dirs`, as a terminal would find it.
pub(crate) fn find_tool(dirs: &[PathBuf]) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["tree-sitter.exe", "tree-sitter.cmd", "tree-sitter.bat"]
    } else {
        &["tree-sitter"]
    };
    dirs.iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// The folders of the `PATH` of this process.
pub(crate) fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default()
}

/// The arguments that build the grammar in the current folder to `output`.
pub(crate) fn build_args(output: &Path) -> Vec<OsString> {
    vec![
        "build".into(),
        "--wasm".into(),
        "--output".into(),
        output.as_os_str().to_owned(),
    ]
}

/// Builds the grammar of the folder `grammar` to `target.wasm` with `tool`. The tool's own
/// output goes to the terminal, as it takes a while to fetch a toolchain the first time and
/// says what it is doing.
pub(crate) fn build(tool: &Path, grammar: &Path, target: &Target) -> Result<(), String> {
    if !grammar.join("grammar.js").is_file() && !grammar.join("tree-sitter.json").is_file() {
        return Err(format!(
            "{} is not the folder of a grammar: it has no grammar.js. Pass the folder of the \
             grammar's repository",
            grammar.display()
        ));
    }
    if let Some(parent) = target.wasm.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let status = Command::new(tool)
        .args(build_args(&target.wasm))
        .current_dir(grammar)
        .status()
        .map_err(|error| format!("{} cannot be run: {error}", tool.display()))?;
    if !status.success() {
        return Err(format!(
            "tree-sitter did not build the grammar ({status}); its output above says why"
        ));
    }
    if !target.wasm.is_file() {
        return Err(format!(
            "tree-sitter finished but {} was not written",
            target.wasm.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extension(dir: &Path, languages: &str) {
        std::fs::write(
            dir.join("extension.toml"),
            format!("id = \"acme.langs\"\nname = \"Langs\"\nversion = \"1.0.0\"\n{languages}"),
        )
        .expect("writes");
    }

    const KDL: &str = "[[languages]]\nname = \"KDL\"\nextensions = [\"kdl\"]\n\
                       [languages.grammar]\nwasm = \"grammar/kdl.wasm\"\n";
    const LOG: &str = "[[languages]]\nname = \"Log\"\nextensions = [\"log\"]\n\
                       [languages.grammar]\nwasm = \"log.wasm\"\n";

    #[test]
    fn the_manifest_says_where_the_grammar_goes() {
        let dir = tempfile::tempdir().expect("temp dir");
        extension(dir.path(), KDL);
        let found = target(dir.path(), None).expect("one grammar");
        assert_eq!(found.language, "KDL");
        assert_eq!(found.wasm, dir.path().join("grammar/kdl.wasm"));
    }

    #[test]
    fn several_grammars_need_a_language_named() {
        let dir = tempfile::tempdir().expect("temp dir");
        extension(dir.path(), &format!("{KDL}{LOG}"));
        let error = target(dir.path(), None).expect_err("ambiguous");
        assert!(
            error.contains("KDL, Log") && error.contains("--language"),
            "{error}"
        );
        assert_eq!(
            target(dir.path(), Some("log")).expect("named").wasm,
            dir.path().join("log.wasm")
        );
        let error = target(dir.path(), Some("Zig")).expect_err("unknown");
        assert!(error.contains("no language `Zig`"), "{error}");
    }

    #[test]
    fn an_extension_without_a_grammar_is_told_what_to_add() {
        let dir = tempfile::tempdir().expect("temp dir");
        extension(
            dir.path(),
            "[[languages]]\nname = \"KDL\"\nextensions = [\"kdl\"]\n",
        );
        let error = target(dir.path(), None).expect_err("none");
        assert!(error.contains("[languages.grammar]"), "{error}");
    }

    #[test]
    fn the_tool_is_found_in_the_folders_of_the_path_in_order() {
        let (first, second) = (
            tempfile::tempdir().expect("temp dir"),
            tempfile::tempdir().expect("temp dir"),
        );
        let name = if cfg!(windows) {
            "tree-sitter.exe"
        } else {
            "tree-sitter"
        };
        let dirs = [first.path().to_owned(), second.path().to_owned()];
        assert_eq!(find_tool(&dirs), None);
        std::fs::write(second.path().join(name), "").expect("writes");
        assert_eq!(find_tool(&dirs), Some(second.path().join(name)));
        std::fs::write(first.path().join(name), "").expect("writes");
        assert_eq!(find_tool(&dirs), Some(first.path().join(name)));
    }

    #[test]
    fn the_grammar_is_built_to_the_file_of_the_manifest() {
        let args = build_args(Path::new("out/kdl.wasm"));
        assert_eq!(args, ["build", "--wasm", "--output", "out/kdl.wasm"]);
    }

    #[test]
    fn a_folder_that_is_not_a_grammar_is_refused_before_the_tool_runs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let target = Target {
            language: "KDL".to_owned(),
            wasm: dir.path().join("out.wasm"),
        };
        let error = build(Path::new("no-such-tool"), dir.path(), &target).expect_err("refused");
        assert!(error.contains("no grammar.js"), "{error}");
    }

    /// A program that writes its fourth argument, the way `tree-sitter build --wasm --output
    /// <file>` writes the module.
    fn fake_tool(dir: &Path, writes: bool) -> PathBuf {
        let (name, text) = if cfg!(windows) {
            (
                "fake.cmd",
                if writes {
                    "@echo off
echo wasm> %~4
"
                } else {
                    "@echo off
"
                },
            )
        } else {
            (
                "fake.sh",
                if writes {
                    "#!/bin/sh
echo wasm > \"$4\"
"
                } else {
                    "#!/bin/sh
"
                },
            )
        };
        let path = dir.join(name);
        std::fs::write(&path, text).expect("writes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("permissions");
        }
        path
    }

    #[test]
    fn the_tool_writes_the_grammar_where_the_manifest_points() {
        let dir = tempfile::tempdir().expect("temp dir");
        let grammar = dir.path().join("grammar-repo");
        std::fs::create_dir(&grammar).expect("creates");
        std::fs::write(grammar.join("grammar.js"), "").expect("writes");
        let target = Target {
            language: "KDL".to_owned(),
            wasm: dir.path().join("ext/grammar/kdl.wasm"),
        };
        build(&fake_tool(dir.path(), true), &grammar, &target).expect("builds");
        assert!(target.wasm.is_file());
        let silent = fake_tool(dir.path(), false);
        std::fs::remove_file(&target.wasm).expect("removes");
        let error = build(&silent, &grammar, &target).expect_err("nothing written");
        assert!(error.contains("was not written"), "{error}");
    }

    #[test]
    fn a_tool_that_cannot_be_run_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("grammar.js"), "").expect("writes");
        let target = Target {
            language: "KDL".to_owned(),
            wasm: dir.path().join("out/kdl.wasm"),
        };
        let error =
            build(Path::new("no-such-tool-anywhere"), dir.path(), &target).expect_err("cannot run");
        assert!(error.contains("cannot be run"), "{error}");
        assert!(dir.path().join("out").is_dir(), "the folder is made first");
    }
}
