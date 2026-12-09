//! Real shells started with integration: the marks that arrive and the blocks they make. A shell
//! that is not on the machine is skipped.

use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use vireo_terminal::{
    Block, BlockState, Blocks, PromptStyle, Terminal, TerminalEvent, TerminalOptions,
};

const TIMEOUT: Duration = Duration::from_secs(30);

fn in_path(names: &[&str]) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

fn powershell() -> Option<PathBuf> {
    in_path(&["pwsh.exe", "pwsh", "powershell.exe"])
}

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
        self.terminal.write(format!("{line}\r").as_bytes());
        self.wait(line, |blocks| {
            blocks.items.len() > finished
                && matches!(blocks.items[finished].state, BlockState::Finished { .. })
                && blocks
                    .items
                    .last()
                    .is_some_and(|block| block.state == BlockState::Prompt && block.input.is_some())
        })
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
    let Some(program) = powershell() else {
        eprintln!("skipped: no PowerShell on this machine");
        return;
    };
    let shell = start(
        program,
        &["-NoLogo", "-NoProfile"],
        PromptStyle::Minimal,
        &[],
    );
    shell.ready();

    let blocks = shell.run("Write-Output hello", 0);
    let first = &blocks.items[0];
    assert_eq!(code_of(first), Some(0));
    assert_eq!(first.command.as_deref(), Some("Write-Output hello"));
    assert_eq!(shell.output(first), "hello");
    let folder = first.cwd.as_deref().expect("the folder");
    assert!(folder.ends_with(&folder_name(&shell)), "{folder}");

    let blocks = shell.run("cmd /c exit 3", 1);
    assert_eq!(code_of(&blocks.items[1]), Some(3));
    assert_eq!(blocks.items[1].command.as_deref(), Some("cmd /c exit 3"));

    // A command of the shell itself that fails has no code of a program.
    let blocks = shell.run("Get-Item .\\missing-file-zz", 2);
    assert_eq!(code_of(&blocks.items[2]), Some(1));
    assert!(shell.output(&blocks.items[2]).contains("missing-file-zz"));

    let blocks = shell.run("Write-Output again", 3);
    assert_eq!(code_of(&blocks.items[3]), Some(0));

    // The prompt of the minimal style is an arrow, which the terminal draws its folder above.
    let last = blocks.items.last().expect("a prompt");
    let row = shell.terminal.row_text(last.start).expect("the prompt row");
    assert_eq!(row.text().trim_end(), "\u{203a}");
    assert_eq!(last.input.map(|input| input.column), Some(2));
    assert!(blocks.input_empty);
}

#[test]
fn powershell_keeps_its_own_prompt_when_asked_to() {
    let Some(program) = powershell() else {
        eprintln!("skipped: no PowerShell on this machine");
        return;
    };
    let shell = start(program, &["-NoLogo", "-NoProfile"], PromptStyle::Shell, &[]);
    let blocks = shell.ready();

    let last = blocks.items.last().expect("a prompt");
    let row = shell.terminal.row_text(last.start).expect("the prompt row");
    assert!(row.text().starts_with("PS "), "{:?}", row.text());

    let blocks = shell.run("Write-Output kept", 0);
    assert_eq!(shell.output(&blocks.items[0]), "kept");
}

#[test]
fn bash_prints_its_marks_with_the_exit_codes_and_the_folder() {
    let Some(program) = bash() else {
        eprintln!("skipped: no bash on this machine");
        return;
    };
    let shell = start(program, &[], PromptStyle::Minimal, &[("LANG", "C.UTF-8")]);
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
    let Some(program) = powershell() else {
        eprintln!("skipped: no PowerShell on this machine");
        return;
    };
    let shell = start(
        program,
        &["-NoLogo", "-NoProfile"],
        PromptStyle::Minimal,
        &[],
    );
    shell.terminal.resize(80, 12, 8, 16);
    shell.ready();
    shell.run("Write-Output one", 0);
    shell.run("Write-Output two; Write-Output three", 1);
    shell.run("Get-Item .\\missing-file-zz", 2);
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
                "Get-Item .\\missing-file-zz",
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
