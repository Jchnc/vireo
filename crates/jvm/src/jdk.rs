//! Finding the JDK: the one a project names, `JAVA_HOME`, the `java` on the `PATH`, and the
//! places JDKs are installed to, which every installer and tool has its own.

use std::path::{Path, PathBuf};

/// A JDK, or a JRE, on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jdk {
    /// The folder that has `bin` in it.
    pub home: PathBuf,
    /// The major version: 8, 17, 25; `None` when the folder does not say.
    pub major: Option<u32>,
}

impl Jdk {
    /// The `java` that runs programs.
    pub fn java(&self) -> PathBuf {
        self.home.join("bin").join(exe("java"))
    }

    /// The `javac` that compiles them, when this is a JDK and not only a JRE.
    pub fn javac(&self) -> Option<PathBuf> {
        let javac = self.home.join("bin").join(exe("javac"));
        javac.is_file().then_some(javac)
    }

    /// Reads what `home`, which holds a JDK, says of itself, if it is one.
    pub fn at(home: &Path) -> Option<Self> {
        let jdk = Self {
            home: home.to_path_buf(),
            major: None,
        };
        if !jdk.java().is_file() {
            return None;
        }
        let major = std::fs::read_to_string(home.join("release"))
            .ok()
            .and_then(|release| major_of_release(&release));
        Some(Self { major, ..jdk })
    }
}

/// The name of a program on this system.
pub fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

/// The major version in the `release` file of a JDK: `JAVA_VERSION="17.0.2"` is 17, and the
/// old `"1.8.0_292"` is 8.
pub fn major_of_release(release: &str) -> Option<u32> {
    let line = release
        .lines()
        .find_map(|line| line.trim().strip_prefix("JAVA_VERSION="))?;
    major_of_version(line.trim().trim_matches('"'))
}

/// The major version in a version text: `21.0.1` is 21, `1.8.0_292` is 8.
pub fn major_of_version(version: &str) -> Option<u32> {
    let mut parts = version.split(['.', '_', '-', '+']);
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

/// Where JDKs may be, which the lookup reads.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// `JAVA_HOME`.
    pub java_home: Option<PathBuf>,
    /// The `java` that the `PATH` finds.
    pub on_path: Option<PathBuf>,
    /// Folders that hold a JDK each, which installers and tools make.
    pub roots: Vec<PathBuf>,
}

impl Places {
    /// What this machine has.
    pub fn system() -> Self {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let mut roots = Vec::new();
        let mut under = |base: Option<PathBuf>, names: &[&str]| {
            for name in names {
                if let Some(base) = &base {
                    roots.push(base.join(name));
                }
            }
        };
        if cfg!(windows) {
            let vendors = [
                "Java",
                "Eclipse Adoptium",
                "Eclipse Foundation",
                "Microsoft",
                "Zulu",
                "Amazon Corretto",
                "BellSoft",
                "Semeru",
                "GraalVM",
                "Temurin",
                "OpenJDK",
                "AdoptOpenJDK",
                "JetBrains",
            ];
            under(var("ProgramFiles"), &vendors);
            under(var("ProgramW6432"), &vendors);
            under(
                var("LOCALAPPDATA").map(|dir| dir.join("Programs")),
                &vendors,
            );
        } else {
            under(Some(PathBuf::from("/usr/lib/jvm")), &[""]);
            under(
                Some(PathBuf::from("/Library/Java/JavaVirtualMachines")),
                &[""],
            );
            under(Some(PathBuf::from("/opt")), &["java", "jdk"]);
        }
        let home = var("USERPROFILE").or_else(|| var("HOME"));
        // Where IntelliJ, SDKMAN, Gradle and Maven's toolchains put the JDKs they download.
        under(
            home.clone(),
            &[
                ".jdks",
                ".gradle/jdks",
                ".sdkman/candidates/java",
                ".m2/jdks",
            ],
        );
        Self {
            java_home: var("JAVA_HOME"),
            on_path: which::which("java").ok(),
            roots,
        }
    }
}

