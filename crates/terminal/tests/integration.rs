//! Real shells started with integration: the marks that arrive and the blocks they make. A shell
//! that is not on the machine is skipped.

use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use vireo_terminal::{
    Block, BlockState, Blocks, PromptStyle, Terminal, TerminalEvent, TerminalOptions,
};

const TIMEOUT: Duration = Duration::from_secs(30);
/// How long a typed line may take to start before it is typed again (see `Shell::type_line`).
const RETYPE_AFTER: Duration = Duration::from_secs(5);

fn in_path(names: &[&str]) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// Every PowerShell on the machine: PowerShell 7, and Windows PowerShell 5.1 where there is one,
/// since the script has to work in both and a machine often has both.
fn powershells() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for names in [&["pwsh.exe", "pwsh"][..], &["powershell.exe"][..]] {
        if let Some(path) = in_path(names)
            && !found.contains(&path)
        {
            found.push(path);
        }
    }
    found
}

/// The shells of `powershells` to run `test` with, or none when the machine has no PowerShell.
fn each_powershell(test: impl Fn(PathBuf)) {
    let found = powershells();
    if found.is_empty() {
        eprintln!("skipped: no PowerShell on this machine");
    }
    for program in found {
        eprintln!("with {}", program.display());
        test(program);
    }
}

/// A program that is not part of the shell and ends with the code 3.
const EXIT_THREE: &str = if cfg!(windows) {
    "cmd /c exit 3"
} else {
    "sh -c 'exit 3'"
};

/// PowerShell loads its line editor on the first line it reads, which makes a named mutex of
/// the system. On Unix that is created in a folder shared by every process, and several shells
/// starting together can fail to create it. The shells are so started one after the other.
static POWERSHELL_START: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The bash of Git for Windows, since the one on the path of Windows may be a launcher for
/// another system's.
fn bash() -> Option<PathBuf> {
    if cfg!(windows) {
        ["ProgramFiles", "ProgramW6432", "LOCALAPPDATA"]
            .iter()
            .filter_map(env::var_os)
            .flat_map(|root| {
                let root = PathBuf::from(root);
                [
                    root.join("Git").join("bin").join("bash.exe"),
                    root.join("Programs")
                        .join("Git")
                        .join("bin")
                        .join("bash.exe"),
                ]
            })
            .find(|path| path.is_file())
    } else {
        in_path(&["bash"])
    }
}

/// Whether `bash` has the integration, which needs bash 4.4 to tell when a command starts. The
/// one macOS has is 3.2, which is left as it is.
fn bash_is_supported(bash: &PathBuf) -> bool {
    let Ok(output) = std::process::Command::new(bash)
        .args(["-c", "echo ${BASH_VERSINFO[0]} ${BASH_VERSINFO[1]}"])
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut numbers = text
        .split_whitespace()
        .filter_map(|n| n.parse::<u32>().ok());
    match (numbers.next(), numbers.next()) {
        (Some(major), Some(minor)) => (major, minor) >= (4, 4),
        _ => false,
    }
}

struct Shell {
    terminal: Terminal,
    dir: tempfile::TempDir,
}

fn start(shell: PathBuf, args: &[&str], prompt: PromptStyle, env: &[(&str, &str)]) -> Shell {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut options = TerminalOptions {
        shell: Some(shell),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        working_dir: Some(dir.path().to_path_buf()),
        prompt: Some(prompt),
        ..TerminalOptions::default()
    };
    options.env.extend(
        env.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
    );
    options
        .env
        .push(("HOME".to_owned(), dir.path().to_string_lossy().into_owned()));
    let terminal = Terminal::spawn(&options, |_: TerminalEvent| {}).expect("a shell");
    Shell { terminal, dir }
}

