mod changelog;
mod dist;
mod feed;
mod icon;
mod keys;
mod perf;
mod tools;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};

use anyhow::{Context, Result, bail};

const TARGET_WARN_BYTES: u64 = 10 * GIB;
const GIB: u64 = 1 << 30;
const USAGE: &str = "usage: cargo xtask <command>\n\ncommands:\n  clean            reclaim disk space (stale build artifacts, git objects)\n  bench [crate]    run the benchmarks and timing reports, of one crate if named\n  dist [options]   build the release of this system: on Windows a portable zip and an installer,\n                   on Linux an archive, on macOS a zipped app, and for each the assets-<platform>.json\n                   that describes them for the feed (--version V, --sign-key FILE, --notes FILE,\n                   --notes-url URL, --assets-url URL, --skip-installer, --target TRIPLE)\n  feed [options] FILES\n                   write feed-2.json and feed.json, signed once, listing the files that the assets-*.json of each\n                   build describe (--version V, --sign-key FILE, --notes FILE, --notes-url URL,\n                   --assets-url URL, --out FOLDER)\n  changelog V      print the CHANGELOG.md section of version V, the notes of its release\n  icon             draw crates/app/resources/vireo.ico from the SVG files beside it\n  keygen DIR       make the key pair that signs updates, in a folder outside the repository\n  perf [options]   measure the speed budgets on a release build and fail when one is exceeded\n                   (--headless, --tolerance F, --startup-runs N, --window-runs N, --large-mb N,\n                   --project DIR, --out DIR, --no-build)";

/// What `cargo xtask bench` runs: Criterion benchmarks, and the ignored
/// timing tests of code that cannot be benchmarked from outside its crate.
struct Suite {
    package: &'static str,
    benches: &'static [&'static str],
    timing: bool,
}

// The `io` benchmark of `vireo-editor-core` writes a gigabyte, and the
// `startup` one of `vireo-app` opens a window; run those by name.
const SUITES: &[Suite] = &[
    Suite {
        package: "vireo-editor-core",
        benches: &["buffer", "editing"],
        timing: false,
    },
    Suite {
        package: "vireo-language",
        benches: &["highlight"],
        timing: true,
    },
    Suite {
        package: "vireo-format",
        benches: &["format"],
        timing: false,
    },
    Suite {
        package: "vireo-extensions",
        benches: &[],
        timing: true,
    },
    Suite {
        package: "vireo-editor-view",
        benches: &[],
        timing: true,
    },
    Suite {
        package: "vireo-workspace",
        benches: &[],
        timing: true,
    },
    Suite {
        package: "vireo-project",
        benches: &["scan"],
        timing: false,
    },
    Suite {
        package: "vireo-search",
        benches: &["fuzzy", "text", "index"],
        timing: false,
    },
    Suite {
        package: "vireo-git",
        benches: &["status"],
        timing: false,
    },
    Suite {
        package: "vireo-app",
        benches: &["phases"],
        timing: false,
    },
];

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err:#}");
        process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let command = args.next();
    let root = workspace_root();
    match command.as_deref() {
        Some("bench") => return bench(&root, args.next().as_deref()),
        Some("changelog") => return changelog::run(&root, args.next()),
        Some("feed") => return feed::run(&target_dir(&root)?, args, env!("CARGO_PKG_VERSION")),
        Some("icon") => return icon::run(&root),
        Some("keygen") => return keys::run(&root, args.next().map(PathBuf::from)),
        Some("perf") => return perf::run(&root, &target_dir(&root)?, args),
        _ => {}
    }
    let target = target_dir(&root)?;
    if command.as_deref() == Some("dist") {
        return dist::run(&root, &target, args, env!("CARGO_PKG_VERSION"));
    }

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

/// Runs the suites of `only` (a crate name without its `vireo-` prefix), or
/// all of them. Fails at the first one that does.
fn bench(root: &Path, only: Option<&str>) -> Result<()> {
    let suites = select(only);
    if suites.is_empty() {
        bail!("no benchmarks for {}", only.unwrap_or_default());
    }
    for suite in suites {
        if !suite.benches.is_empty() {
            let mut args = vec!["bench", "--package", suite.package];
            for bench in suite.benches {
                args.extend(["--bench", bench]);
            }
            cargo(root, &args)?;
        }
        if suite.timing {
            let args = [
                "test",
                "--release",
                "--package",
                suite.package,
                "--lib",
                "--",
                "--ignored",
                "--nocapture",
                "timing",
            ];
            cargo(root, &args)?;
        }
    }
    Ok(())
}

/// The suites of the crate `only` names, without its `vireo-` prefix, or all.
fn select(only: Option<&str>) -> Vec<&'static Suite> {
    SUITES
        .iter()
        .filter(|suite| only.is_none_or(|name| suite.package.strip_prefix("vireo-") == Some(name)))
        .collect()
}

fn cargo(root: &Path, args: &[&str]) -> Result<()> {
    println!("running: cargo {}", args.join(" "));
    let status = Command::new("cargo")
        .args(args)
        .current_dir(root)
        .status()
        .context("failed to run cargo")?;
    if !status.success() {
        bail!("`cargo {}` exited with {status}", args.join(" "));
    }
    Ok(())
}

fn clean(root: &Path, target: &Path) {
    let before = dir_size(target);
    println!("before: target {}", human(before));

    run_tool(
        root,
        "cargo",
        &["sweep", "--time", "7"],
        Some("cargo-sweep"),
    );
    run_tool(root, "git", &["gc", "--prune=now", "--quiet"], None);

    let after = dir_size(target);
    println!(
        "after:  target {} (freed {})",
        human(after),
        human(before.saturating_sub(after))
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
    fn selects_suites_by_crate_name() {
        assert_eq!(select(None).len(), SUITES.len());
        let packages: Vec<_> = select(Some("language")).iter().map(|s| s.package).collect();
        assert_eq!(packages, ["vireo-language"]);
        assert!(select(Some("nothing")).is_empty());
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(3 * GIB / 2), "1.50 GiB");
    }
}