/// The JDK to use: the one at `configured` when a project names one, else `JAVA_HOME`, else
/// the `java` on the `PATH`, else the newest of those installed to the usual places. A JDK
/// that has a compiler is preferred to one that has not, since most projects need to compile.
pub fn find(configured: Option<&Path>, places: &Places) -> Option<Jdk> {
    let named = configured
        .into_iter()
        .chain(places.java_home.as_deref())
        .filter_map(home_of);
    let path = places.on_path.iter().filter_map(|java| home_of_java(java));
    let first: Vec<Jdk> = named.chain(path).collect();
    if let Some(jdk) = first.iter().find(|jdk| jdk.javac().is_some()) {
        return Some(jdk.clone());
    }
    let mut installed: Vec<Jdk> = places.roots.iter().flat_map(|root| jdks_in(root)).collect();
    installed.sort_by_key(|jdk| std::cmp::Reverse(jdk.major));
    installed
        .iter()
        .find(|jdk| jdk.javac().is_some())
        .cloned()
        .or_else(|| first.into_iter().next())
        .or_else(|| installed.into_iter().next())
}

/// The JDK at `home`, or at the folder `home` is `bin` of.
fn home_of(home: &Path) -> Option<Jdk> {
    Jdk::at(home).or_else(|| Jdk::at(home.parent()?))
}

/// The JDK that has the `java` at `java`, following the links of a stub on the `PATH`.
fn home_of_java(java: &Path) -> Option<Jdk> {
    let real = std::fs::canonicalize(java).unwrap_or_else(|_| java.to_path_buf());
    let real = real
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .map_or(real.clone(), PathBuf::from);
    home_of(real.parent()?.parent()?).or_else(|| home_of(java.parent()?.parent()?))
}

/// The JDKs among the folders of `root`, or `root` itself when it is one, which the folders
/// of macOS wrap in `Contents/Home`.
fn jdks_in(root: &Path) -> Vec<Jdk> {
    let mut found: Vec<Jdk> = Jdk::at(root).into_iter().collect();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        if let Some(jdk) = Jdk::at(&path).or_else(|| Jdk::at(&path.join("Contents").join("Home"))) {
            found.push(jdk);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake JDK folder: `bin/java`, `bin/javac` when `compiler`, and a `release` file.
    fn jdk(root: &Path, name: &str, version: &str, compiler: bool) -> PathBuf {
        let home = root.join(name);
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).expect("folders");
        std::fs::write(bin.join(exe("java")), "").expect("java");
        if compiler {
            std::fs::write(bin.join(exe("javac")), "").expect("javac");
        }
        std::fs::write(
            home.join("release"),
            format!("JAVA_VERSION=\"{version}\"\n"),
        )
        .expect("release");
        home
    }

    #[test]
    fn versions_are_read_the_old_way_and_the_new_way() {
        assert_eq!(major_of_version("21.0.1"), Some(21));
        assert_eq!(major_of_version("1.8.0_292"), Some(8));
        assert_eq!(major_of_version("25"), Some(25));
        assert_eq!(major_of_version("17-ea"), Some(17));
        assert_eq!(major_of_version("none"), None);
        assert_eq!(
            major_of_release("IMPLEMENTOR=\"x\"\nJAVA_VERSION=\"17.0.2\"\n"),
            Some(17)
        );
    }

    #[test]
    fn the_named_jdk_comes_before_java_home_and_the_path() {
        let folder = tempfile::tempdir().expect("folder");
        let named = jdk(folder.path(), "named", "17.0.1", true);
        let env = jdk(folder.path(), "env", "21.0.1", true);
        let places = Places {
            java_home: Some(env.clone()),
            ..Places::default()
        };
        assert_eq!(find(Some(&named), &places).expect("found").home, named);
        assert_eq!(find(None, &places).expect("found").home, env);
        // The folder of `bin` stands for the JDK too.
        let from_bin = find(Some(&env.join("bin")), &Places::default()).expect("found");
        assert_eq!(from_bin.home, env);
        assert_eq!(from_bin.major, Some(21));
    }

    #[test]
    fn the_newest_installed_jdk_with_a_compiler_is_the_last_resort() {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().join("jvm");
        jdk(&root, "jdk-17", "17.0.9", true);
        let newest = jdk(&root, "jdk-21", "21.0.2", true);
        jdk(&root, "jre-25", "25.0.1", false);
        let places = Places {
            roots: vec![root, folder.path().join("missing")],
            ..Places::default()
        };
        let found = find(None, &places).expect("found");
        assert_eq!(found.home, newest);
        assert!(found.javac().is_some());
    }

    #[test]
    fn a_jre_is_found_when_there_is_nothing_better() {
        let folder = tempfile::tempdir().expect("folder");
        let jre = jdk(folder.path(), "jre", "11.0.1", false);
        let places = Places {
            java_home: Some(jre.clone()),
            ..Places::default()
        };
        let found = find(None, &places).expect("found");
        assert_eq!(found.home, jre);
        assert!(found.javac().is_none());
        assert!(find(None, &Places::default()).is_none());
    }
}
