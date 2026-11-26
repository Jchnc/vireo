# Vireo

Vireo is a fast, light desktop IDE written in Rust on top of GPUI. It targets Windows first, with macOS and Linux to follow. Remote work over SFTP is a first-class feature, and the editor is extensible through TOML manifests and Luau scripts.

## Status

Early development, Phase 10: a folder-based editor with syntax highlighting, language servers, remote folders over SSH, a live Markdown preview, an integrated terminal, git status and extensions. Open a local folder or one on a remote host, browse it in a file tree colored by git status, jump to any file with quick open, search and replace across local folders, and edit files in tabs with multiple cursors, IME input and changed lines marked in the gutter. Twenty-seven languages and kinds of file are highlighted with tree-sitter, project files such as `.env`, `.gitignore`, `Dockerfile` and `Makefile` among them, installed language servers provide errors, completion, hover and go to definition, and extensions add themes, file associations, language servers and Luau commands.

## Requirements

- The Rust toolchain pinned in `rust-toolchain.toml` (installed automatically by `rustup`).
- Windows: the MSVC build tools (Visual Studio Build Tools with the C++ workload).

## Build, run, test

```sh
cargo build --workspace
cargo run -p vireo-app
cargo run --release -p vireo-app -- path/to/file.txt
cargo run --release -p vireo-app -- path/to/folder
cargo test --workspace
```

## Keyboard shortcuts

On macOS, Cmd replaces Ctrl.