/// A PowerShell without profile, at its first prompt, one at a time (see [`POWERSHELL_START`]).
fn start_powershell(program: PathBuf, prompt: PromptStyle, size: Option<(u16, u16)>) -> Shell {
    let _starting = POWERSHELL_START
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let shell = start(program, &["-NoLogo", "-NoProfile"], prompt, &[]);
    if let Some((columns, rows)) = size {
        shell.terminal.resize(columns, rows, 8, 16);
    }
    shell.ready();
    shell
}

impl Shell {
    /// Waits until `done` holds for the blocks.
    fn wait(&self, what: &str, done: impl Fn(&Blocks) -> bool) -> Blocks {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(blocks) = self.terminal.blocks()
                && done(&blocks)
            {
                return blocks;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; screen:\n{}\nblocks: {:#?}",
                self.terminal.snapshot().text(),
                self.terminal.blocks()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn ready(&self) -> Blocks {
        self.wait("the first prompt", |blocks| {
            blocks
                .items
                .last()
                .is_some_and(|block| block.state == BlockState::Prompt && block.input.is_some())
        })
    }

    /// Types `line` and waits for the command to end and the next prompt to show.
    fn run(&self, line: &str, finished: usize) -> Blocks {
        self.type_line(line, finished);
        self.wait(line, |blocks| {
            blocks.items.len() > finished
                && matches!(blocks.items[finished].state, BlockState::Finished { .. })
                && blocks
                    .items
                    .last()
                    .is_some_and(|block| block.state == BlockState::Prompt && block.input.is_some())
        })
    }

    /// Types `line` at the prompt of block `index` until the command starts. A line editor that
    /// is still loading when the prompt shows can drop what is typed, as PowerShell's does on a
    /// slow first start on Unix: a line that did not start is cleared and typed again, which
    /// never runs a command twice, since it is typed again only while the prompt still waits.
    fn type_line(&self, line: &str, index: usize) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.terminal.write(format!("{line}\r").as_bytes());
            let retry = Instant::now() + RETYPE_AFTER;
            while Instant::now() < retry {
                let started = self.terminal.blocks().is_some_and(|blocks| {
                    blocks
                        .items
                        .get(index)
                        .is_some_and(|block| block.state != BlockState::Prompt)
                });
                if started {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if cfg!(windows) || Instant::now() >= deadline {
                return;
            }
            // Ctrl+A and Ctrl+K: to the start of the line, and everything after it away.
            self.terminal.write(b"\x01\x0b");
        }
    }

    fn output(&self, block: &Block) -> String {
        self.terminal.text_of_rows(block.output_start, block.end)
    }
}

fn code_of(block: &Block) -> Option<i32> {
    match block.state {
        BlockState::Finished { code, .. } => code,
        ref other => panic!("not finished: {other:?}"),
    }
}

fn folder_name(shell: &Shell) -> String {
    shell
        .dir
        .path()
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn powershell_prints_its_marks_with_the_exit_codes_and_the_folder() {
    each_powershell(|program| {
        let shell = start_powershell(program, PromptStyle::Minimal, None);

        let blocks = shell.run("Write-Output hello", 0);
        let first = &blocks.items[0];
        assert_eq!(code_of(first), Some(0));
        assert_eq!(first.command.as_deref(), Some("Write-Output hello"));
        assert_eq!(shell.output(first), "hello");
        let folder = first.cwd.as_deref().expect("the folder");
        assert!(folder.ends_with(&folder_name(&shell)), "{folder}");

        let blocks = shell.run(EXIT_THREE, 1);
        assert_eq!(code_of(&blocks.items[1]), Some(3));
        assert_eq!(blocks.items[1].command.as_deref(), Some(EXIT_THREE));

        // A command of the shell itself that fails has no code of a program, and the code of the
        // program before it is not taken for its own.
        let blocks = shell.run("Get-Item ./missing-file-zz", 2);
        assert_eq!(code_of(&blocks.items[2]), Some(1));
        assert!(shell.output(&blocks.items[2]).contains("missing-file-zz"));

        let blocks = shell.run("Write-Output again", 3);
        assert_eq!(code_of(&blocks.items[3]), Some(0));

        // The same program twice: a code that is the one before is still the code of this run.
        let blocks = shell.run(EXIT_THREE, 4);
        assert_eq!(code_of(&blocks.items[4]), Some(3));
        let blocks = shell.run(EXIT_THREE, 5);
        assert_eq!(code_of(&blocks.items[5]), Some(3));

        // A program that is not there is a failure of the shell.
        let blocks = shell.run("vireo-no-such-program-zz", 6);
        assert_eq!(code_of(&blocks.items[6]), Some(1));

        // A program that succeeds after one that failed.
        let blocks = shell.run("Write-Output done", 7);
        assert_eq!(code_of(&blocks.items[7]), Some(0));

        // The word that ends the marks is the shell's own, not the environment of what it runs.
        let blocks = shell.run("Write-Output \"nonce=[$env:VIREO_MARK_NONCE]\"", 8);
        assert_eq!(shell.output(&blocks.items[8]), "nonce=[]");

        // PowerShell 7 can make a program that fails an error of its own, which still has the
        // code of the program.
        let blocks = shell.run("$PSNativeCommandUseErrorActionPreference = $true", 9);
        assert_eq!(code_of(&blocks.items[9]), Some(0));
        let blocks = shell.run(EXIT_THREE, 10);
        assert_eq!(code_of(&blocks.items[10]), Some(3));
        let blocks = shell.run("Get-Item ./missing-file-zz", 11);
        assert_eq!(code_of(&blocks.items[11]), Some(1));

        // The prompt of the minimal style is an arrow, which the terminal draws its folder above.
        let last = blocks.items.last().expect("a prompt");
        let row = shell.terminal.row_text(last.start).expect("the prompt row");
        assert_eq!(row.text().trim_end(), "\u{203a}");
        assert_eq!(last.input.map(|input| input.column), Some(2));
        assert!(blocks.input_empty);
    });
}

#[test]
fn powershell_keeps_its_own_prompt_when_asked_to() {
    each_powershell(|program| {
        let shell = start_powershell(program, PromptStyle::Shell, None);
        let blocks = shell.ready();

        let last = blocks.items.last().expect("a prompt");
        let row = shell.terminal.row_text(last.start).expect("the prompt row");
        assert!(row.text().starts_with("PS "), "{:?}", row.text());

        let blocks = shell.run("Write-Output kept", 0);
        assert_eq!(shell.output(&blocks.items[0]), "kept");
    });
}

/// What a shell of the Unix family prints: the commands, their output, their codes and the
/// empty lines that are no command.
fn check_posix_marks(shell: &Shell) {
    shell.ready();

    let blocks = shell.run("echo hello", 0);
    assert_eq!(code_of(&blocks.items[0]), Some(0));
    assert_eq!(blocks.items[0].command.as_deref(), Some("echo hello"));
    assert_eq!(shell.output(&blocks.items[0]), "hello");
    assert!(blocks.items[0].cwd.is_some());

    let blocks = shell.run("(exit 4)", 1);
    assert_eq!(code_of(&blocks.items[1]), Some(4));

    // Enter on an empty line is no command, and leaves a prompt that is not a block.
    shell.terminal.write(b"\r");
    let blocks = shell.run("echo after", 3);
    assert_eq!(blocks.items[2].state, BlockState::Empty);
    assert_eq!(shell.output(&blocks.items[3]), "after");

    // The word that ends the marks is the shell's own, not the environment of what it runs.
    let blocks = shell.run("echo \"nonce=[${VIREO_MARK_NONCE-}]\"", 4);
    assert_eq!(shell.output(&blocks.items[4]), "nonce=[]");
}

#[test]
fn bash_prints_its_marks_with_the_exit_codes_and_the_folder() {
    let Some(program) = bash() else {
        eprintln!("skipped: no bash on this machine");
        return;
    };
    if !bash_is_supported(&program) {
        eprintln!(
            "skipped: {} is older than bash 4.4, which is left without marks",
            program.display()
        );
        return;
    }
    let shell = start(program, &[], PromptStyle::Minimal, &[("LANG", "C.UTF-8")]);
    check_posix_marks(&shell);
}

#[test]
fn zsh_prints_its_marks_with_the_exit_codes_and_the_folder() {
    let Some(program) = in_path(&["zsh"]) else {
        eprintln!("skipped: no zsh on this machine");
        return;
    };
    // The mark zsh prints when a line ends without a newline is not part of what is checked.
    let shell = start(
        program,
        &[],
        PromptStyle::Minimal,
        &[("LANG", "en_US.UTF-8"), ("PROMPT_EOL_MARK", "")],
    );
    check_posix_marks(&shell);
}

impl Shell {
    /// Waits until what is on the screen stops changing, as after a resize, when the pseudoconsole
    /// draws the screen again.
    fn settle(&self) {
        let deadline = Instant::now() + TIMEOUT;
        let mut stable = 0;
        let mut last = self.terminal.cell_lines().len();
        let mut text = self.terminal.snapshot().text();
        while stable < 5 {
            assert!(Instant::now() < deadline, "the screen never settled");
            std::thread::sleep(Duration::from_millis(100));
            let now = self.terminal.snapshot().text();
            let lines = self.terminal.cell_lines().len();
            stable = if now == text && lines == last {
                stable + 1
            } else {
                0
            };
            (text, last) = (now, lines);
        }
    }
}

#[test]
fn powershell_blocks_stay_on_their_commands_when_the_terminal_is_resized() {
    each_powershell(blocks_stay_when_resized);
}

fn blocks_stay_when_resized(program: PathBuf) {
    let shell = start_powershell(program, PromptStyle::Minimal, Some((80, 12)));
    shell.run("Write-Output one", 0);
    shell.run("Write-Output two; Write-Output three", 1);
    shell.run("Get-Item ./missing-file-zz", 2);
    shell.terminal.write(b"Start-Sleep 30\r");
    shell.wait("the sleep to run", |blocks| {
        blocks
            .items
            .last()
            .is_some_and(|block| matches!(block.state, BlockState::Running { .. }))
    });

    // The screen gets taller and shorter, which the pseudoconsole answers by drawing it again
    // from the top; the lines it draws over must be those it has, not ones that came back from
    // the history.
    for rows in [40, 8, 30, 12] {
        shell.terminal.resize(80, rows, 8, 16);
        shell.settle();
        let blocks = shell
            .terminal
            .blocks()
            .unwrap_or_else(|| panic!("no blocks at {rows} rows"));
        let commands: Vec<_> = blocks
            .items
            .iter()
            .map(|block| block.command.as_deref().unwrap_or_default())
            .collect();
        assert_eq!(
            commands,
            [
                "Write-Output one",
                "Write-Output two; Write-Output three",
                "Get-Item ./missing-file-zz",
                "Start-Sleep 30"
            ],
            "at {rows} rows"
        );
        for block in &blocks.items {
            let prompt = shell.terminal.row_text(block.start).expect("a prompt row");
            let typed = prompt.text().trim_start_matches('\u{203a}').trim();
            assert_eq!(Some(typed), block.command.as_deref(), "at {rows} rows");
        }
        assert!(matches!(blocks.items[3].state, BlockState::Running { .. }));
    }

    // The width changes what the pseudoconsole draws, which no longer matches the lines the
    // terminal has: the blocks are as they were or gone, and never out of place.
    for columns in [50, 120, 30, 80] {
        shell.terminal.resize(columns, 12, 8, 16);
        shell.settle();
        if let Some(blocks) = shell.terminal.blocks() {
            let mut after = 0;
            for block in &blocks.items {
                assert!(after <= block.start && block.start <= block.output_start);
                assert!(block.output_start <= block.end && block.end <= blocks.end);
                after = block.end;
            }
        }
    }
}
