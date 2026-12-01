//! Grammars built to WebAssembly (`tree-sitter build --wasm`), so that a
//! language can be added without compiling anything on the user's machine.
//!
//! One engine serves the process. A grammar is read and compiled once, the
//! first time a file of its language is parsed, which callers do off the UI
//! thread; every parser then instantiates it for itself, lazily, on its first
//! parse. Nothing here runs until a file needs a WebAssembly grammar, so a
//! session without one pays for none of it.

use std::{
    collections::HashMap,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
    time::{Instant, SystemTime},
};

use thiserror::Error;
use tree_sitter::{LANGUAGE_VERSION, MIN_COMPATIBLE_LANGUAGE_VERSION, Parser, WasmStore};

/// A grammar that could not be loaded.
#[derive(Debug, Clone, Error)]
#[error("{}: {reason}", path.display())]
pub struct GrammarError {
    /// The `.wasm` file.
    pub path: PathBuf,
    /// What is wrong with it.
    pub reason: String,
}

impl GrammarError {
    fn new(path: &Path, reason: impl fmt::Display) -> Self {
        Self {
            path: path.to_path_buf(),
            reason: reason.to_string(),
        }
    }
}

/// What identifies a version of a file, so that a grammar that was rebuilt is
/// compiled again and one that was not is not.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

struct Loaded {
    stamp: Stamp,
    language: tree_sitter::Language,
}

/// Compiles grammars. Its store is the one tree-sitter needs to load a module;
/// parsers get stores of their own.
struct Loader {
    store: WasmStore,
    loaded: HashMap<PathBuf, Loaded>,
}

fn engine() -> &'static tree_sitter::wasmtime::Engine {
    static ENGINE: OnceLock<tree_sitter::wasmtime::Engine> = OnceLock::new();
    ENGINE.get_or_init(tree_sitter::wasmtime::Engine::default)
}

/// Reads and compiles the grammar in `path`, or returns the one compiled
/// before when the file has not changed. `symbol` is the name the grammar was
/// generated under; it is read from the file when `None`.
pub(crate) fn load(
    path: &Path,
    symbol: Option<&str>,
) -> Result<tree_sitter::Language, GrammarError> {
    static LOADER: Mutex<Option<Loader>> = Mutex::new(None);
    let fail = |reason: &dyn fmt::Display| GrammarError::new(path, reason);

    let meta = fs::metadata(path).map_err(|e| fail(&describe_io(&e)))?;
    let stamp = Stamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    };
    let mut guard = LOADER.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.is_none() {
        let store = WasmStore::new(engine())
            .map_err(|e| fail(&format!("the WebAssembly runtime does not start: {e}")))?;
        *guard = Some(Loader {
            store,
            loaded: HashMap::new(),
        });
    }
    let loader = guard.as_mut().expect("set above");
    if let Some(found) = loader.loaded.get(path).filter(|found| found.stamp == stamp) {
        return Ok(found.language.clone());
    }

    let started = Instant::now();
    let bytes = fs::read(path).map_err(|e| fail(&describe_io(&e)))?;
    let symbol = match symbol {
        Some(symbol) => symbol.to_owned(),
        None => grammar_symbol(&bytes).map_err(|reason| fail(&reason))?,
    };
    let language = loader
        .store
        .load_language(&symbol, &bytes)
        .map_err(|e| fail(&e))?;
    let version = language.abi_version();
    if !(MIN_COMPATIBLE_LANGUAGE_VERSION..=LANGUAGE_VERSION).contains(&version) {
        return Err(fail(&format!(
            "the grammar uses parser ABI {version}, and Vireo reads {MIN_COMPATIBLE_LANGUAGE_VERSION} \
             to {LANGUAGE_VERSION}; build it again with a current `tree-sitter` CLI"
        )));
    }
    tracing::debug!(
        path = %path.display(),
        bytes = bytes.len(),
        elapsed_ms = started.elapsed().as_secs_f64() * 1000.0,
        "compiled a WebAssembly grammar"
    );
    loader.loaded.insert(
        path.to_path_buf(),
        Loaded {
            stamp,
            language: language.clone(),
        },
    );
    Ok(language)
}

fn describe_io(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "the file does not exist".to_owned(),
        _ => format!("the file cannot be read: {error}"),
    }
}

/// How many parsers with a store are kept for the next parse. Each holds an instance of every
/// grammar it has run, 1.5 to 3 MB for one of ordinary size, so a few are kept and the rest
/// are dropped when a burst of parses is over.
const POOL_LIMIT: usize = 3;

/// Parsers that have a store and are not parsing now.
static POOL: Mutex<Vec<Parser>> = Mutex::new(Vec::new());