| Action | Shortcut |
| --- | --- |
| New file / open file / open folder | Ctrl+N / Ctrl+O / Ctrl+K Ctrl+O |
| Connect to host | Ctrl+K Ctrl+R |
| Markdown preview | Ctrl+K V or Ctrl+Shift+V |
| Explain the error at the cursor (Escape closes it) | Ctrl+K Ctrl+E |
| Command palette | Ctrl+Shift+P or F1 |
| Terminal / new terminal | Ctrl+` / Ctrl+Shift+` |
| Find in the terminal | Ctrl+F while the terminal has focus |
| Color theme | Ctrl+K Ctrl+T |
| Go to line | Ctrl+G |
| Toggle word wrap | Alt+Z |
| Send the request of the line / of the tab | Ctrl+Alt+R / Ctrl+Enter |
| Find / replace in the file | Ctrl+F / Ctrl+H (F3, Shift+F3 for next and previous) |
| Go to matching bracket | Ctrl+Shift+\\ |
| Fold / unfold | Ctrl+Shift+[ / Ctrl+Shift+] |
| Toggle fold | Ctrl+K Ctrl+L |
| Fold all / unfold all | Ctrl+K Ctrl+0 / Ctrl+K Ctrl+J |
| Fold level 1 … 7 | Ctrl+K Ctrl+1 … Ctrl+K Ctrl+7 |
| Fold all block comments | Ctrl+K Ctrl+/ |
| Fold all except the cursor's blocks | Ctrl+K Ctrl+- |
| Settings | Ctrl+, |
| Keyboard shortcuts | Ctrl+K Ctrl+S |
| Close all tabs | Ctrl+K Ctrl+W |
| Rename / delete in the file tree | F2 / Delete |
| Save / save as | Ctrl+S / Ctrl+Shift+S |
| Go to anything: files, symbols, commands, branches | Ctrl+P (then Ctrl+Enter opens beside) |
| Go to symbol in the file / in the workspace | Ctrl+Shift+O / Ctrl+T |
| Search in folder | Ctrl+Shift+F (Alt+C case, Alt+W word, Alt+R regex) |
| Replace in folder | Ctrl+Shift+H (Ctrl+Alt+Enter replaces all) |
| Explorer / source control / toggle sidebar | Ctrl+Shift+E / Ctrl+Shift+G / Ctrl+B |
| Close tab / next / previous | Ctrl+W / Ctrl+Tab / Ctrl+Shift+Tab |
| Reopen closed tab | Ctrl+Shift+T |
| Split editor right / down | Ctrl+\ / Ctrl+K Ctrl+\ |
| Focus next / previous group | Ctrl+K Ctrl+Right / Ctrl+K Ctrl+Left |
| Focus group 1 / 2 / 3 | Ctrl+1 / Ctrl+2 / Ctrl+3 |
| Move editor to next / previous group | Ctrl+Alt+Right / Ctrl+Alt+Left |
| Add cursor above / below | Ctrl+Alt+Up / Ctrl+Alt+Down |
| Box (column) selection | Alt+Shift+drag or middle-button drag; Ctrl+Shift+Alt+Arrow keys |
| Select next occurrence | Ctrl+D |
| Move line up / down | Alt+Up / Alt+Down |
| Toggle line comment / block comment | Ctrl+/ / Shift+Alt+A |
| Expand / shrink selection | Shift+Alt+Right / Shift+Alt+Left (Ctrl+Cmd+Shift+Right / Left on macOS) |
| Join lines | Ctrl+J |
| Trim trailing whitespace | Ctrl+K Ctrl+X |
| Back / forward | Alt+Left / Alt+Right or the mouse buttons (Ctrl+- / Ctrl+Shift+- on macOS) |
| Next / previous problem | F8 / Shift+F8 |
| Zoom in / out / reset | Ctrl+= / Ctrl+- / Ctrl+0 |
| Paste without moving the code to the cursor's indentation | Ctrl+Shift+Alt+V |
| Completion (shows or hides its panel while the list is open) / go to definition | Ctrl+Space / F12 or Ctrl+click |
| Show hover | Ctrl+K Ctrl+I |
| Next / previous change | Alt+F5 / Shift+Alt+F5 |
| Show hunk / stage selected ranges / revert hunk | Ctrl+K Ctrl+H / Ctrl+K Ctrl+Alt+S / Ctrl+K Ctrl+Alt+R |
| Next / previous merge conflict (while the file has conflicts) | F7 / Shift+F7 |
| Accept current / incoming / both changes of the conflict at the cursor | Ctrl+K Ctrl+Alt+C / Ctrl+K Ctrl+Alt+I / Ctrl+K Ctrl+Alt+B |
| Accept all current / all incoming changes | Ctrl+K Ctrl+Shift+Alt+C / Ctrl+K Ctrl+Shift+Alt+I |
| Quick fix | Ctrl+. |
| Rename symbol / find references | F2 / Shift+F12 |
| Format document / selection | Shift+Alt+F / Ctrl+K Ctrl+F |
| Problems / terminal panel | Ctrl+Shift+M / Ctrl+` |
| Run the default build task | Ctrl+Shift+B |
| Start debugging, or continue | F5 |
| Step over / into / out | F10 / F11 / Shift+F11 |
| Stop / restart debugging | Shift+F5 / Ctrl+Shift+F5 |
| Toggle a breakpoint | F9 |
| Toggle a bookmark / name it | Ctrl+Alt+K / Ctrl+Shift+Alt+K |
| Next / previous bookmark | Ctrl+Alt+L / Ctrl+Alt+J |
| Run and Debug view / Debug Console | Ctrl+Alt+D / Ctrl+Shift+Y |
| Focus next / previous part (sidebar, editor, panel) | F6 / Shift+F6 |
| Focus the breadcrumbs | Ctrl+Shift+. |

### Customizing shortcuts

Preferences: Keyboard Shortcuts (Ctrl+K Ctrl+S) opens the shortcuts editor in a tab: every command with its keys drawn as key caps, sorted into categories (File, Edit, Selection, View, Go, Run, Terminal, Git, Preferences, Help) down the left, with the number of commands in each. Each row says where its keys come from (Default, or User for your own), shows where they apply when that is not the whole window, and marks keys that another command uses too (the Conflicts entry lists them). Type in the search box to find a command by name, category or keys, or press the keyboard button in the box and then a chord to see what it runs. Double-click a row, or select it with Up and Down and press Enter, to record new keys: press them as you would use them (a chord is up to three strokes), and the card shows the keys as typed and the commands they would collide with before anything is saved; Enter saves, Escape cancels, Backspace forgets the last stroke, and an optional context limits where the keys apply. The plus button adds another shortcut to a command, the cross removes one, and the arrow brings a command's default keys back. Every change is written to `keybindings.json` (comments in it are kept) and applied at once. The Cheat sheet button shows the commands that have keys in two columns, the ones used most first, and Export saves the same as a Markdown document. Preferences: Open Keyboard Shortcuts File opens the file itself, in the configuration directory next to `settings.json`. Saving it applies it at once, and the command palette and tooltips show the keys now in use.

The file is a list of entries, in the style of VS Code; comments and trailing commas are allowed:

```json
[
  // Run a command on other keys.
  { "key": "ctrl-shift-d", "command": "editor::DuplicateLines" },
  // A leading "-" removes the default keys of a command, or only the given key.
  { "key": "ctrl-b", "command": "-workspace::ToggleSidebar" },
  { "command": "-workspace::ToggleWordWrap" },
  // null frees a key; "context" limits where an entry applies.
  { "key": "ctrl-k ctrl-o", "command": null, "context": "Workspace" }
]
```

Keys are written `ctrl-shift-d` or `Ctrl+Shift+D`; a chord is several keys separated by spaces, as in `ctrl-k ctrl-o`. A command is named as in the shortcut list: `workspace::` for window commands and `editor::` for text editing. Without a `context`, an entry applies where the command's own keys do (`Workspace` or `Editor`). Entries that are wrong are reported with their line and left out; the rest still apply.

### Snippets

Snippets are written in files of the `snippets` folder in the configuration directory, next to `settings.json`, in the format of Visual Studio Code's snippet files, so that snippets can be pasted from there. `<language>.json` holds the snippets of one language and is named as the language is, in lowercase (`rust.json`, `python.json`, `typescript.json`; also `cpp.json` for C++, `typescriptreact.json` for TSX, `shellscript.json` for Bash and `plaintext.json` for files without a language). `global.json`, and any file ending in `.code-snippets`, hold snippets for every language or, with a `scope`, for the languages it lists. Comments and trailing commas are allowed.

```json
{
  "Print a value": {
    "prefix": ["log", "pr"],
    "body": ["println!(\"${1:value} = {}\", $1);", "$0"],
    "description": "Print a value and its name"
  }
}
```

A snippet is a name with a `prefix` (the text typed to get it, or a list of them; without one the snippet is only inserted by name), a `body` (a string or a list of lines, which are joined with line breaks and lined up with the line they go into) and a `description`. A snippet in a global file may have a `scope` such as `"rust,toml"`. A snippet of a language file replaces the one of a global file that has the same name. The files are read again when they change, whether written in Vireo, where saving also says "Snippets applied.", or by another program, which is noticed within a couple of seconds; a mistake in a file is reported with its file and place, and the snippets that are fine are kept.

The body is written as snippets are for language servers: `$1`, `$2` are the places Tab goes to in that order, `${1:text}` has text in it, placeholders nest (`${1:a ${2:b}}`), `${1|one,two|}` offers a list of choices, `$0` is where the cursor ends (the end of the text without it), and a place written twice is a mirror: what is typed into the first is copied into the others. `\$`, `\}` and `\\` write the characters they name. Variables are written `$NAME`, `${NAME}`, `${NAME:default}` (the default stands in when the variable has no value) or `${NAME/regex/format/options}`, which changes the value with a regular expression; the format takes `$1` and `${1:/upcase}`, `/downcase`, `/capitalize`, `/pascalcase`, `/camelcase`, `${1:+text}`, `${1:-text}` and `${1:?then:otherwise}`. The ones known are `TM_SELECTED_TEXT`, `TM_CURRENT_LINE`, `TM_CURRENT_WORD`, `TM_LINE_INDEX`, `TM_LINE_NUMBER`, `TM_FILENAME`, `TM_FILENAME_BASE`, `TM_DIRECTORY`, `TM_FILEPATH`, `RELATIVE_FILEPATH`, `WORKSPACE_NAME`, `WORKSPACE_FOLDER`, `CLIPBOARD` (read only when a snippet uses it), `CURSOR_INDEX`, `CURSOR_NUMBER`, `LINE_COMMENT`, `BLOCK_COMMENT_START`, `BLOCK_COMMENT_END`, `RANDOM`, `RANDOM_HEX`, `UUID` and `CURRENT_YEAR`, `CURRENT_YEAR_SHORT`, `CURRENT_MONTH`, `CURRENT_MONTH_NAME`, `CURRENT_MONTH_NAME_SHORT`, `CURRENT_DATE`, `CURRENT_DAY_NAME`, `CURRENT_DAY_NAME_SHORT`, `CURRENT_HOUR`, `CURRENT_MINUTE`, `CURRENT_SECOND`, `CURRENT_SECONDS_UNIX` and `CURRENT_TIMEZONE_OFFSET`; the date and time are in UTC. A known variable that has no value where the snippet goes is nothing, a name that is not known is written as itself and becomes a place to type, and anything that does not read as snippet syntax (an unfinished `${1:`, a lone `$`) is text.

Snippets: Configure User Snippets (in the command palette) lists the languages, the one of the file being edited first and a new global file at the top, with the name of each file and whether it exists; choosing one opens it, creating it first from a commented example to uncomment and change. Snippets: Insert Snippet lists the snippets for the language of the file by name, with their prefixes and descriptions, and puts the one chosen at the cursor, where it replaces the selection, which `$TM_SELECTED_TEXT` then holds; it also lists snippets that have no prefix.

The snippets of the language of the file are in the completion list, found by their prefix, with a snippet icon, what they are for beside the prefix and, in the panel, the text they insert. Several prefixes make several items. `editor.snippet_suggestions` (Snippet Suggestions in the settings) says where they sit among what the language server offers: `first`, `inline` (sorted in with the rest, the default) or `last`. Snippets are offered where there is no language server too.

## Everyday use

- Ctrl+F finds in the file and Ctrl+H replaces, with case, whole word and regular expression options (Alt+C, Alt+W, Alt+R); regex replacements accept `$1` and `${name}`. Matches are highlighted in the text and Replace All is a single undo step. In large files, which are searched in the background, the highlights follow your typing while the search runs again instead of vanishing.
- The filter button in the search field of the Search panel (a funnel) folds out two more fields, files to include and files to exclude. Each takes comma separated globs such as `src/**, *.rs`, with braces for alternatives (`*.{rs,toml}`); an include list searches only the files that match, and an exclude list skips files and folders that match and wins over the include list. A glob that does not parse turns its field red and says why, and nothing is searched until it is fixed. The fields keep their text while folded, and the button stays lit while a filter is in effect.
- Searching a local folder (Ctrl+Shift+F) is quick even in a very large one: Vireo keeps an index of the text of its files in memory, built in the background once the file list is known and kept current as files change, and a search opens only the files that can contain what you typed. Plain text and regular expressions both use it, as long as they contain a few letters in a row that every match must have; a pattern such as `\d+` searches every file as before. Results are exactly the ones a search without the index finds, with the same ignore rules, case, whole word and regular expression options: the index only decides which files are not worth opening, and only for files that are unchanged since it read them, so a search while the index is still being built, or about a file that was just saved, is still complete. Binary files, files over 1 MB, UTF-16 files and whatever does not fit in `search.index_max_size_mb` are searched without it. The index lives in memory only and is built again each time the folder is opened (about 1.5 seconds for 50,000 files); remote folders have none, as they search on the host instead. Turn it off with `search.index`.
- Developer: Toggle Performance Overlay (in the command palette) shows a small panel in a corner of the window: the time the last frame took to build and paint, with its rate and the median and 95th percentile over the last 120 frames, a sparkline of the latest 60 (a slow frame is a short bar), the time the editors spent on laying out and painting the last frame that drew them, how long the last keystrokes took from the key to the end of the frame that showed them (latest, average and worst), the state of the search index with its files and memory, and the language servers that are running. Drag its title to another corner, where it settles; the cross hides it. Frames are observed as the window draws them, so showing it does not make the window redraw more; an idle window shows the last frames it drew. Hidden, it costs nothing: no measuring, no timer and no extra work in the frame beyond one check.
- With a language server: F2 renames a symbol across files (open files change in place, others on disk), Shift+F12 lists its references, Shift+Alt+F formats the document, Ctrl+. offers the server's quick fixes and refactorings (including those that run a server command which then edits files), and Ctrl+Shift+O lists the symbols of the file (functions, types, fields, nested ones under their parent) in the go-to picker (described below), Ctrl+T searches the symbols of the whole workspace as you type and opens the one you pick, and typing `(` or `,` shows the signature of the call with the current parameter highlighted. Resting the pointer on a word shows what the server and the diagnostics say about it in a card that stays open while the pointer moves into it: diagnostics first with their severity and linked code, then the signature as highlighted code with its module path above and size line below, then the documentation with lists, tables, quotes and links. Where the server has no documentation to give, or there is no server at all, the card shows what the source says itself: the comment block above the declaration (or above the definition in the same file of the word under the pointer), as JSDoc with its `@param` and `@returns` tags, `///` and `//!` in Rust, docstrings and `#` comments in Python, `//` runs in Go and C, `--` in Lua and `#` in shell, with the declaration as highlighted code above it. `{@link Foo}` and ``[`Foo`]`` in those comments, and references a server left unresolved, go to the symbol when clicked, in this file or through the server. Its text can be selected and copied with Ctrl+C, links open in the browser or, for files, in a tab, and the wheel scrolls inside it; Escape, typing, scrolling or a click elsewhere closes it. Holding Ctrl while it is open adds the source of the symbol's definition below it, a dozen lines from the file where the server finds it, with a link to open it; letting go removes it. Ctrl+K Ctrl+I shows it for the cursor and moves the focus into it, where the arrow keys, Page Up and Page Down scroll. The Problems panel (Ctrl+Shift+M, or click the counts in the status bar) lists every error and warning by file; click one to jump to it.
- The completion list has a panel beside it that follows the selection, whether it was made with the arrow keys, Page Up and Page Down or a click: the kind of the item, the whole signature as highlighted code in the font of the editor, wrapped, and the documentation under it. Documentation the language server writes in Markdown is drawn with its lists, tables, code and links (a click on a link opens it and closes the list); plain text stays as it was written. A button copies the signature, and the text can be selected. The panel goes to the right of the list, to its left when the window ends first, and under or over it, away from the line being typed, when neither side has room; the list never covers the line either. Ctrl+Space shows or hides the panel while the list is open, which is kept in `editor.completion_docs` (Suggestion Details on the Editor page of the settings) so the next list opens as you left it.
- A language server that can fill in completion items later (`completionItem/resolve`) is asked about the selected item once the selection has rested for 80 ms, so moving quickly through the list asks only about where you stop; an earlier question is dropped when the selection moves on, and an answer is remembered for as long as the list lasts. What comes back fills in the panel: the documentation and the detail, which can be a better signature. It also brings the edits that go with the item, such as the `use` line an auto-import adds, and accepting the item makes them together with the insertion as one undo step, so Ctrl+Z takes both back. Accepting an item before its answer has come waits for it, for up to a second and a half, rather than leaving the import behind; moving the selection or typing cancels that wait.
- Snippet completions (a `for` loop, a function call) select their first placeholder and outline the others; Tab and Shift+Tab move between placeholders and Escape leaves the snippet. The whole snippet syntax of language servers is understood: `$1`, `${1:default}`, nested placeholders, `$0`, choices (`${1|one,two|}`, offered as a list under the placeholder), variables such as `$TM_FILENAME`, `$CLIPBOARD` and `$CURRENT_YEAR`, and placeholders written more than once, which mirror: what you type in the first is copied into the others as you type, in the same undo step, and the others are outlined while you are in it. A snippet has an icon in the list and its text, with the placeholders filled in, in the panel. If a language server stops, a notification says why, such as a Rust toolchain without the rust-analyzer component, and the status bar keeps a warning whose tooltip repeats the reason; click it, or run Language Servers: Restart, to start the servers again. Opening another folder restarts them for that folder.
- Language servers' inlay hints, such as inferred types and parameter names, appear in the code as muted labels that are not part of the file: the cursor skips them, a click on one lands where it is anchored, and they count towards word wrap. A label longer than 60 characters is cut short with an ellipsis, and hovering it shows the whole label in a tooltip. View: Toggle Inlay Hints switches them for the session.
- Word wrap (Alt+Z) breaks long lines between words at the edge of the editor; the arrow keys move through the wrapped rows, and the line keeps its place at the top when the width changes.
- Breadcrumbs under the tabs show the folders of the file below the open folder, the file, and, with a language server, the symbols around the cursor, innermost last; they follow the cursor as you move and refresh a moment after edits pause. Click a folder to list its entries (folders first; choosing a folder lists its own, choosing a file opens it), the file to list the files next to it, and a symbol to open the go-to picker on the symbols of the file with that one selected. Long trails drop segments from the left behind an ellipsis, sized from the shaped text of each segment, and hovering a symbol shows its full name. Ctrl+Shift+. (View: Focus Breadcrumbs) moves the keyboard into the bar, onto the innermost segment: Left and Right move between segments, Enter or Down opens the list of the segment, and Escape returns to the editor. Folder listings and symbols work in remote folders too. View: Toggle Breadcrumbs switches them for the session.
- Faint guides mark each indentation level, continuing through blank lines.
- Blocks of code fold: hover the gutter to show a chevron beside the line numbers on every line that starts a block, and click it, or press Ctrl+Shift+[ with the cursor in the block (Ctrl+Shift+] opens it, Ctrl+K Ctrl+L toggles). A folded block shows a muted pill after its first line; click the pill to open it again. The first line stays and the rest, up to and including the closing brace, hides; Up and Down step over it, the cursor never stays inside it (moving or typing into it, or going to a line in it, unfolds it), Ctrl+A selects the hidden text too and copying a selection across it copies that text. Folds stay as you edit above or below them and follow the line they start on. Fold All and Unfold All (Ctrl+K Ctrl+0, Ctrl+K Ctrl+J) are in the command palette as well. Fold Level 1 to 7 (Ctrl+K Ctrl+1 to Ctrl+K Ctrl+7) fold every block at that nesting depth, the outermost blocks being level 1, and open the levels around them so each folded block shows; folds deeper down are left as they are. Fold All Block Comments (Ctrl+K Ctrl+/) folds every comment block, and Fold All Except Cursor (Ctrl+K Ctrl+-) folds everything but the blocks the cursors are in. They are in the command palette and in the Fold submenu of the right-click menu, where the levels have a submenu of their own. Ranges come from the language server when it offers them, else from the syntax tree (blocks, functions, objects, runs of comments or imports, Markdown sections), else from the indentation.

- Sticky scroll keeps the first lines of the blocks around the top of the view pinned above the text while you scroll, outermost first: with the cursor deep in a function inside an `impl`, the `impl` and `fn` lines stay in view, each with its line number. At most five show by default; as the end of the innermost block approaches, its line slides up and out smoothly. Click a pinned line to scroll it to the top and put the cursor on it; the wheel scrolls through them as over the text. They scroll sideways with the text and use the same highlighting, soft wrap (a wrapped line shows its first row) and inlay hints. Blocks come from the same ranges as folding (comments and imports never pin; Markdown pins its headings), so it works without folding turned on.
- The minimap (`minimap`, off by default) is a picture of the whole file along the right edge of the editor: every line is a row of small blocks, one for each word in the color of its syntax, so the shape of the code reads at a glance. The viewport is a translucent slider that gets stronger under the pointer and while held; click anywhere to scroll there, or drag the slider. Changed lines get a bar in a lane on the left edge, in the colors of the gutter; diagnostics a tick on the right in their severity color; find matches a block where the text is; selections a band behind their rows. It follows folds and wrapping, as each row of the minimap is a row of the editor. A file taller than the minimap scrolls it along with the editor; past 50,000 rows every minimap row stands for several and shows a sample of them, so the whole file stays in view. What it draws is kept in tiles of 64 lines that an edit empties only where it happened, and only the lines in view are drawn, so its cost follows the height of the window, not the size of the file. `minimap_scale` (1 to 3) is the pixels each character takes; the minimap never takes more than a quarter of the editor's width and is left out of editors narrower than 420 pixels.
- Pasting several lines moves them to the indentation of the cursor (`smart_paste`, on by default). The least indented line of the pasted code takes the indentation of the line you paste into and the others keep their distance from it, so a block comes out looking as if it had been typed there, in tabs or spaces as the file has them; blank lines lose their spaces. A first line copied from the middle of a line, as `call(` out of `let x = call(`, counts with the indentation of the line it was copied from, which Vireo remembers with the text (text from other programs counts as starting a line). Whole lines copied with an empty selection take the indentation of the line they go above. Pasting with several cursors still gives each cursor one line when the clipboard has as many lines as there are cursors, and then changes nothing. The paste lands as it was copied and is moved by a second edit, so Ctrl+Z undoes only the moving and leaves the paste as copied, as an automatic correction would; the next Ctrl+Z removes the paste. Ctrl+Shift+Alt+V (Paste Plain in the command palette) pastes as copied. With `format_on_paste` on (off by default), the formatter of the file (see Formatting below) then formats what was pasted, at one cursor, in the lines the paste touches; the changes join the undo step that moved the paste, so one Ctrl+Z takes back the moving and the formatting together. An answer that arrives after you have typed on is dropped, and a paste that does not leave the file parsing is left as it is.
- Problems are written after the end of their line, as in an error lens: a severity icon and the first line of the most serious message of the line, in its color and a little faded, cut with an ellipsis at the edge of the view, with `(+2)` when more diagnostics start on the line, and a faint tint of the line in the same color. Rest the pointer on the message to open the same popup as on the underlined text, which stays open while you move into it. Wrapped lines write after their last row, folded headers write nothing, and the blame of the cursor's line gives way on a line that has a problem written after it. `editor.inline_diagnostics` is `off`, `errors`, `warnings` (the default, with errors) or `all`; `editor.diagnostic_line_highlight` turns the tint off.
- Play buttons in the gutter, muted until the pointer is over them, run what a file declares as a task in the terminal panel: Rust `fn main` (`cargo run -p <package> --bin <name>`, or `--example`), each `#[test]` or `#[tokio::test]` function (`cargo test -p <package> -- <path::to::test> --exact`) and `mod tests` (the whole module); `test`, `it`, `describe` and Deno's `Deno.test` calls (`npx vitest run <file> -t "<name>"`, or `npx jest`, `npx mocha --grep`, `npx playwright test`, `node --test` or `bun test`, whichever `package.json` depends on or runs); pytest functions, `Test*` and `TestCase` classes (`python -m pytest <file>::<name>`) and `if __name__ == "__main__"`; Go `func Test*` (`go test -run '^Name$' ./<dir>`) and `func main`; Java and Kotlin methods marked `@Test`, `@ParameterizedTest` and the like, which the Test Explorer runs with Maven or Gradle, a class with tests, whose button runs them all and shows how they did, and the `main` method of a Java file's first class (`mvn compile exec:java` or `gradle run` in a Maven project, or a Gradle project whose `application` names the class, so the project's classpath is there; else `java <file>`). The Cargo package comes from `cargo metadata`, so the same buttons work in a workspace of many crates. The button shows how the last run of its item ended, a check, a cross or a spinner while it runs, and for Rust the tests a module run named get their own marks; the button of a module or class is as bad as its worst test, and shows a check once each of its tests has passed; the status bar and the Problems panel follow the run as for any task. Right-click a button for Run, Debug (not available yet) and Copy Command, which copies the command line. `editor.run_buttons` turns them off.
- Comment accents tint a comment that starts with a tag, in the color of the tag, in every language that has a grammar and whatever the comment looks like (`//`, `#`, `--`, `/* */` or a documentation comment); the syntax tree says what is a comment, so a tag inside a string is left alone. `!` and `IMPORTANT` are alerts, `?` is a question, `TODO` and `FIXME` are things left to do, `*` is a highlight, `//` (a comment opened a second time, as in `// // old();`) is code commented out and drawn struck through and dimmed, and `NOTE` and `HACK` have colors of their own. A word counts when it is in capitals and ends where the word ends (`TODO:`, `TODO(jean)`, not `TODOS`); a sign counts when a space follows it, so `#!/bin/sh` and `//! docs` are no alerts, and the star that decorates the lines of a `/* */` comment is not a highlight. The colors are those of the theme, so they follow light and dark (`error`, `warning`, `success`, `info`, `accent`, `muted`, `red`, `orange`, `yellow`, `green`, `teal`, `cyan`, `blue`, `violet`, `pink`, or `#rrggbb`) and are moved toward the text color when they would fade into the page. Each tag can be bold, italic, struck through and given a faint background of its color (off unless asked for); `editor.comment_tags` lists them (see below) and `editor.comment_accents` turns the tints off. A line's tints are worked out when the line is shaped, from the comment spans the highlighter found for it, so scrolling and frames add no pass over the text.
- Bookmarks (Ctrl+Alt+K) mark the line of the cursor with a small bookmark in the gutter, between the line numbers and the text, where a breakpoint and a run button, which stand at the left edge, keep their places. Click the bookmark to take it away. Ctrl+Alt+L and Ctrl+Alt+J go to the next and the previous one, from file to file and round the end; Ctrl+Shift+Alt+K names the bookmark (an empty name clears it). A bookmark follows its line as lines are added and removed above it, and a line an edit rewrote is found again by its text; each bookmark keeps the text of its line as saved, so it is taken back to its line when the file is read again after another program changed it, and when Vireo opens the file in a later run. Each folder keeps its bookmarks in `state.json` (500 at most). The Bookmarks view in the sidebar (Go > Bookmarks > Show Bookmarks, or the bookmark icon) lists them by file, with their names or the text of their lines, a button to name or remove each and one to clear a file; Go to Bookmark… in the command palette and the Go > Bookmarks menu is a quick pick of them that shows the line of the highlighted one in the editor behind it, and Clear Bookmarks in File and Clear All Bookmarks clear them.
- Under the bookmarks the Bookmarks view lists what is left to do: the comments of every file of the open folders that start with a tag marked `list` (`TODO` and `FIXME`), by file, each with its tag in the tag's color, what it says and its line, and a quiet count of each tag at the head of the list. A click opens the file at the line. It is found by a search of the folders in the background, using the same index and ignore rules as Search, when the view comes on screen and soon after a file is saved; the button at the head of the view looks again. `editor.todo_tree` turns the list off.
- With the cursor on a word, its other occurrences in view get a soft background; selecting a short piece of text on one line highlights its other occurrences instead. Find matches take over while a search is open.
- Box (column) selection: drag with Alt+Shift held, or with the middle button, to select a rectangle of text, one selection on each line between the two columns; Ctrl+Shift+Alt+Arrow keys grow the box from the keyboard, also past the end of short lines. Columns are measured as drawn, so tabs and wide characters line up. A line that ends inside the box is selected up to its end and one that ends before it is skipped, except when the box is one column wide, which keeps a cursor at the end of every short line. Typing, deleting and pasting then act on every line, and pasting as many lines as there are cursors gives each cursor one line.
- Brackets and quotes close themselves as you type, typing a closer steps over the existing one, a selection is wrapped, and Backspace removes an empty pair. Enter between `{}` opens an indented line; the bracket pair at the cursor is outlined.

- Shift+F10 or the Menu key opens that same menu just below the cursor instead of at the pointer, with its first command selected: Up and Down move, Right opens a submenu and Left or Escape closes it, Enter runs the command and Escape closes the menu and puts the focus back in the text. Editor: Show Context Menu is in the command palette too.
- Formatting (Shift+Alt+F formats the document, Ctrl+K Ctrl+F the lines of the selection or of the cursor, and `format_on_save` and `format_on_paste` do it when you save or paste) is done by Vireo itself for the files that most often have no formatter installed, in Rust, off the window's thread, in a few milliseconds: **XML** (`.xml`, `.csproj` and the other project files, `.xaml`, `.svg`, `.plist`, Android layouts and so on), **JSON and JSON with comments**, **JavaScript, JSX, TypeScript and TSX**, **CSS**, **HTML**, **Markdown**, **YAML** and **TOML**. JavaScript, TypeScript, CSS, HTML and Markdown are formatted by [Biome](https://biomejs.dev)'s formatters, whose output matches Prettier's on 98 to 100 of 100 lines of real code, at four to fourteen times its speed; YAML by `pretty_yaml`, which matches it too, and TOML by `taplo`; XML and JSON are Vireo's own. Everything else goes to the language server. XML keeps comments, CDATA, instructions, the doctype and the text of elements that mix text with elements, or that say `xml:space="preserve"`, exactly as written; puts an element that holds elements on a line each, keeps one blank line between them, leaves a comment on the line it was written on and keeps `<a/>` or `<a />` as it was; and spreads the attributes of a tag too wide for the line one to a line, with the `>` after the last. JSON keeps comments, writes a short array or object on one line when it fits and its author did not open it, fills long lists of numbers along the lines, keeps one blank line between items and takes trailing commas only in files with comments, as `trailing_commas` says. Text that does not parse is never changed: a quiet notice says where the mistake is, and a result whose content is not that of the text, or that does not parse, is dropped. Formatting is a minimal change, made as one undo step, so the cursor, the selections, bookmarks, breakpoints and folds stay where they were, and Format Selection takes the changes of the lines it touches, and those next to them that belong with them. A project's own configuration wins: the nearest `.prettierrc` (JSON, YAML or TOML, with its `overrides`), the `prettier` key of `package.json`, `biome.json` or `biome.jsonc`, or `dprint.json` decides the width, indentation, quotes, semicolons and commas, with that tool's defaults for what it leaves out; `.editorconfig` gives the indentation and `max_line_length`. The `format` settings choose who formats (`formatter`: `auto`, `builtin`, `language_server`, `prettier`, `biome` or `off`, for one language in its `"[language]"` block; `prefer_project_tool` makes `auto` run the `prettier` or `biome` of the project's `node_modules` when it has one) and the style without a project file (`print_width`, `quote_style`, `semicolons`, `trailing_commas`). Programs of a project run only when you ask for them in your own settings, never because a folder says so. `prettier.config.js` and the other configuration files that are programs are not run, so their options are not followed; set `formatter` to `prettier` to have the project's Prettier read them itself.
- Right-click in the text for the commands that act where you clicked: Go to Definition, Find References, Rename Symbol, Quick Fix (those three dimmed until a language server has the file), Format Document and Format Selection (dimmed when nothing can format the file, and the second without a selection), Cut, Copy and Paste, and three submenus. Git stages, reverts and shows the change under the cursor and opens the file's changes or history; Fold folds and unfolds the block at the cursor, or every block; Copy As copies the cursor's `path:line` (such as `src/main.rs:42`), the relative path, or the selection as a Markdown code block with its language. The click moves the cursor there, unless it lands inside the selection, which stays. Menus with submenus open them on hover, Right or Enter and close them on Left or Escape; moving the pointer toward an open submenu across other rows does not close it.
- The title bar carries a menu bar after the logo: File, Edit, Selection, View, Go, Run, Terminal and Help, each with the commands that already exist elsewhere and the keys the keymap gives them (a rebinding shows at once). Click a title to open its menu and move the pointer along the bar to switch menus; Left and Right do the same inside an open menu, Up and Down move, Escape closes. Alt pressed and let go lights the first title with the mnemonic letters underlined (Left and Right move, Down or Enter opens, a letter opens its menu), and Alt+F, Alt+E, Alt+S, Alt+V, Alt+G, Alt+R, Alt+T and Alt+H open a menu at once unless the keys are bound where the focus is (Alt+R stays Use Regular Expression in the find fields). Commands that need a file, a folder, unsaved changes or a running task are dimmed until they apply, and View shows what is on with a checkmark (side bar view, panel, word wrap, minimap, sticky scroll, breadcrumbs, inlay hints), as File does for Auto Save. File lists the recent folders under Open Recent. The empty part of the title bar still moves the window. `window.menu_bar` (Menu Bar on the Window page of the settings editor) is `visible`, `compact` (one button that opens the menus as a cascade) or `hidden` (Alt brings the bar up while it is used). Save All, Toggle Auto Save, Toggle Minimap, Toggle Sticky Scroll, Exit and About Vireo are in the command palette too. The menus are one list in `crates/workspace/src/menus.rs`.
- Expand Selection (Shift+Alt+Right) grows every selection one step along the syntax tree: from a cursor to the word, then to what a string holds, the string, the arguments, the argument list with its parentheses, the call, the statement, the block and the function, until the whole file; inside a code fence of a Markdown file the code grows by its own grammar. Shrink Selection (Shift+Alt+Left) goes back through the selections before each step, for every cursor, and forgets them as soon as the selection is moved or the text changes. Join Lines (Ctrl+J) joins each line, or the lines of a selection, with the next one, leaving a single space; Edit > Lines also has Sort Lines Ascending and Descending (for two or more selected lines) and Trim Trailing Whitespace, and Edit > Transform changes the selection, or the word at the cursor, to uppercase, lowercase or title case. Toggle Block Comment (Shift+Alt+A) wraps the selection, or the line of a cursor, in the block comment of the language, and takes it off again. Toggle Line Comment falls back to the block comment in languages that have no line comment, such as CSS and HTML.
- Next Problem (F8) and Previous Problem (Shift+F8) go through the problems of the file in the editor in the order they stand in the text, select the one they reach and open the popup that tells what is wrong, without taking the focus from the text. After the last problem of a file they open the next file the Problems panel lists, at its first problem, and a toast says when the walk came round to the start (or the end) again.
- Zoom In, Zoom Out and Reset Zoom (Ctrl+=, Ctrl+- and Ctrl+0, in the View menu and the palette) scale the whole window, 10% at a time between 50% and 200%: the text, and the heights and widths of the bars, rows, buttons and panels. The zoom is the `window.zoom` setting, kept for the next time. Holding Ctrl while turning the mouse wheel over an editor zooms only its text, a point for each notch, for as long as the window lives (`editor.mouse_wheel_zoom` set to `false` turns it off); Reset Zoom puts that back too. Back and Forward are on Alt+Left and Alt+Right, and on the mouse's back and forward buttons, since Ctrl+- zooms (macOS keeps Ctrl+- for them, as zooming is on Cmd there). Every view of the editor area is a place to go back to, as in a browser: files, comparisons, the Commits tab, a file that has no name yet, the settings (on the page they showed), the keyboard shortcuts and the welcome page, which Back shows by closing the one tab over it (Forward opens it again). A click further down a file after going back only moves the place, and closing a tab never cuts what lies ahead; opening something else does. Close Folder in the File menu closes every tab, asking about unsaved files, and returns to the welcome page.
- Ctrl+P is one picker for everything you go to. Before you type it lists what you used lately: files, and places you left in a file (`main.rs:42` with the function around the cursor), the most used and latest first, then a few commands. Typing searches every source at once and lists the matches in sections under small headers: Tools (below), Files (fuzzy on the path with the file name counting most, files that are open or used lately ahead), Symbols in the file, Commands with their category at the end of the row and their keys, Branches and, once typing pauses, Workspace symbols from the language servers. A bar under the list names the keys that work for the selected row and counts the results. A section shows its best few hits and a Show all row lists the rest; what answers late comes last, so the list does not move under the selection. Prefixes pick one kind: `>` commands, `@` symbols of the file, `#` symbols of the workspace, `:42` or `:42:7` a line of the file you are editing, `=` the tools alone, and `?` lists them. Ctrl+Shift+O opens the picker with `@` typed, Ctrl+Shift+P with `>`, Ctrl+T with `#` and Ctrl+G with `:`. `@:` lists the symbols of the file grouped by kind (modules, types, functions, fields, constants and variables) under a header for each, and what follows the colon narrows them. While the selection rests on a symbol or a line, the editor behind the picker scrolls to put that line in the middle and tints it, without moving the cursor: Escape puts the scroll back exactly as it was, and Enter keeps the place and moves the cursor there. `main.rs:42` opens a file at a line. Up and Down move through the hits, Tab and Shift+Tab to the first hit of the next or previous section, Enter opens, Ctrl+Enter opens in the editor group beside (making one on the right when there is none) and Escape closes. How often and how lately a file is used, with a weight that halves each week, is kept for each folder in `state.json`.
- The picker is also a Spotlight: what a tool makes of what you type comes first, with the result in the row. `2 + 3 * 4`, `15% of 80`, `sqrt(2) * pi`, `0xff & 0x0f`, `255 in hex`, `5 GiB in MB` and `72 f in c` are worked out by a calculator with a parser of its own (precedence, parentheses, percentages, `^`, functions such as sqrt, sin, log, round, min and max, the constants pi and e, hex, binary and octal numbers and results, bitwise operators, whole numbers of up to 38 digits, and units of length, mass, temperature, data size, time, volume, angle and speed). `uuid` (v4 and v7), `ulid`, `nanoid`, `password 24` (`simple` leaves out the symbols), `pin 6`, `random 1-100`, `roll 2d6`, `flip`, `lorem 3 paragraphs`, `lorem 20 words` and `random color` generate, from the system's secure source of randomness. `base64`, `urlencode`, `json`, `snake`, `camel`, `kebab`, `pascal`, `constant`, `title`, `case`, `md5`, `sha1`, `sha256`, `sha512` and `hash` take the text after them, or the selection of the editor when there is none; `1732450000`, `now`, `now in +05:30` and `2024-11-24 13:46` convert between Unix timestamps and dates; `#ff8800`, `rgb(255, 136, 0)` and `hsl(32, 100%, 50%)` give the other forms of a color with a swatch; `count` counts the selection, `regex \d+` or `/\d+/g` lists its matches, `404` or `http teapot` explains a status code, `chmod 755` a mode, and `jwt` reads the selected token without verifying it. `=` asks for tools alone (typed by itself it lists them, and choosing one types an example), and then a lone number or a value with a unit is expanded too. Enter copies the row and says so in a toast, Alt+Enter types it into the editor in place of the selection, and Ctrl+R draws another of what was generated.
- Every command is in the command palette (Ctrl+Shift+P, which is Ctrl+P with `>` typed), with its shortcut; typed words can come in any order.
- The status bar items are clickable: the cursor position opens Go to Line, and the indentation, line ending and language can be changed from there.
- The editor area splits into groups, each with its own tabs: Ctrl+\ opens a group to the right and Ctrl+K Ctrl+\ one below, showing the active tab in it as well. The two views edit the same document: they share its text, undo history, unsaved state, diagnostics, changes against the last commit, language server, file watching and saving, so an edit in one appears in the other at once and moves the other view's cursors along with the text, while each view keeps its own cursors, selections, scroll, folds and find bar. Closing one view keeps the document open in the other, and Vireo only asks about unsaved changes when the last view closes; Save from either view saves once. Open to the Side in the right-click menu of a tab shows its document in the group beside it, and dragging a tab onto another group or its tab strip with Alt held does the same, leaving the tab where it is (the drop zone then reads Copy Here, Copy to the Right and so on). Both views come back with the session. Opening a file that is open in another group shows that tab where it is. Drag a tab to reorder it, onto another group's tab strip to move it, or onto the edge of a group to split there. While you drag, the tab stays in its strip dimmed and a lifted copy of it follows the pointer; a bar with rounded ends marks the gap it would land in, chosen by the middle of each tab, and the strip scrolls when the pointer nears its ends. Over a group's body, the part a drop would fill lights up with a label (Split Right, Split Down, Move Here, Open Here), and dropping a tab where it already is does nothing. Escape calls a drag off. Drag a file from the file tree, or from the file manager, onto a group to open it there. The dragged divider between groups resizes them within a minimum size, and a double click gives its neighbors equal room. The focused group has a line along its tab strip and takes opened files, definitions and the Markdown preview; Close Editor Group and Join All Editor Groups are in the command palette, and a group closes by itself with its last tab. The groups, their sizes, tabs and focus are restored with the session.
- Right-click a tab to close others, close saved tabs, show it in the group beside it (Open to the Side) or in a new group on any side (the Split submenu), copy its path or reveal it in the file manager; Markdown tabs also offer the preview, which has a button in the tab bar.
- Tabs of a strip can be put in named, colored tab groups, as in a browser. Right-click a tab and choose Add Tab to New Group, or, once groups exist, the Add to Group submenu, which lists New Group and the groups to join, and Remove from Group to leave; Ctrl+click picks several tabs, which the menu then groups together. A group shows a colored label before its tabs and a line under them; click the label to collapse its tabs into the label, with a count, or to expand them again, and double-click it, or choose Rename Group, to type a name (Enter keeps it, Escape discards it). Right-click the label for the group's panel: the name to type (selected as the panel opens; Enter keeps it and Escape puts it back), the eight colors, which read in both themes, and a grid of twenty icons for code work, drawn in the label before the name, or alone while the group has none. Colors and icons apply at once and the panel stays open; Tab moves between the name, the colors, the icons and the commands, and the arrow keys move within them. The commands are New Tab in Group (asks for a file as Go to File does and adds its tab to the group), Split Group to the Side (moves the group's tabs into a new editor group beside it), Save Group (keeps the group's name, color, icon and files in the folder's remembered state), Lock Group (Close Others, Close Saved, Close All and the other bulk commands leave a locked group's tabs open, and a small lock shows in its label), Collapse or Expand Group, Close Group (asking about unsaved changes) and, below a line, Undo Last Group Change (takes back the last rename, recoloring, icon change, ungrouping or closing, which opens its files again) and Ungroup Tabs. Tabs: Reopen Saved Group… in the command palette, and Reopen Saved Group… in the right-click menu of a tab, list the groups saved in the folder and open one with its tabs grouped as before. Drag the label to move the whole group; dropping a tab between a group's tabs puts it in the group, and dropping it outside takes it out. A tab moved to another strip leaves its group. Tabs: Add to New Group, Tabs: Remove from Group and Tabs: Collapse/Expand Group are in the command palette. Groups, their names, colors, icons, locks and collapsed state are restored with the session.
- Closing a tab keeps it in a list of the last 50 closing steps, and Ctrl+Shift+T (Tabs: Reopen Closed Tab in the command palette, and in the right-click menu of a tab) opens the latest again in the editor group it was in, or in the focused one when that group is gone, at the place it had among the tabs and back in its tab group; a tab group that was closed with its last tab is made again with its name, color and icon. Where the cursors were and how far the file was scrolled come back with it. Tabs closed together (Close Others, Close to the Right, Close Saved, Close All, Close Group, closing a tab group) are one step and come back together, in their order. A file that was deleted is passed over to the step before it, one that is open already is brought forward, and a toast says so when nothing is left. Tabs: Show Recently Closed… (Recently Closed… in the right-click menu of a tab) lists the steps, the latest first, with the icons of their files and their folders, and opens the one chosen whatever came after it. Documents that were never saved are not kept: closing them asked to save or discard.
- Tabs are small pills on a calm strip by default, each with a small icon for its kind of file, its name and a slot at its end that shows a dot while the file has unsaved changes and turns into a close button under the pointer. Idle tabs are plain muted text that lifts when hovered; the selected one is a raised pill with a soft edge that takes a thin accent ring while its editor group is the focused one. Tabs picked together with Ctrl+click are tinted. A strip with more tabs than fit scrolls sideways and fades at the edge that has tabs behind it; the selected tab scrolls into view. A tab group is a tinted capsule around its tabs, led by a label with the group's name (a dot while it has none); collapsed, only the label shows, with a count. The bar showing where a drop lands is a slim line in the accent color between tabs, in the group's color where the drop would join a group. Double-clicking the empty part of the strip after the last tab opens a new Untitled file in the group. `workbench.tab_style` (or the Workbench page of the settings editor) can be set to `compact` for a low strip of flat tabs where the selected one takes the color of the editor below it and the focused group marks it with a short accent cap, where a tab group is a colored label and a line under its tabs, or to `classic` for flat tabs with separators and a line along the focused strip; it applies at once.
- The views of the sidebar (Explorer, Search, Source Control, Testing, Run and Debug, Bookmarks) are switched from a slim rail of plain icons down the left edge of the window, with the settings gear at its foot. The view showing wears the foreground color and a short accent mark on the window's edge; press its icon again to close the sidebar, or press another to switch. The sidebar's header is then one row, level with the tab bar: the view's name and its tools, which thin out into a "…" menu as the sidebar narrows. With `workbench.view_rail` set to `false` (or View Rail on the Workbench page of the settings editor) the rail is gone: the header keeps the view's name and tools, and a slim row under it carries the five icons and the settings gear. Long lists in the sidebar and the panels show a slim scrollbar while the pointer is over them or they scroll; `workbench.scrollbars` set to `"always"` keeps them in view.
- `workbench.tab_position` set to `side` (or Tab Position on the Workbench page of the settings editor) draws the tabs of every editor group as a list down its left side instead of a strip along its top, and applies at once. The list is 200 pixels wide by default; drag its right edge to resize it, double-click the edge to bring the width back, and the width is remembered with the window layout. A header shows how many tabs the group has, with the group's buttons (Open Changes, Preview, Split Editor). Each tab is a row with its file icon, name and, when two files share a name, the folder; a dot shows while the file has unsaved changes and turns into a close button under the pointer (a middle click closes it too). The selected row is raised, with a short bar at its left that is accent-colored while its group has the focus, and rows picked with Ctrl+click are tinted. A tab group is a header row with a chevron, its colored label and name, and its tabs follow, indented under a line in the group's color; click the header to collapse them, and right-click it for the group's panel, as on the strip. Drag a row to reorder it, onto a tab group's rows to join it, onto another group's list to move it; a line in the accent color (or the group's) shows where the drop lands, and the list scrolls when the pointer nears its top or bottom while you drag. A list with more tabs than fit scrolls, with a slim scrollbar that appears while you scroll and a soft fade over the top or bottom edge that has tabs out of view behind it, and the selected tab scrolls into view. The right-click menu is the strip's.
- The values in `.env` files (`.env`, `.env.local`, `.env.example` and the like) are drawn as bullets, one for each character, while the keys stay readable. Only the drawing changes: the text, copying, searching and saving see the real values. A value shows while a cursor is in it, so it can be edited, and hides again when the cursor leaves; of a value over several lines, such as a private key, only the lines with a cursor show. Quotes, `export` and commented-out assignments are understood. A pill at the right end of the breadcrumbs row (or over the top right of the text when breadcrumbs are off) reads Show values or Hide values and switches every `.env` file at once; "View: Toggle Hidden .env Values" in the command palette does the same. The choice is kept in `files.env_censor` (Hide .env Values on the Files page of the settings editor), which defaults to `true`.
- Files wear an icon for their kind wherever they are listed: the file tree, the tabs (of every style), the Ctrl+P picker, search results, the changes list, the Problems panel, the Test Explorer, the breadcrumbs, the recent folders of the welcome page and the preview that follows a dragged tab. Which icon a name gets is the choice of the icon theme (see Icon themes): the bundled Vireo draws one family of line glyphs in a muted hue per language or kind of file, and gives common folders such as `src`, `tests`, `docs`, `.github`, `node_modules`, `target` and `dist` icons of their own, open or closed. The hues come from the color theme (see Themes) and read in both Vireo Dark and Vireo Light. `workbench.file_icons` set to `false` (or the Workbench page of the settings editor) brings back the generic file and folder icons; it applies at once.
- The Markdown preview scrolls with the editor in both directions, and the divider between them can be dragged, and a double click on it restores an even split. Images next to the document (relative paths, absolute paths and `file:` addresses) are drawn when they are alone in their paragraph; web images show their description. Select its text and copy it with Ctrl+C; links open web pages as `workbench.open_links` says (see Browser), local files in a tab and `#anchors` at their heading.
- The browser is a tab (File > New Browser Tab, or Browser: New Tab in the command palette; Browser: Open Active File in Browser shows the page you are editing). It shows pages with Microsoft Edge WebView2, which comes with Windows 11, in a window that follows the tab's layout, so menus, toasts and the command palette that open over it are drawn over the page. A slim bar holds Back, Forward, Reload (Stop while loading, with a thin line moving along the bar), the address, Responsive Design Mode, Developer Tools (F12) and Open in System Browser; Ctrl+L, Ctrl+W, Ctrl+P and the other keys of Vireo work while the page has the keyboard. Typed text is an address when it looks like one (`localhost:5173` is opened over `http`, a name with a dot over `https`) and a search otherwise. The tab shows the page's title and icon, or a spinner while it loads. Responsive Design Mode (Ctrl+Shift+M) shows the page in a frame of a phone, tablet or laptop preset or of a size you type, turns it (the rotate button), and shrinks it to fit the space or shows it at 100%; the page sees that width, a touch screen and a mobile user agent for the phones, and loads again when the device changes what it learns on a load. Drag the grips on the right edge, the bottom edge and the corner of the frame to resize it as in a browser's device mode (the right edge follows the pointer, since the frame is centered; a width near a breakpoint sticks to it), with the width and height in CSS pixels read out in the bar as you drag and editable in its two boxes; the page lays out again as you go, a few dozen times a second. A ruler over the frame marks 320, 375, 768, 1024, 1280 and 1440, and a click on one sets the frame's width. The DPR picker sets the density the page sees (Auto, 1, 1.5, 2, 2.625 or 3), and Save This Size as a Device… in the device picker names the frame's size, density and touch and keeps it in the `workbench.browser_devices` list of the settings file, which the picker lists under Saved and Remove a Saved Device takes off again. A new tab offers the servers listening on this computer (those a terminal printed, and the usual ports such as 3000, 5173 and 8000) and the pages visited lately, which are kept in the `webview` folder of the configuration folder. When a dialog opens over the page, it is dimmed with the rest of the window rather than hidden. When the tab is narrow the Developer Tools and Responsive buttons move into the menu at the end of the bar. The menu at the end of the bar switches Reload on Changes, which reloads the page when a file of the folder changes (`workbench.browser_live_reload` is its default). When a terminal prints the address of a server on this computer, as Vite, Next.js or `python -m http.server` do, a toast offers to open it (`workbench.detect_dev_servers`). A link clicked in the Markdown preview, a hover, the terminal, the editor or a notice goes through one rule: `workbench.open_links` is `ask` (a small question with Open in Vireo, Open in System Browser and Remember my choice), `vireo` or `system`, and `workbench.open_local_links` gives links to this computer (`localhost`, `127.0.0.1`, local HTML files) a rule of their own, `same` by default. Links that are not web pages, such as `mailto:`, always go to the system. Pages keep their cookies and storage in the `webview` folder of the configuration folder, apart from any other browser, and get no access to Vireo: no objects or messages, no camera, microphone or location, no files dropped on them, and no programs started by them; popups open as tabs.
- The HTTP client, Chirp, comes in two forms that share one engine. A `.http` or `.rest` file is a list of requests in the format of the JetBrains HTTP Client and the VS Code REST Client: requests are separated by `###` lines (the text after it names the request), each is a method and an address (`GET {{host}}/users`, or just the address), headers, a blank line and a body; `# @name login`, `# @no-redirect`, `# @no-cookie-jar` and `# @timeout 5s` above a request tell the engine more; `@host = https://api.test` declares a variable, `{{host}}` uses one, and `{{login.response.body.$.token}}` or `{{login.response.headers.X-Id}}` read the answer of a request that was named; `{{$uuid}}`, `{{$timestamp}}` (`{{$timestamp -1 d}}`), `{{$randomInt 1 100}}`, `{{$datetime iso8601}}`, `{{$processEnv NAME}}` and the `{{$random.alphabetic(8)}}` family make values when the request is sent; `< ./body.json` sends a file as the body, or as a part of a multipart one (`<@ ./file` fills its variables in first); `Authorization: Basic user:password` is encoded for you; response handlers (`> {% %}`) are skipped. Environments come from `http-client.env.json` (`$shared` is in every one) and `http-client.private.env.json`, found beside the file or in a folder above it, or in `.vireo/requests`. The file is colored, its JSON bodies as JSON, and each request has a send button in the gutter (a paper plane, going green or red with the last answer; its menu has Copy as cURL); Ctrl+Alt+R sends the request the cursor is in. The Request tab (File > New Request Tab, or Request: New Request in the palette) composes a request with a method menu, an address (a `curl` command pasted into it is read as a request), Params (written into the address), Headers, Body (JSON, text, XML, form, multipart with `@path` for files, or a file), Auth (bearer, basic, API key) and Environment; Ctrl+Enter sends it, Escape cancels, and the menu at the end of the bar copies the request as cURL, reads one from the clipboard, saves it to a collection and sets how redirects, certificates and cookies are handled (cookies live for the window's session, which Clear Cookies ends). The list at the left holds the history, the newest first and without repeats (200 are kept, as written, so a `{{token}}` is not stored as its value), and the collections: each is a `.http` file of `.vireo/requests` that you can edit, review and commit; saving a request again writes to the same entry. The answer shows the status, the time, the size and the type, then the body (JSON, XML and HTML laid out by the built-in formatters and colored in an editor view that folds and finds; Raw shows what came; a picture is shown as one), the headers with the redirects that were followed, and the cookies; a body over 2 MB is shown as it came, one over 8 MB is only offered for saving, and one over 64 MB is cut; a stream of server-sent events is listed as it arrives and Cancel ends it. Requests go through the proxy of the environment (`HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY`), over TLS with the root certificates that come with Vireo, and nothing is ever sent but by a click or a key.
- Several windows run in one Vireo, each with its own folder, tabs, terminal and layout. File > New Window (Ctrl+Shift+N) opens an empty one with the welcome page, File > Close Window (Ctrl+Shift+W) closes the one you are in (with the usual question about unsaved files; closing the last window quits), File > Switch Window… lists the windows by folder, the one used last first, and File > Exit closes them all. Opening a folder (File > Open Folder…, a recent folder, a folder dropped on the window) follows `window.open_folders_in_new_window` (Open Folders in New Window): `default` reuses a window that has nothing open and otherwise opens a new one, `on` always opens a new window, `off` replaces the folder of the window you are in; File > Open Folder in New Window… always opens a new one, and a folder that another window already has is brought forward instead of opened twice. Launching `vireo <folder>` while Vireo is running hands the folder to the running instance over a named pipe (a Unix socket outside Windows) named after the profile, so a profile set by `VIREO_CONFIG_DIR` never talks to another; it opens in a window of its own, or brings forward the window that has it, and `--new-instance` starts a separate Vireo instead. Settings, themes, key bindings and the recent folders are shared, and a change in one window shows in the others. With `window.restore_session` on, a start without arguments reopens every window of the last run with its folder, files, splits and layout.
- Each window can wear an accent color that tells it from the others at a glance: a border around the whole window, a small dot beside the folder's name in the title bar and the mark of the view showing in the rail. On Windows 11 the border is the system's own, one pixel wide at every scale, outside of the content, dimmer while the window is not the active one and gone while it fills the screen; elsewhere it is drawn just inside the window. With `workbench.accent_intensity` set to `"bold"` the border is two pixels thick, and a maximized window keeps a line of that thickness along its top. The color is `workbench.accent_color` in the folder's own `.vireo/settings.json`, so it goes with the folder, comes back the next time the folder is opened and is shared with whoever else opens it. Click the dot to choose it: a menu opens under it with ten colors of one saturation, which sit together on dark and light themes alike, a field for a hex code such as `#5b8def` that previews the color on the window as it is typed, Match repository, which writes `auto` to derive the color from the repository's remote (every clone of it wears the same one) or else the folder's name, and No accent, which takes the setting out of the file. A window without a color shows a faint ring with a plus where the dot would be, only while the pointer is on the folder's name. The same choices are in Window Accent: Choose Color… (Preferences > Window Accent…), which previews each color on the window as it is highlighted, and in Window Accent: Random Color, Window Accent: Match Repository or Folder Name and Window Accent: Reset. Whatever the color, it is tuned to the theme it is drawn on, keeping its hue. The dot also marks the folder in the recent list of the welcome page and the window in File > Switch Window…. A `workbench.accent_color` in the user's `settings.json` is what a folder that says nothing of it wears.
- If Vireo crashes, the message and backtrace are saved to `crash.log` in the configuration directory.
- Setting `VIREO_CONFIG_DIR` to an absolute path makes Vireo keep its settings, themes, key bindings and session there instead, which gives a separate profile, for example for a development build.
- Right-click the file tree to create, rename and delete files and folders, which are edited in place. Copy copies the path, the relative path or the name of an item, and, on a file, Open With opens it in the text editor, in the Markdown preview (Markdown files) or in the system's default application.
- The welcome page, shown while nothing is open, has cards for Open Folder, Clone Repository, New File and Connect to Host, links to Open File, Go to File and the command palette, and a tip that changes every twelve seconds (the arrows beside it leaf through them). Below them are the recent folders, each with the branch it is on when it is a git repository, a shortened path (`~` for the home folder) and how long ago it was opened. Hover a folder for a pin, which keeps it at the top whatever its age, and a button that takes it off the list; or walk the list with Up and Down, then Enter opens, P pins and Delete removes. The page reads the list in the background and keeps to one column in a narrow window. Double-clicking an empty part of the page (or of an empty editor group) opens a new Untitled file.
- The first time Vireo runs with a configuration folder that has no settings, theme or recent folders yet, a short setup card appears over the window: the first step shows each installed theme, picked with a click and applied at once, and the second switches Format on Save, Auto Save, Minimap, File Icons and Sticky Scroll and puts the tabs along the top or down the side. Choices are written to the settings file as they are made; Skip, Escape or Get Started ends it for good. Help > Welcome & Setup, or Help: Show Welcome / Onboarding in the command palette, brings it back.

## Terminal and git

Ctrl+` opens a terminal below the editor, in the open folder. On Windows it starts PowerShell 7 when installed, then Windows PowerShell, through the system pseudo console. Shell line-editing keys such as Ctrl+W, Ctrl+P or Ctrl+K go to the shell while it has focus; Ctrl+Shift+C and Ctrl+V copy and paste, and Ctrl+C copies when text is selected. Ctrl+Shift+` or the + button starts another shell; each shell has a tab in the panel header (middle-click closes it), and the last one closed hides the panel.

Drag the top edge of the panel up or down to resize it, to at least 100 px and leaving 120 px for the editor; a double click on the edge restores the default height. The edge of the sidebar works the same way, and a double click resets its width. Both show an accent line under the pointer, and the editor follows as you drag.

The maximize button in the panel header, or View: Toggle Maximized Panel in the command palette, makes the panel fill the window below the title bar and hides the editor; the same button restores the size it had. A maximized panel also gives way whenever an editor comes into view: opening or switching to a file or tab, Go to Line, Go to Symbol, a click on a problem or a link in the terminal. Dragging its edge or closing it brings the editor back too. The window remembers whether the panel was maximized, and starts with the focus in it.

Ctrl+` and Ctrl+Shift+M show their view of the panel and move the focus into it; pressed again while the focus is inside, they hide the panel, and while the panel is open but the focus is elsewhere they only move the focus. F6 and Shift+F6 move the focus between the sidebar, the editor and the panel, skipping what is hidden. The command palette also has View: Focus Active Editor, View: Focus Terminal and View: Focus Problems, which have no default keys; Ctrl+Shift+E focuses the file tree.

Ctrl+F searches the terminal's output, scrollback included: a bar over the top right corner has match case, whole word and regular expression switches (Alt+C, Alt+W, Alt+R) and shows "3 of 12". Matches are highlighted and the current one is outlined and scrolled into view; Enter and Shift+Enter, or F3 and Shift+F3, step through them, and Escape closes the bar. While it is open it follows new output.

Hold Ctrl (Cmd on macOS) over a web address or a file path in the output to underline it, and click to open it: addresses in the browser, files in the editor at the line and column the output names. Paths are found as `src/main.rs:12:5`, `C:\proj\a.cs(12,5)` and `File "a.py", line 12`, absolute or relative to the folder the terminal started in, and only files that exist are linked. Paths containing spaces and links wrapped over two lines are not found.

Right-click in the terminal for Copy, Paste, Select All, Clear (empties the scrollback and the screen above the prompt), Find and Kill Terminal. Select All is Ctrl+Shift+A.

In a git repository the file tree colors files by state (modified, added, untracked, deleted, conflicted) with the usual letters, the status bar shows the branch with the commits to pull (down arrow) and push (up arrow) and a sync button, and the editor gutter marks lines added, changed or removed since the last commit.

Git: Clone Repository… (also on the welcome page and in the File menu) asks for an address, then for the folder to clone into, which gets a folder of its own named after the repository. The clone runs in the background with the progress git reports in the status bar and on the welcome page, where a button stops it and removes what it had started; when it ends the folder opens. Credentials come from the credential helper or the SSH agent, as for fetch and pull.

Source Control (Ctrl+Shift+G) lists merge changes, staged changes, unstaged changes and stashes. Hover a file to open, stage, unstage or discard it, or use the buttons on a section header for every file at once. Type a message and press Ctrl+Enter or the Commit button; with nothing staged, every change is committed. Amend loads the last commit message to edit. The arrow beside the Commit button offers Commit & Push and Commit & Sync, which push, or pull and then push, once the commit is made. The panel's top row shows the branch, with the commits to pull and push and the sync button. Commits run through the installed `git`, so hooks, signing and your git configuration apply.

Stashes sit at the bottom of Source Control, in a collapsible section that counts them. Opened, it shows a field for the message of a new stash (optional; Enter stashes), with a menu beside its button to include untracked files, keep what is staged in the index as well, or take only the staged changes. Each stash is listed with its message (or the last commit's subject when it has none), the branch it was made on and its age. Click one to open it into the files it changed, and click a file to see what the stash changed in it, side by side, against the commit it was made on; a new file the stash took shows as all added. Hover a row for Apply (keeps the stash), Pop (applies it and drops it), Create Branch from Stash… and Drop…, which asks first; the right-click menu has the same and Show Changes. Everything is also in the palette: Git: Stash…, Git: Stash (Include Untracked)…, Git: Stash (Keep Index)…, Git: Stash Staged…, Git: Apply Stash…, Git: Pop Stash…, Git: Drop Stash…, Git: Show Stash Changes… and Git: Create Branch from Stash…, which ask for a message or pick the stash from a list. They run in the background, one git operation at a time, and report in a notification. A stash that conflicts with your changes when applied or popped is kept, and the notification names the files in conflict, which then appear under Merge Changes; changes that would be overwritten stop the operation instead and git's own message is shown. Stashes are found by their commit, not their position, so one made or dropped by another program meanwhile cannot make Vireo act on the wrong one.

Files git calls conflicted are listed under Merge Changes, with a conflict icon and the number of conflicts the saved file still holds. Click one to open it: the current side (what you had checked out) is tinted green and the incoming side blue, with a muted tint for the common ancestor of a diff3 conflict, the marker lines a little stronger, an edge along each side, and a green and blue mark for each conflict on the scrollbar. After the `<<<<<<<` line, links read Accept Current, Accept Incoming, Accept Both and Compare; the first three replace the whole conflict with what they say as one edit that Undo takes back, and Compare opens the two sides side by side. While a file has conflicts, F7 and Shift+F7 go to the next and previous one (wrapping around) and Ctrl+K Ctrl+Alt+C, I and B accept the current, incoming or both sides of the one at the cursor; add Shift for every conflict (C and I only). The keys apply only while there are conflicts, and F7 is free the rest of the time. The right-click menu offers Accept Current Change, Accept Incoming Change, Accept Both Changes and Compare the Sides when the cursor is inside a conflict. The palette has Merge: Go to Next Conflict and Go to Previous Conflict (wrapping around), Accept Current Change, Accept Incoming Change and Accept Both Changes (for the conflict the cursor is in), Accept All Current Changes, Accept All Incoming Changes (one undo step for the whole file) and Compare the Sides of the Conflict. Markers count only at the start of a line, as git writes them; a `<<<<<<<` inside a string or an indented line is left alone. A file is only read for conflicts when it contains `<<<<<<<` and is under 8 MB, when it is opened or changed on disk, and while it has conflicts an edit is only read again if it could have touched a marker line, so typing in a file without markers never costs a scan. Once a file is saved with no conflict left, its Mark as Resolved button (and the header's, for every file that is ready) stages it; until then its tip says how many conflicts are left.

Click a changed file, or the compare button in the tab bar (Git: Open Changes), to see it side by side with the last commit, or for unstaged changes with what is staged. Unchanged stretches are folded (click to show them), the differing part of a changed line is highlighted, and F7 / Shift+F7 move to the next and previous change. The working tree side follows your typing; Escape, or a double-click on a line, goes back to the editor there.

Click the branch in the status bar, or run Git: Checkout to…, to switch branches. The list starts with Create new branch… and Create new branch from…, then the local branches (the current one first) and the remote ones such as `origin/feature`, each with its last commit's subject and age; choosing a remote branch creates a local one that tracks it. A switch that would overwrite local changes stops, and the notification shows git's own message.

Git: Fetch, Git: Pull, Git: Push, Git: Sync (pull, then push) and Git: Publish Branch run in the background, one at a time, while the sync button in the status bar and in Source Control turns; hover it to see what a sync would pull and push. Pushing or syncing a branch that has no upstream asks to publish it (`git push -u origin <branch>`). A pull of diverged branches merges, unless git is told otherwise with `pull.rebase`; one that stops on conflicts leaves them in Source Control. Git runs without a terminal, so credentials come from your credential helper (Git Credential Manager on Windows) or your SSH agent, and a remote that refuses them shows an "Authentication failed" notification instead of waiting for a prompt. While the folder has a remote, Vireo also fetches it every three minutes, quietly; `git.autofetch` turns that off.

Git: View File History, or View File History in the right-click menu of a tab or of a file in the tree, lists the commits that changed the file, following renames, with their short id, author and age. Choosing one opens that commit's change to the file in the side-by-side view, the commit's parent against the commit.

Git: Show Commit Graph, or the graph button in the top row of Source Control, opens a Commits tab with the whole history of the folder's repository as a graph. Each row has the lanes (coloured lines that curve where branches fork and merge, a dot for a commit, a ring for a merge, a halo for the commit `HEAD` is on), the branches, remote branches and tags at the commit as small badges (the checked out branch filled), the message, the author, the age and the short id in the code font; the columns line up and never overlap, and a long message is cut off with an ellipsis and carries a tooltip with all of it. The history is read a page of 500 commits at a time as you scroll, from one `git log` that stays open meanwhile, and each page is laid out in lanes in the background, so a history of a hundred thousand commits opens in about 0.6 seconds (0.16 with a commit-graph file, `git commit-graph write --reachable`) and scrolling never waits for git. The field at the top filters by message, author, branch or tag name, or the start of an id, once you pause typing; the buttons beside it show every branch or only the current one, and the filtered list has no lanes, since the commits in it are not next to each other. The tab reads the history again when a branch, tag or `HEAD` moves, whether you did it or another program, keeping the selected commit. Up, Down, PageUp, PageDown, Home and End move the selection, Ctrl+F goes to the filter and Ctrl+C copies the hash.

Selecting a commit opens its details under the list: the whole message, the branches and tags, the author and, when they differ, the committer, each with the date and how long ago, the full hash (click to copy) and the parents, which jump to them in the list. The changed files are listed beside it with their icon, folder and a letter for what happened to them (A, M, D, R); click one to see the change side by side, the commit's parent against the commit. The Commit and Working tree buttons over the files switch to what has changed since the commit, which Compare with Working Tree in the menu does too; the files then open as the commit against the working tree. A file the commit deleted, or the working tree no longer has, cannot be opened. Escape closes the details. A merge shows what it changed against its first parent.

The right-click menu of a commit has Copy Hash and Copy Message; Checkout (Detached)…, which asks first; Create Branch Here… and Create Tag Here…, which ask for a name; Cherry-pick and Revert, which make a new commit on the current branch (for a merge, against its first parent) and, when they conflict, stop with the files named under Merge Changes in Source Control, to resolve and commit; Reset Current Branch to Here with a Soft (keep the changes staged), Mixed (keep them unstaged) and Hard (asks first; discards every change not committed) choice; and Compare with Working Tree. They run in the background, one git operation at a time, and report in a notification.

Click a bar in the editor gutter (a red mark is a removal) to open a peek under that change: the committed lines tinted red above the current lines tinted green, with buttons to stage the change, revert it, move to the previous or next change, and close the peek; Escape closes it too, and clicking the bar again does the same. The bars widen and brighten under the pointer. Stage puts only that change in the index, whatever else in the file is staged or not, and works from the unsaved text; Revert puts the committed lines back in the editor as one undo step, without writing the file. The same commands are in the palette as Git: Show Hunk, Git: Stage Hunk, Git: Stage Selected Ranges (every change the selections touch) and Git: Revert Hunk, and Alt+F5 and Shift+Alt+F5 (Go to Next Change, Go to Previous Change) walk through the changes of the file, wrapping around. The peek covers the lines below the change rather than moving them.

Once the cursor has rested on a line for half a second, who last changed it shows after the line in muted text: the author ("You" for yours), how long ago and the commit's subject, or "You, now • Uncommitted changes" for lines not committed. Rest the pointer on that text to open a card with the whole message, the date, the short hash with a button that copies the full one, and Open Changes, which shows what that commit changed in the file, as File History does. The card stays while the pointer travels from the text into it, like the hover popup; its text can be selected and copied, and a click in it keeps it open until Escape, typing, scrolling or a click elsewhere. Blame is read in the background for the file as it is in the editor, so unsaved lines count as uncommitted, and read again when the file is saved or `HEAD` moves; edits made in between move it along. Files over 1 MB and files git does not know are not blamed. `git.inline_blame` turns it off.

## Local history

A safety net that works without git. Before a save replaces a file on disk, before a change made by another program replaces the text of an open file, before Discard in Source Control throws changes away, and before a restore replaces the text, Vireo keeps a copy of what is about to go, under `history` in the configuration directory, one folder per file. A copy equal to the last one kept is skipped. Copies are stored in the background, so typing and saving never wait for them. Files over 1 MB are not copied, each file keeps its latest 50 copies, and copies older than 30 days are removed; `local_history` in the settings changes all of that, or turns the history off. Files on remote hosts are copied too, here, under the name of the host and the file's path there: before a save, the file as the host has it is read and kept.

Saving never silently replaces what another program wrote. A file that a checkout, a `git stash pop` or another editor changed on disk since Vireo read or wrote it, and that has unsaved edits, is not saved: a notification says so and offers Overwrite (the file as it is goes to the local history first), Compare (the file on disk against the text in the editor) and Revert to Disk (your text goes to the local history). Touching a file or writing the same text over it is no change. The check also holds for files on remote hosts, compared by the modification time and size the host reports, for a file opened at a path that did not exist yet, if one appears there meanwhile, and after the file was renamed in the explorer. Auto save never asks: it leaves such a file unsaved and says so once, with the same choices. Save All asks once for every file that was changed, with Overwrite All, Skip Those and One by One.

File: Show Local History, or Show Local History in the right-click menu of a tab, lists the copies of the active file, the latest first: how long ago, why it was kept (saved, reloaded, reverted or restored), how many lines the text in the editor has that the copy lacks (`+`) and the other way round (`−`), and its size. Typing narrows the list, also by reason. Choosing a copy, or its Compare button, opens it in the side-by-side view against the text in the editor, which follows your edits; the button in the view's header restores it. The other buttons of a row, shown while the pointer is on it, restore that copy and delete it. Restoring replaces the text of the editor as one edit, so Undo brings the text back, and keeps that text as a copy first.

## Tasks

Tasks run a build, a test or a script with one key and keep its output in the terminal panel, where the errors it prints become problems. Tasks: Run Task… in the command palette lists the tasks of the open folder with their command lines, the ones run lately first, in this run or an earlier one of the same folder, and the rest grouped by where they were found. Ctrl+Shift+B (Tasks: Run Build Task) runs the default build task and Tasks: Run Test Task the default test task; when the folder has none, or more than one, they ask which. Tasks only run in local folders.

Tasks are found without any setup in the folder itself, read in the background the first time they are asked for and again after a manifest is saved:

- **Cargo**: `cargo build`, `check`, `clippy` and `test`, and a `run` for each binary the packages have, from `cargo metadata` (named `run <binary>` when there are several, and run with `-p` for packages of a workspace). `build` and `test` are the defaults.
- **package.json**: each script, run as `npm run <script>`; `pnpm` or `yarn` replace `npm` when `packageManager` names them or their lock file is there. The scripts called `build` and `test` are the defaults, and ones starting with `test:`, `test-` or `test_` belong to the test group.
- **Makefile** and **justfile**: each target or recipe, run as `make <target>` or `just <recipe>`. Patterns, special targets, private recipes and recipes with required parameters are left out. `build` and `test` are the defaults, with `all` and `check` standing in when there are none.
- **`.vireo/tasks.json`**: the project's own tasks, described below. Tasks: Configure Tasks creates the file with a starting point and opens it.

`tasks.auto_detect` set to `false` leaves only `.vireo/tasks.json`. Only the folder's own manifests are read, not those of subfolders (Cargo workspaces are the exception, through `cargo metadata`).

Each task runs in a terminal tab of its own, named after the task, in the user's shell (`terminal.shell`) with the command line quoted for it. A task run again reuses its tab, after ending the run that is still going; by default the earlier output stays above the new one in the scrollback, and `tasks.clear_terminal` set to `true` empties the tab first. Enter in a finished task's tab, or its restart button, runs it again. Tasks: Terminate Task ends the task that is running (it asks which when several are), and Tasks: Restart Running Task runs it again. While a task runs the status bar shows a spinner and its name; afterwards it shows a check or a cross, the name and how long it took, with the exit code in the tooltip. Click it to bring its terminal forward (Tasks: Show Task Terminal).

The output is read as it streams, once the shell finishes a line, with escape sequences gone and lines the terminal wrapped joined. What a task reports goes into the Problems panel under the tool's name, such as `cargo`, and underlines the text in the editors with the message on hover. A new run replaces what the task reported before, and nothing a task reports touches what language servers report, or the other way round. The problems of tasks count in the status bar with the others, and they are placed on the file as it is now on disk, so a file edited since the task ran may show them a little off. The matchers are:

| Matcher | Reads |
| --- | --- |
| `rustc`, `cargo` | `error[E0308]: …` with its `-->` place, warnings, notes (with their own places), clippy's lint names, the length of the marked span, and test panics |
| `tsc` | `file(12,5): error TS2322: …` and the pretty form `file:12:5 - error TS…`, with the indented explanation |
| `eslint` | the stylish format (a file name, then indented `3:7  error  message  rule` lines) and the unix format |
| `gcc`, `clang` | `file:line:column: error: …`, warnings with their `[-W…]` flag, notes |
| `python` | a traceback or syntax error, put at its last frame |
| `generic` | any `path:line:column: message`, or `path:line: message`, where the message may begin with `error:` or `warning:` |
| `auto` | all of the above together, the first to know a line winning |
| `none` | nothing |

Detected tasks use `cargo` for Cargo and `auto` for the others.

`.vireo/tasks.json` holds the project's own tasks. Comments and trailing commas are allowed, and a task with a mistake is left out with a notification that says why, without affecting the others:

```json
{
  "tasks": [
    {
      "name": "Serve docs",
      "command": "mdbook",
      "args": ["serve", "--port", "3001"],
      "cwd": "docs",
      "env": { "RUST_LOG": "debug" },
      "group": "build",
      "default": true,
      "problem_matcher": "auto"
    }
  ]
}
```

`name` (different for each task) and `command` are required. `command` is a program or a whole command line the shell runs as written (a program given as the path of an existing file with spaces, such as `C:\Program Files\tool.exe`, is quoted for the shell for you, also at the start of a longer line; anything else has to be quoted for the shell yourself), and each of `args` is added as one word, quoted for the shell. `cwd` is relative to the project's folder, which is also the default, and `env` adds environment variables. `group` is `build` or `test`, and `default` set to `true` makes the task the one Ctrl+Shift+B, or Tasks: Run Test Task, runs without asking. `problem_matcher` is one of the names above and is `auto` when left out. `${workspaceFolder}` stands for the project's folder in `command`, `args`, `cwd` and `env`. In the list the tasks of the file appear as `project: <name>`.

## Testing

The Testing view in the sidebar (the flask icon, Testing in the View menu) lists the tests of the open folder as a tree of packages, files, modules and tests, shows how their last runs went, and runs them with the output in the terminal panel. Nothing needs setting up: the tests are listed the first time the view is shown, in the background, and again with the refresh button or Testing: Refresh Tests.

- Each tool is found by its project files, in the open folder and in the folders below it down to three levels, so a monorepo lists the tests of every package with the tool that package uses. A tool that has a project in a folder covers the folders below it. When tests of several tools are listed, each tool is a group at the top of the tree with its own icon; with one tool the tree starts at its packages. A tool that is not installed is not an error: the view says what is missing and the command that installs it (`npm install --save-dev vitest`, `pip install pytest`), and the other tools list their tests as usual.
- **Rust** (`Cargo.toml`): `cargo test --no-run` builds the test binaries of the whole workspace and each is asked for its tests (`--list --format terse`), so a test is known with its package and the file its crate starts in, and module paths lead to the files that declare them. Integration tests under `tests/` are listed with their package; doc-tests are not.
- **JavaScript and TypeScript** run with the project's own copy of the tool, from `node_modules/.bin` of the project or of the workspace around it, and the install hint uses its package manager (npm, pnpm, Yarn or Bun, from `packageManager` or the lock file). **Vitest** (`vitest` in `package.json`, or `vitest.config.*`): `vitest list --json` lists the tests with their lines; a run prints each test as it ends and reads Vitest's JSON report for the failures and the times. **Jest** (`jest` in `package.json`, or `jest.config.*`): `jest --listTests` finds the files and the tests in them are read from the source (`describe`, `test` and `it` with a title; `test.each` is not listed); a run reads `--json --outputFile`. **Mocha** (`.mocharc.*`, or `mocha` in `package.json`): `mocha --dry-run --reporter json`, and the JSON reporter's file for a run. **Playwright Test** (`playwright.config.*`, or `@playwright/test`): `playwright test --list --reporter=json`, a line for each test as it ends, and the JSON report; a test runs by its file and line. **`node --test`** (a script that runs it), **Bun** (`bun test`, `bunfig.toml`) and **Deno** (`deno.json`) cannot list tests, so they are read from the source files the tool looks in (Deno's `Deno.test` too), and a run reads a JUnit report.
- **Python**: **pytest** (`pytest.ini`, `conftest.py`, or pytest settings in `pyproject.toml`, `setup.cfg` or `tox.ini`) is listed with `pytest --collect-only -q`; **unittest** (a project with `test*.py` files that import it, and no pytest) is listed by asking the test loader, and runs with `python -m unittest -v`, a line for each test as it ends.
- **Go** (`go.mod`): `go test -list . ./...`, a run is `go test -json`, and each test is told as it ends. **.NET** (a solution or project that references a test framework, xUnit, NUnit or MSTest): `dotnet test --list-tests`, and a run is `dotnet test` with the console logger for each test as it ends and a TRX report for the failures. **Java and Kotlin** (`pom.xml`, `build.gradle`): the `@Test` methods of `src/test` are read from the source, a run selects them with `mvn -Dtest` or `gradle --tests`, and the JUnit XML reports of the build tell how each went. **PHPUnit** (`phpunit.xml`): `--list-tests-xml` and `--log-junit`. **Ruby**: RSpec (`.rspec`): `rspec --dry-run --format json`, which gives each example's id and line; Minitest (`test/*_test.rb`) is read from the source and run with `--verbose`. **Elixir** (`mix.exs`): `ExUnit` tests are read from `*_test.exs` and run with `mix test --trace` by file and line. **Dart and Flutter** (`pubspec.yaml`): `test` calls are read from `*_test.dart` and run with `--reporter json`. **Swift** (`Package.swift`): `swift test --list-tests`, and each test as it ends.
- The reports a tool writes go to the temporary folder, never to the project. Where a tool has a JUnit or JSON report, the same parsers read it, so another tool is a list parser, a command and an output parser: a `TestRunner` in `crates/workspace/src/testing`.
- The card at the top says how many tests passed, failed and were skipped, in a bar, and how long the last run took. Run All runs everything, Run Failed the tests that failed the last time (both are in the Run menu and the palette), and Stop ends a run. The eye button turns watch mode on: saving a file runs the tests it declares again. The filter box keeps the tests whose package, file, module or name hold the text, with the groups around them, and the funnel beside it keeps only the failed ones.
- Click a test to open it in its file, a group to fold it. Hover a row for Run (the test, or everything in the group) and Show Output. A failed test, once selected, shows its message under the list, with the place it failed at (the line of the panic for Rust, of the assertion or the stack's own frame for the others) to go to. Rust results are read from the lines libtest prints, so the toolchain does not matter; times are shown for the tools that report them, and for a whole run.
- The tests run as one task for each tool and project, a task named `tests: cargo test`, so Terminate Task, Show Task Output and the status bar work as for any task; what they print goes to the terminal panel as it comes. Only the tests chosen run: a group or a selection runs its tests by exact name, and a whole package or everything is one `cargo test -p package` or `--workspace`. Listing and running never wait on the window.
- In the editor, the play button of each test in the gutter turns green or red after a run from here as after one of its own, and a failed test gets an error under its line that says why on hover. The panic's own line is marked as for any task.

## Debugging

Vireo debugs through the Debug Adapter Protocol. It starts the adapter of the program, sends it the breakpoints and shows where the program stops. Nothing is downloaded: Vireo uses the adapters that are installed, and says which one is missing, and how to get it, when there is none.

| Adapter | Debugs | Found as |
| --- | --- | --- |
| CodeLLDB | Rust, C, C++ | `codelldb` on the `PATH` |
| LLDB DAP | Rust, C, C++ | `lldb-dap` (or `lldb-vscode`) on the `PATH` |
| debugpy | Python | an interpreter (`python`, `python3`, `py`) that can `import debugpy` |
| js-debug | Node, TypeScript | `node` on the `PATH`, and the `src/dapDebugServer.js` of a [js-debug release](https://github.com/microsoft/vscode-js-debug/releases) (`js-debug-dap`) as the `adapterPath`; the copy that VS Code carries is found by itself |

- **Breakpoints.** Click in the gutter left of the line numbers to put a red dot on a line and click it again to take it away (F9 does the same at the cursor). Right-click the gutter for Add Conditional Breakpoint (stop only when an expression is true), Edit Hit Count (`5`, `>5`, `%2`), Add Logpoint (print a message with `{expressions}` instead of stopping), Disable and Remove. A dot is filled when the debugger placed it, grey when it could not (the tip says why), a ring when it is turned off, a dot with a hole when it has a condition, and a diamond for a logpoint. Breakpoints follow the lines as the text is edited and are kept for each folder in `state.json`. The line of a play button takes the dot in its place; the button's menu has Toggle Breakpoint.
- **Starting.** The Run and Debug view (the bug icon, Ctrl+Alt+D) holds the launch configuration and the Start Debugging button. F5 starts the chosen configuration, or lets a stopped program go on. In a Rust project the programs of the project are there without any setting up, and the Debug command in the menu of a gutter play button (right-click it) builds and debugs that `main` or test: the build runs as a task, so its output and problems show as any build's, then cargo is asked for the executable it made. Python scripts debug the same way.
- **`.vireo/launch.json`** (Configure Launch creates it with a starting point, and Add Launch Configuration, the plus of the Run and Debug view, adds one for Rust, Python, Node or TypeScript, which Node 22.18 or newer runs as it is, removing the types itself, or builds first with the project's own build task, `npm:build`, `pnpm:build` or `yarn:build` after its package manager; comments and trailing commas are allowed) lists configurations: `name`, `adapter` (`codelldb`, `lldb-dap`, `debugpy` or `js-debug`; chosen by the program when left out), `program`, `args`, `cwd`, `env`, `preLaunchTask` (the key or the name of one of the project's tasks, run first and waited for), `stopOnEntry`, `console` and `adapterPath` for an adapter that is not on the `PATH`. `"request": "attach"` with `pid` (LLDB, js-debug) or `port` (debugpy, and js-debug for a program started with `node --inspect`) attaches instead. `"console": "integratedTerminal"` runs the program in a terminal of the window, where it can be typed to, instead of showing its output in the Debug Console. `${workspaceFolder}` stands for the folder, and other fields are handed to the adapter as they are: `runtimeArgs` and `outFiles` of js-debug, for instance.
- **While stopped** the line is tinted and marked with an arrow, the floating toolbar offers Continue, Step Over (F10), Step Into (F11), Step Out (Shift+F11), Restart and Stop (Shift+F5), and hovering a name in the text shows its value. The view lists the Variables of the frame (open a value to read its children, which stay open as the program steps), the expressions you Watch, the Call Stack by thread (click a frame to look at it) and the Breakpoints with their toggles. A value can be changed from the pencil of its row, a double click or F2 (also on a watch, which words its expression anew), and the words of an adapter's refusal go from under the variable after a few seconds, and the kinds of exceptions to stop on, which are kept for each folder, are in the Breakpoints.
- **Programs inside a session.** Some adapters start a session of their own for each program they run, as js-debug does for Node: the Call Stack then lists them, each stopped or running by itself, and the toolbar, the stepping and the panels are about the one that is selected. A program that stops is selected, unless another one is being looked at in a stop. Restart starts the program again inside the session when the adapter can.
- **The Debug Console** (Ctrl+Shift+Y, a tab of the bottom panel) shows what the program and the adapter print, and evaluates what is typed in the paused frame. It starts empty for each session. Its server icon switches to the traffic between Vireo and the adapter, which is where to look when an adapter misbehaves.
- An adapter that exits is reported with the last lines it printed, and the session ends; reading, starting and talking to adapters never happens on the interface thread. The protocol client is the `vireo-dap` crate, the panels are `debug_panel`, `debug_console` and `debug_toolbar` in `vireo-workspace`.

## Remote folders

Connect to Host (Ctrl+K Ctrl+R) lists the hosts in `~/.ssh/config` and also accepts `user@host` or `user@host:port`. Vireo checks the host against `~/.ssh/known_hosts` and asks before trusting a new one; it refuses to connect when a known host presents a different key. It signs in with the SSH agent, then your key files (asking for a passphrase when needed), then a password, which it can keep in the system keychain. Files are read and written over SFTP; saves go through a temporary file so a dropped connection never truncates a file.

Hosts behind a bastion work. `ProxyJump` chains (and the hosts they name in your config, with their own ports, users and keys) are followed one hop at a time, each hop checked against `known_hosts` and signed in to, and `ProxyCommand` is run for hosts that need one. In the host box, `user@host -J bastion` (or `-J first,second`) adds jump hosts to what you type, overriding the config. The picker shows which hosts are reached through others.

Project search (Ctrl+Shift+F) runs on the host, so nothing is downloaded but the matches. It uses ripgrep when the host has it, else `git grep` inside a git work tree, else `grep -r`; the first two honour `.gitignore`, and the include and exclude fields, case, whole word and regular expression options mean what they do locally. Plain `grep` and `git grep` read regular expressions in their own dialect, so shortcuts such as `\d` need ripgrep. Replace in files writes through the same connection as saves.

Changes made on the host by other programs show up: with `inotifywait` (the `inotify-tools` package) installed there the explorer and the open files update within a moment; without it, Vireo checks the open files and the folders the explorer shows every few seconds, less often while nothing changes. Open files without unsaved edits reload; a file with unsaved edits keeps them, as it does locally.

Language servers run on the host, next to the code, in an exec channel of the same connection. The first time a file of a language is opened, Vireo asks the host which of the servers it knows for the language are installed (looking in the places tools are usually installed to, such as `~/.cargo/bin`, since a non-interactive connection does not read your shell profile) and starts the first one. When none is, a notification says which servers were looked for and how to install the best one, for example `rustup component add rust-analyzer`; install it on the host and run Restart Language Servers. A server that stops on its own is started again after a second, then two, then four; after three failures in a row it stays stopped and says why. When the connection itself is gone, the servers cannot be brought back, and one notification says so. Rename, references and definitions that lead into libraries on the host work, and the files they name open from the host.

Source Control, the blame and commit graph, file history, the gutter's changed lines and staging a change work in remote folders: git runs on the host, in the folder, with the same flags and the same environment as locally (no prompts, so credentials come from the host's credential helper or agent), and Vireo reads the branch and the changed files with one or two commands each time the folder changes. Stage, unstage, discard, commit, fetch, pull, push and publish run there too. Git must be installed on the host. A remote that is another machine than the host is reached from the host, so its credentials are the host's.

Tasks run on the host, in a terminal session of their own (and the integrated terminal opens a login shell on the host in the folder): the tasks of `.vireo/tasks.json`, the scripts of `package.json`, the targets of a Makefile or justfile and cargo's commands are found by reading the folder through the connection and asking `cargo metadata` there. A cargo task that compiles prints JSON on the host; Vireo shows the text cargo would have printed in the terminal and reads the problems from the JSON, which name files on the host, so they land on the right files in the Problems panel and the editors. The paths other tools print are mapped the same way. A task that is ended by closing its terminal tab or Terminate Task closes its channel, which hangs up a program on a terminal; a cargo task, which has none, stops when it next writes. Tasks of the gutter's run buttons and the Test Explorer still need a folder on this machine.

## Workspaces of several folders

A window can hold several folders at once. File: Add Folder to Workspace… (also in the Command Palette, and on the empty area of a folder's tree) puts another folder after the ones it has; File: Remove Folder from Workspace… takes one out again, which leaves its files on the disk and its tabs open. Each folder is a section of the explorer under a header with its name and a hint of where it is: click the header to fold the section, drag it to put the folder in another place, or right-click it to add, remove or move the folder, show it in the file manager or copy its path. With one folder nothing is different from before. A folder on another computer cannot share a window with other folders, and Vireo says so.

File: Save Workspace As… keeps the folders in a `<name>.vireo-workspace` file, which File: Open Workspace from File…, the recent list (with a stack icon), the command line (`vireo shop.vireo-workspace`), dropping the file on a window, and a second launch of Vireo open. The file is JSON; folders are written relative to it, so a workspace can be moved with its folders, and a folder can be given a name to show instead of its own:

```json
{
  "folders": [
    { "path": "api", "name": "Backend" },
    { "path": "../web" },
    "/work/shared"
  ],
  "settings": { "editor": { "tab_size": 2 } }
}
```

`settings` hold for every folder, with the same keys a folder's `.vireo/settings.json` may set; they lie between the user's settings and a folder's own, so a folder can still say otherwise. Saving the file from an editor applies it. The window's title is the workspace's name, or the first folder with how many others there are (`api +2`), and the window keeps its folders, and the history of Back and Forward, across restarts.

Everything that looked at one folder looks at each: Ctrl+P lists the files of all of them, with the name of the folder before the directory; the search panel groups its results by folder and reads the include and exclude globs relative to each folder (Find in Folder searches only its own); Source Control has a section for each folder, with its own branch card, commit message and changes; tasks are found in every folder and the task picker names the folder of each (the build and test keys prefer the folder of the file being edited); the Test Explorer lists the tests of each folder in a section of its own, and one run goes on at a time; New Terminal opens in the folder of the file being edited or asks which; a language server runs for each language in each folder, rooted at it; and the commands that name no file (git, the Commits tab, Run Task) act on the folder of the file being edited. `.vireo/settings.json` and `.editorconfig` are read for every folder, and a file takes the settings of the innermost folder around it; the window's own settings (the terminal, search and git ones) come from the first folder.

## Settings

Preferences: Settings (Ctrl+,) opens the settings editor in a tab: a list of sections (Editor, Files, Formatting, Terminal, Tasks, Git, Window, Workbench, Local History, Search, Appearance for the color theme, Keyboard for the shortcuts, Import & Export for profiles) beside a row for every setting, with a search box that filters all of them by name, description or key. Each row has a switch, a number field, a dropdown or a text field, and a bar at its left edge when the value differs from the default; hover a row to reset it. Changes are written to `settings.json` at once (text and number fields after a short pause) and applied without a message; only values that differ from the defaults are written, and other keys in the file are kept. The tab waits and says so when the file has a mistake or has unsaved changes in an editor tab, and it follows the file when it changes on disk.

Preferences: Export Settings… saves a profile: one `.vireo-profile` file (JSON) with `settings.json`, your key bindings, your snippets, the color theme and file icon theme, the list of installed extensions (ids and versions only) and, if you tick it, the window layout. A dialog chooses what goes in. Preferences: Import Settings… reads a profile, checks it (a file that is not a profile, or is from a newer Vireo, is refused with the reason; keys Vireo does not know are listed and left out) and shows what taking each part would change, as added, changed and removed settings grouped by section, key bindings, snippet files and theme choices. Merge keeps what the profile does not mention; Replace makes the chosen parts exactly as the profile has them. Before anything is written the configuration is copied to `backups/<date>T<time>` in the configuration directory (the last 20 are kept), the result applies without a restart, and the notice that reports it has an Undo button that puts the copy back. Extensions are only listed: the dialog names those of the profile that are not installed here. Preferences: Reset Settings to Default… works the same way, for the parts you choose. All three are also on the Import & Export page of the settings editor and in the File > Preferences menu.

Preferences: Open Settings (JSON), or the button in the settings tab's header, opens `settings.json` in the configuration directory; saving it applies it. Every key is optional:

```json
{
  "editor": {
    "font_family": "",
    "font_size": 0,
    "line_height": 0,
    "tab_size": 4,
    "insert_spaces": true,
    "detect_indentation": true,
    "smart_paste": true,
    "format_on_paste": false,
    "auto_close_brackets": true,
    "word_wrap": "off",
    "breadcrumbs": true,
    "inlay_hints": "on",
    "cursor_style": "line",
    "cursor_blinking": true,
    "line_numbers": "on",
    "render_whitespace": "none",
    "highlight_active_line": true,
    "indent_guides": true,
    "mouse_wheel_zoom": true,
    "folding": true,
    "sticky_scroll": false,
    "sticky_scroll_max_lines": 5,
    "minimap": false,
    "minimap_scale": 1,
    "inline_diagnostics": "warnings",
    "diagnostic_line_highlight": true,
    "run_buttons": true,
    "completion_docs": true,
    "snippet_suggestions": "inline",
    "comment_accents": true,
    "comment_tags": [
      { "tag": "!", "color": "error", "bold": true },
      { "tag": "IMPORTANT", "color": "error", "bold": true },
      { "tag": "?", "color": "info" },
      { "tag": "TODO", "color": "warning", "bold": true, "list": true },
      { "tag": "FIXME", "color": "error", "bold": true, "list": true },
      { "tag": "*", "color": "success" },
      { "tag": "//", "color": "muted", "strikethrough": true },
      { "tag": "NOTE", "color": "violet" },
      { "tag": "HACK", "color": "orange" }
    ],
    "todo_tree": true
  },
  "files": {
    "auto_save": "off",
    "trim_trailing_whitespace": false,
    "insert_final_newline": false,
    "format_on_save": false,
    "env_censor": true
  },
  "format": {
    "formatter": "auto",
    "prefer_project_tool": false,
    "project_config": true,
    "print_width": 80,
    "quote_style": "double",
    "semicolons": "always",
    "trailing_commas": "auto"
  },
  "window": {
    "restore_session": true,
    "open_folders_in_new_window": "default",
    "zoom": 1.0
  },
  "terminal": {
    "font_size": 0,
    "shell": "",
    "shell_args": [],
    "scrollback": 10000,
    "copy_on_select": false,
    "cursor_style": "block"
  },
  "tasks": {
    "auto_detect": true,
    "clear_terminal": false
  },
  "git": {
    "autofetch": true,
    "inline_blame": true
  },
  "workbench": {
    "tab_style": "pills",
    "tab_position": "top",
    "view_rail": true,
    "scrollbars": "auto",
    "file_icons": true,
    "icon_theme": "Vireo",
    "accent_color": "",
    "accent_intensity": "subtle"
  },
  "local_history": {
    "enabled": true,
    "max_entries": 50,
    "max_file_size_kb": 1024,
    "max_age_days": 30
  },
  "search": {
    "index": true,
    "index_max_size_mb": 256
  }
}
```

An empty font family and a font size or line height of 0 keep the theme's. `auto_save` is `off`, `after_delay` (a second after typing stops) or `on_focus_change`. With `detect_indentation`, files keep the indentation they already use. `word_wrap` set to `on` wraps long lines at the edge of the editor; Alt+Z switches it for the session. `breadcrumbs` set to `false` hides the bar of path and symbols above the editor. `inlay_hints` set to `off` hides the labels that language servers add to the code; the command palette switches them for the session. `cursor_style` is `line`, `block` (a box over the character, drawn as an outline while the window is inactive) or `underline`; `cursor_blinking` set to `false` keeps the cursor steady. `line_numbers` is `on`, `relative` (each line shows its distance from the cursor's line, which shows its own number) or `off`, which leaves only the marks of changed lines in the gutter. `render_whitespace` draws a dot for each space and an arrow for each tab: `none`, `boundary` (tabs, spaces at the ends of lines and runs of several), `selection` (inside the selection) or `all`. `highlight_active_line` and `indent_guides` set to `false` turn off the band behind the cursor's line and the vertical guides at the indentation levels. `folding` set to `false` removes the fold chevrons and unfolds everything. `window.zoom` is the zoom of the whole window (1 is the usual size). `sticky_scroll` set to `true` pins the headers of the surrounding blocks at the top while you scroll (off by default), and `sticky_scroll_max_lines` (1 to 10) sets how many show at most. `format_on_save` formats the file before writing, as Formatting above says. `env_censor` set to `false` shows the values of `.env` files (see below). Started without a file or folder, Vireo reopens the last folder and files, and lays the window out as it was: the sidebar (shown or hidden, its width and view), the bottom panel (its view, height and whether it is maximized; the terminal starts a fresh shell), the width of the Markdown preview and the Settings tab. `restore_session` set to `false` turns that off. Each file also remembers where its cursors were, how far it was scrolled, which lines were folded and whether its Markdown preview was open, for the 500 files used last, and gets that back when it opens again, in this run or the next; text that changed too much to fit is opened as if new. This is kept in `state.json` next to `settings.json`, written a moment after changes settle and when the window closes; a damaged file or one from another version is ignored.

In `terminal`, a `font_size` of 0 uses the editor's. An empty `shell` starts PowerShell 7 or else Windows PowerShell on Windows and `$SHELL` elsewhere; set it to a program name or path, such as `bash` or `C:\Program Files\Git\bin\bash.exe`, with its arguments in `shell_args` (empty keeps the default shell's own). `scrollback` is the number of lines kept above the screen, at most 100000. `copy_on_select` copies text to the clipboard as soon as it is selected. `cursor_style` is `block`, `bar` or `underline`; programs that ask for another shape get it. Saving the file applies the font size and cursor style to open terminals; the shell, its arguments and the scrollback apply to terminals started afterwards.

In `tasks`, `auto_detect` set to `false` lists only the tasks of `.vireo/tasks.json` and `clear_terminal` set to `true` empties a task's terminal before it runs again.

In `git`, `autofetch` set to `false` stops Vireo from fetching the open folder's remote every three minutes, and `inline_blame` set to `false` hides the blame after the cursor's line.

In `local_history`, `enabled` set to `false` stops copies from being kept, `max_entries` is how many are kept of each file, `max_file_size_kb` the size above which a file is not copied and `max_age_days` how long a copy is kept.

In `editor`, `comment_tags` is the list of tags `comment_accents` tints: each is an object with the `tag` (a word in capitals, a sign such as `!`, or `//` for a comment opened a second time) and, all optional, a `color` (a name of the theme's palette, which follows light and dark, or `#rrggbb`), the switches `bold`, `italic`, `strikethrough` and `background` (a faint tint behind the comment, off unless set), and `list`, which has the comments of the tag listed under Bookmarks as things left to do. The earliest tag of the list that a comment starts with wins, and writing the list replaces the one above. `todo_tree` set to `false` hides the list of things to do. These belong to the window, so a folder's settings cannot set them.

In `search`, `index` set to `false` turns off the in-memory index that makes searching a folder quick, and `index_max_size_mb` is how much text it may hold, 256 MB by default; the index takes about half of that in memory, and files past the limit are still searched, only without it.

### Settings of a folder and of a language

A folder can carry settings of its own in `.vireo/settings.json`, with the same keys as `settings.json`; they override the user's for that folder and are read again whenever either file changes. Preferences: Open Folder Settings (JSON) opens it, starting it when there is none. Settings that belong to the window or the application (`window`, `workbench`, the theme) are only set in the user's file, and so are `terminal.shell` and `terminal.shell_args`: a folder that could choose them could run any program when its terminal opens, and Vireo has no trusted folders to ask about yet. Such keys in a folder's file are ignored and marked with a squiggle in the editor, as are keys that are not settings. A folder's file that is not valid JSON is reported with its line and column, and the last good settings stay in effect. Every window has the settings of its own folder: two windows on different folders keep theirs apart, and a change to one folder's file reaches only the windows that have it open, while the user's file reaches all of them.

In the settings tab, a switch at the top chooses between the user's file (User) and the open folder's (Folder). In Folder only the settings a folder may set are listed, a change is written to `.vireo/settings.json` (made when there is none), and a setting the folder sets carries a Folder badge and a button that sets it back to the user's value. In User, the badge shows that the folder overrides the row and leads to the folder's value.

A block named after a language, such as `"[rust]"` (any name or alias Vireo uses for the language: `"[py]"`, `"[typescript]"`), holds the settings of the editors of that language, in either file:

```json
{
  "editor": { "tab_size": 4 },
  "[rust]": { "editor": { "tab_size": 4, "word_wrap": "off" }, "files": { "format_on_save": true } },
  "[markdown]": { "editor": { "word_wrap": "on" } }
}
```

Language blocks take the `editor` and `files` settings. What an editor uses is the first of these that sets a key: the folder's language block, the folder's file, `.editorconfig`, the user's language block, the user's file, the defaults.

Vireo also reads `.editorconfig` files, from the folder of a file upward to one that says `root = true`: `indent_style`, `indent_size`, `tab_width`, `end_of_line`, `insert_final_newline`, `trim_trailing_whitespace` and `charset` (`utf-8` and `utf-8-bom`) apply, with the globs `*`, `**`, `?`, `[abc]`, `[!abc]`, `{a,b}` and `{1..3}`. They rank below the folder's settings. `end_of_line` and `charset` apply when the file is saved. With `detect_indentation` on, a file keeps the indentation it already uses unless the folder's settings or an `.editorconfig` set the indentation.

## Extensions

An extension is a folder in the user extension directory (`%APPDATA%\Vireo\extensions` on Windows, `~/Library/Application Support/Vireo/extensions` on macOS, `~/.config/vireo/extensions` on Linux) with an `extension.toml` manifest. It can contribute themes, file associations for the bundled languages, language servers and commands; commands and event handlers are written in Luau:

```toml
id = "acme.word-count"
name = "Word Count"
version = "1.0.0"
main = "init.luau"

[[commands]]
id = "acme.word-count.count"
title = "Count Words"
```

```lua
vireo.commands.register("acme.word-count.count", function(ctx)
	local words = 0
	for _ in string.gmatch(ctx.selection ~= "" and ctx.selection or (ctx.text or ""), "%S+") do
		words += 1
	end
	vireo.window.show_message(string.format("%d words", words))
end)
```

Commands appear in the command palette as "Word Count: Count Words". Each extension runs in its own sandboxed Luau VM on its own thread, with a time budget per call and a memory limit, so a slow or broken script cannot freeze the editor; scripts have no file or network access and reach Vireo only through the `vireo` API. The full manifest format and API are in [crates/extensions/README.md](crates/extensions/README.md), and [examples/extensions](examples/extensions) has a command extension and a theme extension. "Extensions: Open Extensions Folder" and "Extensions: Reload Extensions" are in the command palette.

## Themes

Vireo ships Vireo Dark and Vireo Light and follows the system appearance until you pick a theme with Preferences: Color Theme (Ctrl+K Ctrl+T), which previews each theme as you move through the list and is remembered. Custom themes are TOML files in the user theme directory:

- Windows: `%APPDATA%\Vireo\themes`
- macOS: `~/Library/Application Support/Vireo/themes`
- Linux: `$XDG_CONFIG_HOME/vireo/themes` or `~/.config/vireo/themes`

A theme can extend another and set only what it changes:

```toml
#:schema ./theme.schema.json

name = "My Theme"
extends = "Vireo Dark"

[colors]
accent = "#e6a15a"
```

The icons of files take their hues from an optional `[file_icons]` table of nine colors (`red`, `orange`, `yellow`, `green`, `teal`, `cyan`, `blue`, `violet` and `pink`); a theme that leaves it out gets the matching colors of its `[terminal]` table.

Merge conflicts take their tints from an optional `[merge]` table: `current`, `incoming` and `ancestor` for the lines of each side, `current_header`, `incoming_header` and `ancestor_header` for their marker lines (`=======` takes the current side's), and the opaque `current_edge` and `incoming_edge` for the edge along each side and the marks on the scrollbar. The tints are translucent and meant to be muted; a theme that leaves the table out gets tints of its `success`, `info` and `text_muted` colors.

The lanes of the commit graph take their colors from an optional `[graph]` table of eight muted colors, `lane_1` to `lane_8`, which the lanes use in turn; a theme that leaves it out gets the hues of its `[file_icons]` table.

Vireo writes `theme.schema.json` next to your themes so editors with TOML schema support validate and complete them. Saving a theme file applies it immediately.

## Icon themes

Vireo ships three icon themes: Vireo, Vireo Minimal (the same glyphs with no color) and Vireo Vivid (its own filled glyphs for the common kinds of file and folder). Choose one with Preferences: File Icon Theme (the Preferences menu, or the Appearance page of the settings editor), which previews each theme in the tree, the tabs and the lists as you move through the list; the first-run setup offers the same choice. The choice is `workbench.icon_theme` in `settings.json`; a name that matches no theme gets the default, Vireo.

Your own are JSON files in the `icon-themes` folder next to your color themes (`%APPDATA%\Vireo\icon-themes` on Windows, `~/.config/vireo/icon-themes` on Linux, `~/Library/Application Support/Vireo/icon-themes` on macOS); the picker reads the folder each time it opens. An extension can ship them too, with an `[[icon_themes]]` entry in its manifest. A theme maps names to icons and may extend another, setting only what it changes:

```json
{
  "$schema": "./icon-theme.schema.json",
  "name": "My Icons",
  "extends": "Vireo",
  "icons": {
    "crab": { "svg": "crab.svg", "color": "orange" },
    "box": { "lucide": "package" }
  },
  "file_names": { "cargo.toml": "box" },
  "file_extensions": { "rs": "crab", "toml": { "icon": "file-cog", "color": "teal" } },
  "file_globs": [{ "pattern": "*.test.ts", "icon": "flask-conical", "color": "green" }],
  "languages": { "rust": "crab" },
  "folder_names": { "src": { "icon": "folder-code", "color": "blue" } },
  "folder_names_open": { "src": { "icon": "folder-open", "color": "blue" } }
}
```

An icon is the name of an entry of `icons`, or else the name of a Lucide icon that Vireo carries (`file-code`, `folder-git-2`, ...). An entry of `icons` is a Lucide icon (`lucide`) or an SVG file beside the theme (`svg`, at most 64 KiB, drawn in one color: only where it paints matters, and partly transparent shapes make lighter areas). A color is a slot of the color theme's palette (`red`, `orange`, `yellow`, `green`, `teal`, `cyan`, `blue`, `violet`, `pink` or `neutral`), so the icon follows the color theme, or a fixed `#rrggbb`. A file takes the first icon that says so, in this order: its whole name (`file_names`, ignoring case), a pattern (`file_globs`, tried in order; `*` stands for any run of characters, `?` for one and `{a,b}` for either), its extension (`file_extensions`; `d.ts` is tried before `ts`), its language (`languages`, which reaches files that an extension's file associations gave a language), and finally `file`. A folder takes the icon of its name from `folder_names` or `folder_names_open`, and a folder with no open icon keeps its closed one, or else `folder` and `folder_open`. Vireo writes `icon-theme.schema.json` next to your icon themes for editors that validate JSON; files that do not load are reported in the log and skipped.

## Installing and updating

### Packaging for Windows

`cargo xtask dist` builds the Windows release into `dist` under the target folder:

- `Vireo-<version>-x64-portable.zip`: `vireo.exe`, the licenses and a `vireo.portable` marker. Unpack it anywhere and run `vireo.exe`; nothing is installed. Settings, themes and extensions stay in `%APPDATA%\Vireo` as for an installed copy.
- `Vireo-Setup-<version>-x64.exe`: a per-user installer that needs no administrator. It installs under `%LOCALAPPDATA%\Programs\Vireo` and offers, as tasks, a Start menu shortcut (always), a desktop shortcut, "Open with Vireo" in the right-click menu of files, folders and the background of a folder window (all under `HKCU`), a `vireo` command on the `PATH` (`vireo .` or `vireo file.rs` from any terminal) and, off by default, Vireo in the "Open with" list of common text and source files. Uninstalling removes the program, the shortcuts, every registry entry it wrote and the `PATH` entry; your settings stay.
- `SHA256SUMS.txt`, and with `--sign-key` also `feed.json` (see below).

The installer is made with [Inno Setup 6](https://jrsoftware.org/isdl.php) from `packaging/windows/vireo.iss`. Without Inno Setup installed `cargo xtask dist` says so and makes the zip only (`--skip-installer` does the same on purpose). Besides it the command needs the Windows SDK (the build script compiles the icon and version information with `rc.exe`, and `mt.exe` gives the program its manifest) and `cargo install cargo-about` (for `THIRD-PARTY-LICENSES.html`, from `about.toml` and `about.hbs`).

The program carries the icon of `crates/app/resources/vireo.ico`, drawn from the two SVG files beside it by `cargo xtask icon`; version information; and a manifest that makes it per-monitor DPI aware (version 2), long path aware and UTF-8, and declares Windows 10 and 11 support. The release build is a window application, so double-clicking it opens no console. `--version 1.2.3` (or `VIREO_VERSION`) sets the version that the program, the version resource and the file names carry; it defaults to the version of the workspace.

### Updates

Vireo looks for a newer version a little after it starts and every six hours, and from Help, Check for Updates. It does so only where there is a feed to look at: `update.feed_url` in the settings (Updates page), or else the address built into the program from the variable `VIREO_UPDATE_FEED_URL` when it was built. With neither, or with `update.channel` set to `none`, Vireo makes no network request at all.

| Setting | Meaning |
| --- | --- |
| `update.channel` | `stable` (the default) offers releases without a pre-release part; `preview` offers pre-releases such as `0.30.0-preview.2` too; `none` never looks. |
| `update.feed_url` | The address of the feed, which must be `https` (or `http` to this computer, for a local mirror). Empty uses the built-in one. |

A newer version is downloaded in the background into the temporary folder, continuing after an interruption with `Range` requests, and is trusted only when its SHA-256 digest matches the feed's and its Ed25519 signature checks against the public key compiled into Vireo. Then a pill, "Update available", shows in the title bar and a toast offers Restart to Update, Later and Release Notes (the notes are Markdown, drawn like the Markdown preview). Restart to Update asks about unsaved files as Exit does, then:

- a copy set up by the installer runs the new installer silently, which replaces the program and starts it again;
- a portable copy (the one with `vireo.portable` beside it) unpacks the zip next to itself and a helper, a copy of the program that runs without a window, swaps the files in once Vireo has quit, undoes the swap if any file cannot be replaced, and starts the new version;
- a copy built from the sources hears of updates, and shows their notes, but does not change its own files.

#### The feed

The feed is one JSON file; the files it lists may be beside it, since a link without a scheme is relative to the feed:

```json
{
  "schema": 1,
  "releases": [
    {
      "version": "0.29.0",
      "date": "2026-11-24",
      "notes": "## What's new\n- Faster startup",
      "notes_url": "https://example.org/vireo/0.29.0",
      "assets": [
        {
          "platform": "windows-x86_64",
          "kind": "installer",
          "url": "Vireo-Setup-0.29.0-x64.exe",
          "size": 31457280,
          "sha256": "9f86d081…",
          "signature": "3045a1…"
        }
      ]
    }
  ]
}
```

`kind` is `installer` or `portable`. `cargo xtask dist --sign-key <file> [--notes <file>]` writes this file for the release it built; keep the older releases' entries when you publish a new one.

#### Signing

The signature is Ed25519, over a short text that names the version, the platform, the kind of file and its SHA-256 digest (`vireo_update::signature::message`), so a file cannot be passed off as another release or platform. A build with no public key compiled in cannot install updates; it says so instead of installing something it cannot check.

1. `cargo xtask keygen <folder>` writes `vireo-update.key` (the private key; keep it secret and backed up) and `vireo-update.pub` into a folder outside the repository (it refuses a folder inside it) and prints the public key.
2. Set the public key while building: `$env:VIREO_UPDATE_PUBLIC_KEY = "<64 hexadecimal digits>"`, and optionally `$env:VIREO_UPDATE_FEED_URL = "https://…/feed.json"`, then `cargo xtask dist --sign-key <path to vireo-update.key>`. Both variables are read when the program is compiled, so a change rebuilds it.
3. Upload the files of `dist` and `feed.json` to the place the feed address points at.

No private key is ever committed; the tests make their own keys in memory and the packaging tests use temporary folders. Nothing in `cargo xtask dist` publishes or uploads anything.

## Disk maintenance

Build artifacts grow quickly. Reclaim space with:

```sh
cargo xtask clean
```

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md): workspace layout, principles and performance budgets.
- [CONTRIBUTING.md](CONTRIBUTING.md): commit conventions, code rules and dependency policy.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
