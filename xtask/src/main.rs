use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};

use anyhow::{Context, Result};

const TARGET_WARN_BYTES: u64 = 10 * GIB;
const GIB: u64 = 1 << 30;
const USAGE: &str = "usage: cargo xtask <command>\n\ncommands:\n  clean    reclaim disk space (build artifacts, cargo cache, git objects)";

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err:#}");
        process::exit(1);
    }
}

fn run() -> Result<()> {
    let command = env::args().nth(1);
    let root = workspace_root();
    let target = target_dir(&root)?;

    let target_size = dir_size(&target);
    if target_size > TARGET_WARN_BYTES {
        eprintln!(
            "warning: {} is {}; run `cargo xtask clean` to reclaim space",
            target.display(),
            human(target_size)
        );
    }

    if command.as_deref() != Some("clean") {
        eprintln!("{USAGE}");
        process::exit(2);
    }
    clean(&root, &target);
    Ok(())
}

fn clean(root: &Path, target: &Path) {
    let cache_dirs = cargo_cache_dirs();
    let measure = || {
        (
            dir_size(target),
            cache_dirs.iter().map(|dir| dir_size(dir)).sum::<u64>(),
        )
    };

    let (target_before, cache_before) = measure();
    println!(
        "before: target {}, cargo cache {}",
        human(target_before),
        human(cache_before)
    );

    run_tool(
        root,
        "cargo",
        &["sweep", "--time", "7"],
        Some("cargo-sweep"),
    );
    run_tool(
        root,
        "cargo",
        &["cache", "--autoclean"],
        Some("cargo-cache"),
    );
    run_tool(root, "git", &["gc", "--prune=now", "--quiet"], None);

    let (target_after, cache_after) = measure();
    println!(
        "after:  target {} (freed {}), cargo cache {} (freed {})",
        human(target_after),
        human(target_before.saturating_sub(target_after)),
        human(cache_after),
        human(cache_before.saturating_sub(cache_after)),
    );
}

// Runs a maintenance tool, downgrading every failure to a warning so one
// missing tool does not block the remaining cleanup steps.
fn run_tool(root: &Path, program: &str, args: &[&str], crate_name: Option<&str>) {
    let label = format!("{program} {}", args.join(" "));

    // `cargo <sub>` exits non-zero for unknown subcommands, so probe first
    // to tell "not installed" apart from a genuine failure.
    if let Some(crate_name) = crate_name {
        let installed = Command::new(program)
            .arg(args[0])
            .arg("--help")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !installed {
            eprintln!("warning: skipping `{label}`; install it with `cargo install {crate_name}`");
            return;
        }
    }

    println!("running: {label}");
    match Command::new(program).args(args).current_dir(root).status() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("warning: `{label}` exited with {status}"),
        Err(err) => eprintln!("warning: could not run `{label}`: {err}"),
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn target_dir(root: &Path) -> Result<PathBuf> {
    if let Some(dir) = env::var_os("CARGO_TARGET_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(root)
        .stderr(Stdio::null())
        .output()
        .context("failed to run `cargo metadata`")?;
    let json = String::from_utf8_lossy(&output.stdout);
    Ok(extract_target_directory(&json).unwrap_or_else(|| root.join("target")))
}

// Pulls `target_directory` out of the metadata JSON without a JSON parser;
// only backslash and quote escapes can appear in a filesystem path here.
fn extract_target_directory(json: &str) -> Option<PathBuf> {
    const KEY: &str = "\"target_directory\":\"";
    let rest = &json[json.find(KEY)? + KEY.len()..];
    let mut path = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(PathBuf::from(path)),
            '\\' => path.push(chars.next()?),
            _ => path.push(c),
        }
    }
    None
}

fn cargo_cache_dirs() -> Vec<PathBuf> {
    let home = env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| {
        env::var_os("USERPROFILE")
            .or_else(|| env::var_os("HOME"))
            .map(|home| PathBuf::from(home).join(".cargo"))
    });
    home.map(|home| vec![home.join("registry"), home.join("git")])
        .unwrap_or_default()
}

// Sums file sizes without following symlinks; unreadable entries count as
// zero because the size is only informational.
fn dir_size(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.is_file() {
        return metadata.len();
    }
    if !metadata.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries.flatten().map(|entry| dir_size(&entry.path())).sum()
}

#[expect(clippy::cast_precision_loss, reason = "sizes are only displayed")]
fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_escaped_windows_path() {
        let json = r#"{"packages":[],"target_directory":"F:\\Dev\\Vireo\\target","version":1}"#;
        assert_eq!(
            extract_target_directory(json),
            Some(PathBuf::from(r"F:\Dev\Vireo\target"))
        );
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(3 * GIB / 2), "1.50 GiB");
    }
}