/// Runs `parse` on a parser that has what grammars built to WebAssembly need to run.
///
/// The parsers are pooled instead of kept by the threads that parse: the threads that run
/// background work are many and each would instantiate the grammar for itself, while the
/// parses that run at the same time are few.
pub(crate) fn with_parser<R>(parse: impl FnOnce(&mut Parser) -> R) -> Result<R, String> {
    let pooled = POOL.lock().unwrap_or_else(PoisonError::into_inner).pop();
    let mut parser = if let Some(parser) = pooled {
        parser
    } else {
        let mut parser = Parser::new();
        let store = WasmStore::new(engine())
            .map_err(|error| format!("the WebAssembly runtime does not start: {error}"))?;
        parser
            .set_wasm_store(store)
            .map_err(|error| error.to_string())?;
        parser
    };
    let result = parse(&mut parser);
    let mut pool = POOL.lock().unwrap_or_else(PoisonError::into_inner);
    if pool.len() < POOL_LIMIT {
        pool.push(parser);
    }
    Ok(result)
}

/// Suffixes of the functions a grammar's external scanner exports next to
/// the grammar itself.
const SCANNER_SUFFIXES: [&str; 5] = [
    "_external_scanner_create",
    "_external_scanner_destroy",
    "_external_scanner_scan",
    "_external_scanner_serialize",
    "_external_scanner_deserialize",
];

/// The name a grammar was generated under, which the module names in the
/// function `tree_sitter_<name>` it exports.
fn grammar_symbol(module: &[u8]) -> Result<String, String> {
    let exports = exported_names(module).ok_or("the file is not a WebAssembly module")?;
    let mut found: Vec<&str> = exports
        .iter()
        .filter_map(|name| name.strip_prefix("tree_sitter_"))
        .filter(|name| !SCANNER_SUFFIXES.iter().any(|suffix| name.ends_with(suffix)))
        .collect();
    found.sort_unstable();
    match found.as_slice() {
        [] => Err(
            "the module exports no `tree_sitter_<name>` function, so it is not a \
                   tree-sitter grammar"
                .to_owned(),
        ),
        [one] => Ok((*one).to_owned()),
        several => Err(format!(
            "the module holds several grammars ({}); name the one to use in `symbol`",
            several.join(", ")
        )),
    }
}

/// The names in the export section of a WebAssembly module.
fn exported_names(module: &[u8]) -> Option<Vec<String>> {
    let mut reader = Reader(module);
    if reader.take(4)? != b"\0asm" {
        return None;
    }
    reader.take(4)?;
    while !reader.0.is_empty() {
        let id = reader.byte()?;
        let size = reader.leb()? as usize;
        let mut section = Reader(reader.take(size)?);
        if id != 7 {
            continue;
        }
        let mut names = Vec::new();
        for _ in 0..section.leb()? {
            let length = section.leb()? as usize;
            names.push(String::from_utf8(section.take(length)?.to_vec()).ok()?);
            section.byte()?;
            section.leb()?;
        }
        return Some(names);
    }
    Some(Vec::new())
}

/// A cursor over the bytes of a module.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count)?;
        self.0 = tail;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    /// An unsigned LEB128 integer.
    fn leb(&mut self) -> Option<u32> {
        let mut value = 0_u32;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            value |= u32::from(byte & 0x7f).checked_shl(shift)?;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A module whose only content is an export section with `names`.
    fn module(names: &[&str]) -> Vec<u8> {
        let mut section = vec![u8::try_from(names.len()).expect("few names")];
        for name in names {
            section.push(u8::try_from(name.len()).expect("short names"));
            section.extend_from_slice(name.as_bytes());
            section.extend_from_slice(&[0, 0]);
        }
        let mut bytes = b"\0asm\x01\0\0\0".to_vec();
        bytes.push(7);
        bytes.push(u8::try_from(section.len()).expect("small section"));
        bytes.extend(section);
        bytes
    }

    #[test]
    fn the_grammar_is_the_export_that_is_not_a_scanner_function() {
        let bytes = module(&[
            "tree_sitter_kdl",
            "tree_sitter_kdl_external_scanner_create",
            "tree_sitter_kdl_external_scanner_scan",
            "memory",
        ]);
        assert_eq!(grammar_symbol(&bytes).as_deref(), Ok("kdl"));
    }

    #[test]
    fn several_grammars_need_a_name() {
        let bytes = module(&["tree_sitter_tsx", "tree_sitter_typescript"]);
        let message = grammar_symbol(&bytes).expect_err("ambiguous");
        assert!(message.contains("tsx, typescript"), "{message}");
    }

    #[test]
    fn a_module_without_a_grammar_is_refused() {
        assert!(
            grammar_symbol(&module(&["memory"]))
                .expect_err("none")
                .contains("no `tree_sitter_<name>`")
        );
        assert!(
            grammar_symbol(b"not wasm")
                .expect_err("garbage")
                .contains("not a WebAssembly")
        );
        assert!(grammar_symbol(b"\0asm\x01\0\0\0").is_err());
    }

    #[test]
    fn missing_files_are_named() {
        let error = load(Path::new("nowhere/grammar.wasm"), None).expect_err("missing");
        assert!(error.to_string().contains("does not exist"), "{error}");
    }
}
