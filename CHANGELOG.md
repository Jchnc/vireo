# Changelog

All notable changes to Vireo are written here, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Before 1.0 a minor version could change settings and file formats; from 1.0 on, such a change waits for a major version.

Release notes on GitHub come from the section of the version in this file.

## [Unreleased]

## [1.5.0] - 2026-12-11

A security release. A folder you have not trusted can no longer run programs through its git configuration, tasks, test runners, language servers, debuggers or request files, and extensions get only the access their permissions name. Remote connections, web views, the extension gallery and the update client check more of what they are sent, and many readers of project files now refuse links and oversized files.

### Fixed
- A file with a single indented line is opened with the indentation that line shows, two spaces for example, where it took the width of the settings; it took three indented lines to tell.
- A pinned or pointed-at git blame card stays open when a hover from the language server becomes ready behind it; the late hover closed the card.
- A file in a folder that is not a git repository no longer shows "Uncommitted changes" as the inline blame of the lines edited in it.

### Security
- On Windows, a language server that starts through an npm `.cmd` launcher no longer runs a program such as `node.exe` kept in the folder it serves, so opening a file of a folder you have not trusted cannot start it.
- PowerShell Editor Services is no longer looked for in `%ProgramData%`, where any user of the machine may create folders, and its logs and session file are kept in the `cache` folder of the Vireo configuration folder instead of the shared temporary folder. Set `editor.powershell_editor_services` to keep a copy in `%ProgramData%`.
- In a restricted folder, the files that tell whether a language server would run the project's code are read as the servers read them: comments, escapes in the name of a key and `extends` in `pyrightconfig.json` and `.luarc.json`, the `analysis_options.yaml` files of packages inside the folder and the files they include, and a settings file that is not UTF-8 holds the server back instead of being taken for absent. rust-analyzer is held back for a project with a `rust-project.json`, and phpactor starts without the project's Composer autoloader and checkers.
- A language server on a remote host can no longer name a file of your own machine: a file address it sends that is not under the host's own files, whichever way it is written, is dropped, so the host cannot edit or open local files or make Vireo reach a network share.
- A link in a hover popup that points at a network share (`\\host\share`) is no longer followed unless the share is one of the folders of the window. On Windows, opening one offered your credentials to the host.
- The formatters and language servers a project keeps (`node_modules`, `.venv`, `vendor/bin`) are looked for only up to the root of the project's git repository, no longer in every folder above it, so a program placed in a folder that other users of the machine can write to, such as `C:\node_modules`, is not run. In a restricted folder, `ruff`, `black` and `mago` of the project's `.venv` and `vendor/bin` are no longer run either: the ones on your `PATH` are used.
- Formatting a crafted file no longer holds a formatter thread for minutes or grows to gigabytes: a Less statement with hundreds of thousands of parentheses, a JSON list with a very large `printWidth`, and Less nested a hundred deep are handled in proportion to their size, and a result far longer than its text is refused.
- Updates are downloaded into a folder of your own, `~/.cache/vireo/update` on Linux, where they were put in the temporary folder that every user of the machine shares, and the helper that applies an update waits in a folder of your own too, so that another user cannot replace an update after it was checked. A downloaded update is checked against its digest and signature once more right before it is installed, an update that says it is larger than 1 GiB is refused, an `https` address that sends Vireo on to an insecure one is not followed, and the password of the update feed is no longer written in error messages.
- A second launch of Vireo hands what it was asked to open only to a Vireo of the same user. On Windows it checks who runs the other end of the pipe before it sends the folders and addresses, and on Linux and macOS the socket is in the runtime folder of the session, or in a folder of your own when there is none, where it was in the temporary folder that everyone shares. What Vireo builds for Java and Kotlin programs, when there is no configuration folder, is kept in a folder of your own as well.
- Saving a file in the editor writes it through a temporary file that is created new, so a link that someone left beside the file under the name of the temporary file can no longer make the save overwrite another file, and the temporary file of a save has no wider access than the file it replaces from the moment it is made. The local history of a project is kept readable by you alone on Linux and macOS.
- The terminal no longer takes the command and the folder of a block from text that a program prints. The marks that carry them end with a word that only the shell started by the terminal knows, so a file shown with `cat`, or the output of another machine, cannot make a block that runs again a command it chose or point the branch lookup at a folder it chose. The scripts that add the blocks to a shell are kept in a folder of your own where they were in the temporary folder that everyone shares on Linux, and a shell never runs scripts from a folder that someone else made.
- A path that a program prints in the terminal or that is written in a file is only a link when it names a file on this computer: a name that starts with two slashes, such as `//server/share/file.txt`, is no longer looked for, which on Windows made the computer connect to that server and offer it your sign-in, and the branch shown above a block is not looked up in such a folder either. A `FILE://` address in the terminal is not opened, as `file://` was not.
- The Open in Browser button of the release notes of an update, and the links in them, open only web pages. The address of the notes comes from the update feed, which is not signed, and one that is a file or a program's own scheme was handed to the system.
- A program in the terminal that asks to put text on the clipboard no longer replaces what you were about to paste: a notification shows the start of the text and a Copy button. The setting `terminal.clipboard_write` is `ask` by default, `always` copies as before and `never` ignores the request.
- A snippet from a language server or an extension can no longer freeze the editor or use up its memory: a snippet whose parts are repeated into each other grows no further than a megabyte of text, and one that has many openings that never close is read in a short time, the rest of it being text.
- Dropping a file into a script no longer hangs the editor when the `tsconfig.json` of a repository extends a file that is not a regular file or is very large, and a cargo task on a remote host that prints a very long line without ending it no longer fills the memory of the editor: the line is shown in pieces of a megabyte.
- An extension that declares a language server must list the `process` permission, as one that declares a task or a debugger that starts a program does, so the install and update screens say that it runs a program. An extension of this kind that does not list it is refused with a message that names the permission.
- A debugger of an extension that reaches an adapter by an `address` on another computer needs the `network` permission; an address on this computer (`localhost`, `127.0.0.1`, `[::1]`) needs none.
- `vireo.workspace.open` of an extension opens only files inside the open folders, as `read_file` reads only there, unless the extension lists `files:outside-project`. Before, any path opened, and the extension could read its text through `vireo.editor.text`.
- The file functions of extensions refuse the device forms that Windows hands to its network redirector, `\\.\UNC\host\share` and `\\?\GLOBALROOT\Device\Mup\host\share`, as they refuse `\\host\share`: before anything looks at the path, so before Windows connects to the host.
- An extension runs the commands of Vireo only by their id or their title in the list of commands of the extension reference, not by any palette entry, and a command that starts programs (tasks, tests, Git, terminals, debugging) or saves files needs `process` or `files:write`, as the same work does through the API. Before, any palette command could be run by name, including ones that change what Vireo trusts.
- The markdown of an extension's views and pages, and the README an extension shows in the gallery, show images and open files only from the extension's own folder. A path that is absolute, climbs out with `..` or names a network share is ignored, where it could open any file or make Windows connect to the host it names; a README of an extension that is not installed has no folder, so none of its paths open.
- Holding Ctrl over a path in a document no longer asks Windows whether a file on a network share exists unless the share is inside an open folder, so a README cannot make Vireo connect to a host it names just by being open.
- The places that an extension's definition and reference providers point at are listed and opened only inside the open folders, without `..` and not on a network share, unless the extension lists `files:outside-project`.
- The line of an error that Vireo shows for an extension, and the hint about a missing permission it works out from it, follow only a script inside the extension's folder. The text of an error is written by the extension, and a place in it that was absolute, climbed out with `..` or named a network share made Vireo read that file, or connect to that host on Windows, while it looked.
- A view that sets `on_link` hears every link of its markdown, with no `command:` or web link followed first, so it can vet what it renders. Without one, a `command:` link runs only a command of the extension that owns the view, or a command of Vireo that extensions may run.
- An extension whose id is the start of another’s (`acme` and `acme.tools`) can no longer declare the commands, pages or views of the longer one and receive what is run or opened under its name; each id goes to the extension it belongs to, and the claim that is refused is shown with the extension. A debugger type declared by two extensions is refused for both, so one cannot take the sessions of the other.
- A click on a code lens, or on a piece of a row an extension draws, runs a command of that extension only, with the arguments it wrote. Before, the command could be another extension’s, which took the arguments for what its own lenses sent and ran them with the permissions it was given.
- Stopping trust in a folder also stops the extensions under development inside it. They kept running, and loaded again at the start and whenever their files changed, with the permissions their manifest asked for.
- An extension that updates itself is updated only from the registry it was installed from. Before, any registry that listed the same id could supply the update, and an extension installed from a file was updated from a registry that happened to list its id; the update is still taken only when it asks for no new permission.
- Going back to the previous version of an extension also goes back to how that version was vouched for, and installing an extension from a file forgets what a registry said of an earlier one with its id. Before, the badge of the version that was replaced stayed with the one put back, and a file inherited the badge of a registry entry.
- The website and source links an extension’s page in the gallery shows are kept only when they are web addresses (`http` or `https`). A registry could list any address, which a click handed to whatever program the system has for its kind.
- An extension can no longer make Vireo hold or do without bound. A table that holds the same table many times over is counted once for each place that holds it when it becomes JSON, with a limit of 500 000 values; one extension may have 8 requests in flight, of the 16 for all; calls to other extensions that wait to run stop at 1 000 or 16 MiB of arguments; a chart has up to 32 series; diagnostics stop at 2 000 files, 50 000 items and 64 collections; a long container name in a result is cut short; a closed page gives its widget numbers back for the next ones; and the text of a view that closes many inline marks is read in linear time. Each limit is listed with the others in the extension reference.
- Uninstalling an extension deletes what it stored with `vireo.storage` as well as its folder, and the confirmation says so. What it kept stayed behind, where an extension installed later under the same id could read it.
- A tab of an extension’s page closes when the extension is switched off or removed, and a web page that had the network closes when the extension no longer asks for it. The tab stayed open with its web page running, with what had been taken away.
- Reading the clipboard is a permission of its own for extensions, `clipboard:read`, that the install and update screens list (“Read what you have copied to the clipboard”). `vireo.clipboard.read` no longer exists for an extension that does not list it, since what is copied is often a password; writing to the clipboard still needs nothing. An extension that reads it has to add the permission to its `extension.toml`, and its error says so until it does.
- A file of a folder on another machine (SSH or SFTP) is reachable by an extension only while it is inside the folder, links on that machine followed. A link in the folder that led out of it, for example to the home folder, let an extension without `files:outside-project` read, write and delete the files it led to, as the same link in a local folder never did.
- The files an extension changes with `apply_edit`, and those a code action of an extension changes, are checked again, with links followed, just before they are read and just before they are written, and left out when they are not inside an open folder. An extension could swap a folder in the time between the check and the write, so that a link took the new text to a file outside the open folders.
- A task of `.vireo/tasks.json` can no longer run in a folder outside the project: a `cwd` that leaves the project (`..`, an absolute path, or a path of another machine) leaves the task out with a notification, so a folder that was trusted does not lend its trust to the rest of the disk.
- The starter `tasks.json` is no longer written through a link that leads to a file that is not there yet, and a manifest that is a link to a device or a pipe, or is far longer than any manifest, is no longer read to find tasks.
- The paths a program on a remote host prints in its output (a compiler's messages, for example) stay under that host's folder when they are made into links, however many `..` they hold.
- A code action from a language server, and a test or a failure of a test provider, can no longer point at a file outside the open folders by writing `..` in its path. A test provider that has not asked for `files:outside-project` may no longer name a file outside the open folders at all.
- In a restricted folder, `{{$processEnv}}` and `{{$dotenv}}` of a `.http` request no longer read your environment, so a request file of the folder cannot send your secrets to its own server; trust the folder to use them.
- The trust of a folder is told apart by case only where the file system does: on Windows, a folder of a remote host or of WSL (where `Work` and `work` are two folders) no longer shares its trust with the one that differs by a letter's case, and names that only Unicode folds together are not taken for one folder.
- The `node_modules` of a monorepo that is not in a git repository is no longer looked for above the folder of the project, so a program placed in a parent folder is not run by the test runners of JavaScript.
- A remote host can no longer list a file of another folder, or of your own machine, through the entries it sends for a folder: an entry whose path is not the folder's own, or whose name has a path in it, is dropped.
- The results of the test runners are kept in the `cache` folder of the Vireo configuration folder, readable by you alone, and no longer in a folder of the shared temporary folder that another user could fill with a file or a link of their own; a report is read only up to a size a report can have.
- The file that Cargo's messages are written to for a task is made in a way no other user can predict or take.
- Tests are no longer run when a file is saved in a folder that is restricted.
- The debugger of a Java program that Vireo starts waits for the program to connect to it, where the program listened on a port that any user of the machine could connect to first and so take over the program.
- The file of the class path of a Java program, which is read as options by Java, is made in a way no other user can predict or take, and is removed when the session ends.
- In a folder you have not trusted, git no longer runs more of the programs a repository can name. Besides hooks, filters, merge drivers, `core.sshCommand`, signing programs and credential helpers, it now switches off `core.askPass`, `core.alternateRefsCommand`, `gpg.ssh.defaultKeyCommand` and `ext::` addresses, and blame no longer runs the text converters (`diff.<name>.textconv`) of the repository. A repository on a remote host gets the same protection, where it only had hooks and `core.fsmonitor` switched off. A filter or merge driver whose name holds an `=` sign was never switched off; git now stops with a message instead of running it. Fetching, pulling and pushing stop with a message while the repository sets `remote.<name>.uploadpack`, `remote.<name>.receivepack` or `core.gitProxy`, until you trust the folder. A repository whose configuration points its work tree at a folder you trust is no longer read as trusted.
- A repository can no longer make git run an option of its own choosing through a name or an id it lists. A remote named `--upload-pack=…` ran its command on the automatic fetch about fifteen seconds after the folder was opened; a commit subject or a stash message that imitates a list entry made a row whose id was `--output=<path>`, and selecting it wrote a file anywhere you can write; a branch named like an option was taken for one by Create Branch From, and by publishing the branch. Names that start with `-` are left out of the remotes, ids that are not full object ids are left out of the history, the stash list and the file history, and revisions and start points that start with `-` are refused.
- A commit subject or a stash message that holds the control characters the lists are cut with can no longer add made-up rows to the commit graph, the history of a file or the stash list, with an author, a time and parents of the author's choosing; the lists are cut at a byte that git never prints from a message.
- The files of a commit in the commit graph, of a stash and of the changes against a commit are listed only when their path lies under the working tree. A commit can hold an entry named like `\server\share\file`, `C:\file` or `../file`, and clicking it opened that location, which on Windows made the computer connect to the server and offer your sign-in.
- The commit graph no longer stalls or runs out of memory on a history with a commit of tens of thousands of parents: it draws at most 256 lanes, and a line to a parent beyond them is left out.
- Vireo no longer fetches in the background from a folder you have not trusted. Fetching can start programs and contact addresses that the repository itself names, so it now waits until you trust the folder, or until you fetch by hand.
- The Source Control panel counts the conflicts left in a file by reading only regular files, and never more than 8 MiB of one. A link in a repository that points at a device or a pipe that never ends no longer holds the panel's refresh.
- A debug adapter on another computer can no longer have a program run on this one unasked: each program it asks for through `runInTerminal` is shown with its command line, and runs only when you choose Run it. A debugger of an extension that may not run programs has none run for it, the debug console says why, and a script of an extension starts a session only of its own debuggers and runs a task of the folder first only with the permission that tasks need.
- Stopping trust in a folder also ends the debug session that runs in it. A Go program is built into a folder of your own, where it was built into the temporary folder that every user of the machine shares, and Configure Launch and Add Launch Configuration no longer write through a link that a repository put in place of `.vireo` or `launch.json`.
- A page of an extension is served only from its folder: a path that names a drive, a share, a stream or a character that no file name has is not found, and the name of the pretend server tells two extensions whose ids differ only by a dot or a dash apart, so one no longer shares the storage of the other. Without `network`, a page cannot be taken to a `data:` page, has no `RTCPeerConnection`, and a link that opens a new window does nothing, where it opened any web address.
- A web page of the browser or of an extension can no longer make Vireo copy text it chose: on Linux the selection goes to the clipboard only when Vireo asked the page for it, and on macOS a message of the page is heard only from the page itself, never from a frame of another site that it shows.
- The links of the browser and of Markdown previews follow the same rules as the rest of the editor: a `file:` address of a program, a document for the system to run or a file on another computer is refused with a message, a path in a Markdown link or image that names a network share is not followed, and a page may have only a few tabs of its own opened in a short time.
- The browser keeps its cookies, cache and storage in a folder of your own, and what it remembers about the development servers it saw announced in a terminal is limited, since a program decides what it prints.
- The extension gallery no longer takes a registry's word for who signed a package: the signature is checked before a publisher's new key is accepted, a cached copy is used only for the address it was fetched from, the record of which key each publisher signs with is read strictly and an unreadable one is an error where it was taken for empty, a package larger than 128 MiB is not downloaded, a link of a registry elsewhere to a server of this computer is refused, and the check of a registry keeps what it fetches in a folder of your own.
- A connection's saved password, and the password typed in the Test button of the connection form, go only to the machine they are for. A jump host on the way no longer receives them and asks for its own password instead, which is never kept for the connection. Importing a file that replaces a saved connection and gives it other jump hosts can no longer hand the saved password to them either.
- A host that presents a key of another type than the one recorded in `known_hosts` is shown as a changed key and refused, no longer offered as a first connection to trust.
- The user, host and jump hosts of a connection may hold letters, digits, spaces and `_ - . : @ + \` only. A file or a form that brings a name with a shell character or a leading dash, such as `$(…)`, `;`, `|` or `-o…`, is refused, a `ProxyCommand` is not run for such a name, and the SSH command that Copy command puts on the clipboard quotes every word and is not offered for one.
- Connections imported from a file are checked like the form: a key file on a network share (`\\server\share`), a folder that is not a path on the host, and a user with an `@` or a colon are left out, with the reason, instead of being saved.
- A search on a host in a folder you have not trusted no longer runs `git grep`, which would start the programs the repository names; it uses ripgrep or `grep` there.
- On Windows, a file on a host named like a drive or a share (`C:\…`, `\\server\…`) or holding a backslash no longer opens a local file or a network share from a folder listing, a search result or the watcher; and a file name with a newline in it can no longer forge a search hit for another file.
- A line of search output longer than a megabyte, or of watcher output longer than 64 KiB, is skipped instead of held in memory. The project files read from a host (`tasks.json`, `Cargo.toml`, `package.json` and the others tasks are listed from) are read only when they are plain files of at most 4 MiB, as on this machine. A `.gitignore` on a host that is searched by reading its files is subject to the same size limit as the files, and counts toward what a search reads.
- Deleting a folder on a host no longer follows a folder that was swapped for a link while it was being deleted.
- The passphrase of an exported connections file opens only the file it was typed for: going back and opening another file while it works no longer gives the passwords of the first to the connections of the second.
- In a restricted folder, a request that sends a file as its body (`< ./file`, a part of a multipart body, or a file named by a pasted cURL command) can only send a file inside the folder or beside the request file; trust the folder to send one from elsewhere. A `<` that is not followed by a space is text, not a file.
- The HTTP client no longer follows links in the files a project keeps for it: environment files, collections and the files they are saved to are read and written only when they are regular files inside the project, are limited in size, and the search for `http-client.env.json` stops at the open folder instead of climbing to the root of the drive.
- Copy as cURL and pasting a cURL command no longer let a crafted method or form value add options or name a file of its own, and a file body is copied as `--data-binary @file`.
- Cookies are no longer accepted for a shared domain such as `co.uk` or `github.io`, a cookie marked `Secure` is only taken from and sent to secure addresses (or the local machine), and an address that is an IP number never matches as a domain.
- Variables of a request that refer to each other, and a server-sent stream with a line that never ends, are expanded and read in a bounded amount of memory and time.
- The history of the HTTP client, the Scratchpad and the HTML preview of Chirp are kept in a folder of your own, created for you alone, if Vireo has no configuration folder to keep them in, where they were put in a fixed folder of the shared temporary folder that other users of the machine can create and read.
- The Scratchpad skips the items of a project, and the pictures of a drawing, that are links or are far too large, and a drawing no longer takes pictures from any folder named by the text on the clipboard: only the picture folders of the Scratchpad are copied from. Opening or exporting a drawing with absurd coordinates, a zoom that is not a number, dashes of unbounded length, or a sketchy, hatched or turned shape far off the canvas no longer freezes the editor or tries to allocate gigabytes.
- Explain runs the compiler and Clippy from the temporary folder instead of the folder Vireo was started from when the folder is not trusted, so a toolchain file of an untrusted project does not pick the program that runs, and its Open documentation button opens only web addresses.
- A workspace file can no longer list a folder on another computer (`\\host\share`) unless it is on the same share as the workspace file itself, so opening one cannot make Vireo offer your credentials to a host the file names.
- A task an extension defines runs only in a folder inside the project, as the tasks of `tasks.json` do: one whose `cwd` leaves the project is left out of the list.
- A folder's `.vireo/settings.json` that is a link, or larger than 1 MiB, is no longer read, and Vireo does not write through such a link when it saves the folder's accent color or its settings. When a folder's file breaks after you stop trusting the folder, the settings it had chosen under trust are dropped too. The settings of an extension can only be set in your own `settings.json`, as those of the window are.
- What you paste into a palette tool (a token for the JWT decoder, the text to hash or encode) is no longer saved in `state.json` or offered again as a suggestion; the tools that only generate values, such as passwords and UUIDs, keep their requests as before. Indenting JSON in the palette stops at four megabytes of result.
- Crafted files no longer freeze the editor or make it grow without bound: very long abbreviations and deeply nested groups in Emmet, markup with many open elements or raw-text elements (`<script>`, `<style>`), a Rust doc comment full of link references, outlines and folds of a file with a huge number of items, runnable lenses of a test file with a very long line, a line made of tabs in the diff view, indent guides on a line with megabytes of leading spaces, a `.editorconfig` with a huge range such as `{0..9223372036854775807}` or many ranges in one section (its files are read up to 256 KiB), setting keys of megabytes long in a folder's settings, and icon themes whose file patterns expand to millions of alternatives.
- A theme whose font sizes, line height or corner radii are not numbers in a sensible range is refused with a message that names the value, where it could make the window impossible to lay out.
- Copying a path, a name or the tree of a folder shows the control characters of a name, such as a line break, as escapes (`\n`), so pasting a copied path into a terminal cannot run what follows it as a command.
- Pasting a folder into a link that leads back into it, or copying a folder that holds a link to a folder, no longer copies the folder into itself without end: the paste is refused, and links to folders inside a copied folder are left out of the copy.
- The preview of a profile import lists the settings that make Vireo run a program (the terminal's shell and its arguments, the formatter) first and in full, whatever the number of other changes, and values are wrapped where they were cut short.
- A file on another computer is opened only when it is a regular file of at most 64 MiB, which is also the most a read over the connection returns; a host's link to a device that never ends can no longer fill the memory. The same goes for the lines a definition peek reads: a device or a pipe named by a language server is not read.
- A name on a remote host that is a local path on Windows, such as `C:\Users\me\notes.txt`, is shown with `_` for `\` and `:`, so it cannot be taken for a file of your own machine when you search and replace in the remote folder.
- A link in the text of a hover popup that is spelled like one of the popup's own buttons (a fix, an explanation, the definition) is not a link and does nothing, where it ran the action of the button.

## [1.4.1] - 2026-12-09

The exit code of a program that fails in PowerShell 7 with native command errors turned on is shown in its terminal block.

### Fixed
- A program that fails in PowerShell 7 with `$PSNativeCommandUseErrorActionPreference` turned on shows its own exit code in the terminal block, where it showed `exit 1`.

## [1.4.0] - 2026-12-09

Commands as blocks in the terminal: each command with its output, the folder and branch it ran in, how long it took and how it ended, with actions to copy a block or its output, copy it as Markdown and run it again. Selecting by dragging past the edge of the editor or the terminal now scrolls and keeps selecting, and the git blame card stays open when clicked.

### Added
- The terminal shows each command and its output as a block: the folder and git branch above, how long it took on the right (live while it runs), `exit 101` in red with a rail along the left edge when it fails, and a small `›` for the prompt. Hover or click a block for Copy output, Run again and a menu to copy the command, the output, the whole block or Markdown, or to collapse its output; Ctrl+Up and Ctrl+Down move between blocks. Vireo adds the integration to PowerShell, bash, zsh and fish by itself, after your own startup files. Full-screen programs and shells without it look as before. `terminal.prompt` set to `shell` keeps the prompt your shell draws.

### Fixed
- Selecting text by dragging goes on past the edge of the editor, in every direction and also outside the window: while the button is held beyond an edge the text keeps scrolling and the selection keeps growing, even when the pointer stops. Before, the selection stopped at the edge, and the same went for a column selection and for dragging a scroll bar or the minimap.
- The card of the git blame stays open when it is clicked or its text is selected, and its message and hash can be copied. It closes on a click outside it, on Escape, or when the focus goes elsewhere. Before, a click on the card closed it at once.
- A mixin called outside any rule in a Less file, `#ns > .mixin();` or `#ns.mixin();`, is read and colored as it is inside a rule, and the formatter keeps writing it as it writes one inside a rule.
- In a Svelte file, `then` and `catch` of `{#await promise then value}` are keywords and what they bind is a variable, and in `{#each items as item, i (item.id)}` the index is a variable like the item, where it was read as a call of the key. A language's highlight and injection queries can now narrow a pattern to part of a node's text with `highlight.match` and `injection.match`.
- The preview of an Emmet abbreviation, and of a snippet, in the panel of the completion list is indented with the indentation of the file, as the text is when it goes in, in place of wide tabs.

## [1.3.0] - 2026-12-08

Emmet built in, font ligatures and pinned tabs: abbreviations that expand in markup and stylesheets, ligatures in the editor and the terminal with a caret that can sit inside them, links in the text that open with Ctrl+click, TypeScript 7 and PowerShell served by their own language servers, stylesheet completion that describes every property, `vireo <folder>` that reuses the window, and colors filled in across Vue, Svelte, Less and six more languages.

### Added
- Links in the text of any file can be followed: with Ctrl (Cmd on macOS) held, web addresses, `file://` and `mailto:` addresses and file paths in comments, strings and Markdown are underlined under the pointer, with the tip Follow link (Ctrl+click), and Ctrl+click opens them the way every link opens (`workbench.open_links`). A path such as `src/main.rs:12:5`, absolute or relative to the open folders or to the document, opens the file at that line and column, and is a link only when the file exists. Ctrl+click off the text of a link still goes to the definition.
- Tabs can be pinned: Pin Tab and Unpin Tab in the right-click menu of a tab (Pin 3 Tabs for several picked together), Tabs: Pin/Unpin Tab in the command palette and Ctrl+K Ctrl+P. A pinned tab moves to the start of its editor group, shows a pin in place of the close button, and by default is compact, only its icon, with its name in the tip; `workbench.pinned_tab_size` set to `normal` keeps the name. Close Others, Close to the Right, Close Saved and Close All leave pinned tabs open, a pinned tab can be dragged among the pinned ones only and nothing is dropped among them, pinned tabs sit outside tab groups, and pins come back with the session. It works in the strip, with wrapped rows, and in the list of tabs down the side.
- TypeScript 7, the native port, has its language server: JavaScript, TypeScript and TSX files get completion, hover and diagnostics from the TypeScript of the project (`node_modules/typescript` of version 7 or `@typescript/native-preview`) or, without one, from `tsgo` or a global `typescript` of version 7. `typescript-language-server` is still used for a project with an older TypeScript, and when no server can be started a notification says what is missing and how to install one, instead of nothing happening.
- PowerShell has its language server: PowerShell Editor Services, started through `pwsh` (or Windows PowerShell) from an unpacked release found in the usual places or at the folder named by `editor.powershell_editor_services`. PowerShell files get diagnostics, hover, completion and Format Document from the server, and a notification says how to install it when it is missing. In a restricted folder it is held back only when the folder's `PSScriptAnalyzerSettings.psd1` names custom rules, which would run the project's code.
- `editor.font_ligatures` and `terminal.font_ligatures` set whether a font with ligatures (Fira Code, JetBrains Mono, Cascadia Code) draws `=>` or `!==` as one shape: `true` (the default), `false`, or the OpenType features to turn on, such as `"'calt', 'ss01'"`. Both are on the Editor and Terminal pages of the settings editor. The code in popups and the diff view follows the editor's setting.
- Emmet, built in and written for Vireo, with no tool to install: abbreviations of markup (`ul>li*3`, `.box#main`, `a:link`, `input:email`, `lorem20`, `!`; ids, classes, nesting, siblings, climbing, groups, repeats, numbering, text, attributes, implicit tags) and of style rules (`m10`, `p10-20`, `w100p`, `bgc#fff`, `pos:a`, `dib`, `df`, `jcc`, `aic`, `!` for important) expand in HTML, Vue, Svelte, XML, JSX, TSX, CSS, SCSS, Sass and Less. The abbreviation is the first item of the completion list, with what it expands to in the panel and a preview that follows each character typed, and Tab expands the one before the cursor. It is not offered inside strings, comments or attribute values, nor for plain words. The text goes in as a snippet whose places Tab visits, in the indentation of the file.
- Commands Expand Abbreviation, Wrap with Abbreviation…, Balance Outward, Balance Inward, Go to Matching Pair and Remove Tag, in the Edit menu under Emmet and in the command palette, and the settings `emmet.enabled`, `emmet.trigger_on_tab` and `emmet.languages` (a page of its own in the settings editor).
- The details panel of a stylesheet property says in a line what it does and shows the syntax its value is written in, such as `[ <length-percentage> | auto ]{1,4}` for `margin`, for every property the completion knows.
- A color in the completion list has its swatch in place of the icon, and in the details panel: the named colors of a stylesheet and the variables and constants whose value is a color (`#3b82f6`, `rgb()`, `hsl()` or a name), in the list of values of a property and wherever they are offered.

### Changed
- Links in the terminal's output also take `mailto:` addresses, and the detection is shared with the editor in a crate of its own.
- The JSON view of the New and Edit Connection card is an editor of its own, with the colors of the theme, line numbers and undo, and Escape still leaves the card. Its text is checked as before and a password or passphrase is still never shown in it.
- `vireo -n <folder>` (`--new-window`) opens the folder or file in a new window of the running Vireo, and `vireo -r <folder>` (`--reuse-window`) puts the folder in the window used last whatever `window.open_folders_in_new_window` says. Both are in `vireo --help`.
- `vireo <folder>` while Vireo is running opens the folder as File > Open Folder does: in place of the folder of the window used last, after the question about files that are not saved, or in a new window when `window.open_folders_in_new_window` is `on`. Before, it always opened a new window. A folder that a window has open already still brings that window forward.

### Fixed
- Step Out of a Kotlin coroutine that nothing waits for on its own thread, such as a `launch` on another dispatcher that the code after it joins, stops in the code that goes on, on whichever thread it runs, and no longer lets the program run on past it.
- Vue and Svelte templates are colored more completely: the brackets of a dynamic argument (`:[name]`) and the quotes of a directive in Vue, and in Svelte `{:else if}`, `{@const}` and the names of snippets, which were left plain or taken for types.
- Less reads `@{interpolation}` wherever it is written: in strings and `url()`s, as a value, in property names, in ids (`#@{id}`), in attribute selectors and after `&` (`&-@{state}`), and colors it as a variable. It also reads the format function `%("%d", @a)`, groups with a sign such as `-(@gap / 2)`, and a last declaration with an interpolated name, which were errors that spoiled the colors after them.
- PHP colors its operators, brackets and delimiters, `$_SERVER` and the other variables written in capitals, and the code inside strings; PowerShell the keys of hash tables, the named arguments of attributes, assignments and the pipeline, and no longer colors a range such as `1..$count` as a command; Swift the cases of an enum as constants and no longer a `_` as a string; Dart names that start with a capital letter as types; C# type parameters and enum members, and `not`, `and` and `or` in patterns; SQL `UNIQUE`, `CHECK` and `CASCADE` as keywords, with the names and columns of indexes.
- The caret, a selection and a click in a ligature that is one glyph for several characters land between the characters, where they used to jump to its end.
- The list in the Restricted mode card, and in any dialog with a list, shows every line whole instead of squeezing the last ones until their text is cut off.

## [1.2.0] - 2026-12-08

Thirteen more languages and a hover that says more: PHP, C#, Ruby, SQL, PowerShell, Dart, Swift, Vue, Svelte, SCSS, Sass and Less with their own colors, comments and outline, stylesheets and HTML that complete without a language server, an auto save of your own pace that never formats, folders that open in the window you are in, and a connection card laid out anew with a JSON view.

### Added
- Nine more languages with their own grammar, colors, comments and structure: PHP (with HTML outside its tags and the code in heredocs), C#, Ruby, SQL, PowerShell, Dart, Swift, Vue and Svelte, whose `<script>` and `<style>` blocks are colored as the languages they hold. Each is found by its extensions, file names and shebang, has the comment tokens that Toggle Comment uses, folds, shows its declarations in the outline, and is a built-in extension that can be switched off. Ruby also indents the lines inside its blocks.
- Language servers for the new languages, found on the `PATH` with a hint on how to install them when they are not: phpactor or intelephense for PHP, csharp-ls or OmniSharp for C#, ruby-lsp or solargraph for Ruby, sqls for SQL, `dart language-server` for Dart, sourcekit-lsp for Swift, vue-language-server for Vue and svelteserver for Svelte, and kotlin-lsp, docker-langserver and lemminx for Kotlin, Dockerfiles and XML. In a restricted folder those that build or load the project (C#, Ruby, Swift, Kotlin, Vue, Svelte and a Dart project with analyzer plugins) are held back, as Java's already was.
- With no language server for a file, the completion list offers the words the language reserves and the words of the file near the cursor, instead of nothing. Markdown and plain text are left as they were, and so are the stylesheet languages and HTML, which complete from tables of their own.
- SQL is formatted by Vireo itself, on its own thread and without a tool installed; a result that has other words than the text is dropped.
- Files of languages Vireo does not format itself are formatted by the tool of the language when it is installed, in the project or on the `PATH`, after the language server: `mago` or `php-cs-fixer` for PHP, `dart format` for Dart, `rubocop` or `standardrb` for Ruby, `swift-format` for Swift, `ruff` or `black` for Python, `stylua` for Lua and Luau and `shfmt` for shell scripts. A restricted folder does not run those that run its code (`rubocop`, `standardrb`, `php-cs-fixer`), and a language without a tool says which to install.
- The outline, the breadcrumbs and Go to Symbol list the symbols of a file with no language server in Rust, Python, Go, JavaScript, TypeScript, TSX, Java, Kotlin, C, C++, Lua, Luau, Bash, Makefiles, INI, TOML and Markdown (its headings), by the structure of the file.
- Auto Save has two modes more and a delay of your own: `files.auto_save` is `after_delay`, `on_focus_change` (when the editor loses the focus to another tab, split or panel, and when the window is left) or the new `on_window_change` (only when the window is left for another window or program), and `files.auto_save_delay` sets the wait of `after_delay` in seconds, a second by default, from 0.5 to 600. Each edit starts the wait again. Both are on the Files page of the settings editor.
- A recent folder on the welcome page opens in a new window with Ctrl+click (Cmd on macOS) or with the button that shows under the pointer on its row.
- The popup of a hover offers to go to the definition at its foot: a button, Go to definition, and the place it leads to, such as `src/lib.ts:12`, which is a link of its own. A language server tells where the symbol is defined, and without one the popup finds it in the same file when it can. A word on its own declaration is offered nothing.
- A hover sets out the tags of a documentation comment: the parameters as a list under their own heading, what is returned and thrown, `@see`, an example with its code, and a note that the symbol is deprecated. It does for what a language server writes as for the comments of the file itself.
- A connection can be shown as JSON text and edited there: the New and Edit Connection card has a Form and JSON switch in its heading, the text and the fields read and write the same connection both ways, and what is wrong with the text is said with its line and column. Testing the connection works from either view. A password or a key passphrase is never in the text, which says `<stored in keychain>` in its place; one written there goes to the keychain when the connection is saved or tested and is taken out of the text.
- A window on a saved connection can be given a color, which is kept with the connection: the pill beside the folder's name in the title bar and the Window Accent menu work for a folder on a host as they do for one on this computer.
- SCSS, Sass (the indented syntax) and Less are languages of their own, with grammars that read their variables, mixins, guards, interpolation, placeholders and `@use` modules, so each is colored as what it is. Classes, ids, tags, pseudo-classes, properties, custom properties, numbers with their units, colors, functions and at-rules each have a color of their own in every stylesheet language and in `<style>` blocks, `//` comments are comments in SCSS, Sass and Less and not in CSS, and rules, mixins, functions and variables are in the outline and fold.
- CSS, SCSS, Sass, Less and HTML complete without a language server: property names, the keywords, colors and units of each property, at-rules, pseudo-classes and pseudo-elements, the custom properties of the file inside `var()`, the variables, mixins and functions of SCSS and Sass, the variables and mixins of Less, and in HTML the elements, attributes, the words an attribute takes, the classes and ids of the page, character references and closing tags, with `<style>` blocks and `style` attributes completed as CSS. When a language server answers as well, what it names is listed once, as the server wrote it.
- Sass files, `.sass`, are formatted: the tree that their indentation draws is kept and written again with the indent unit, the spaces at the ends of lines and the runs of blank lines are cut, and the colon of a declaration is followed by one space.
- SCSS and Less files are served by the CSS language server, as CSS files are, when it is installed.

### Changed
- Vue and Svelte files are no longer read as HTML: they have their own languages, so a component is colored, folded and formatted as one.
- When two patterns of an outline query find the same node, the one written first decides what it is, where the one found first by the parser did.
- The guard of a Less mixin or rule is formatted with a space on each side of its comparisons: `when (@a >= 5)` where `when (@a>=5)` was left as written.
- Opening a folder (Open Folder, a recent folder, a folder dropped on the window, a folder on a remote host or a repository just cloned) now replaces the folder of the window you are in, after asking, as Save, Don't Save and Cancel, about files that are not saved. Before, a window with a folder opened it in a new one; Open Folder in New Window and `window.open_folders_in_new_window` set to `on` still do. A window without a folder just takes it.
- Files that save themselves are written as they are: auto save no longer formats, trims whitespace or adds a final line break, which belong to a save you ask for. A failed auto save shows one notice for the file rather than a card that waits for a click, and closing the window or opening another folder saves what was waiting to be saved instead of asking about it.
- `on_focus_change` still saves when the window is left, and now when the editor loses the focus inside the window as well.
- A hover without a language server, or one that does not answer, now shows every declaration of the file, not only those with a comment above them: the declaration itself, without its documentation. A list, an object or a call that goes on over several lines is shown as its first line closed off, `export const kinds = [ … ]`, in place of a line that breaks off.
- While a language server is still loading, the hover popup opens after a moment with what the source says and is filled in by the server's answer when it comes.
- The New and Edit Connection card is laid out in sections that fit without scrolling: Connection (name, type, host and port on one row, user), Sign in (only the fields of the method chosen, with the password and passphrase shown on request), Folder to open, and a folded Advanced section for jump hosts, group, color and notes. What is wrong with a field is said under it as soon as it has been looked at, and what Test Connection finds is shown in the same strip as its button.
- Changing the folder to open of a connection that is open in the window now opens that folder over the same connection, without connecting again, and keeps the open files. Changing how the machine is reached (host, port, user, sign-in, jump hosts or type) offers to reconnect.

### Fixed
- A hover asked of rust-analyzer while it was indexing, or just after a keystroke, showed nothing: the server answers such a request that its text changed, which Vireo took for no answer. It asks again a few times now.
- The hover of a word inside a long diagnostic described the first word of the diagnostic. It describes the word under the pointer.
- A hover whose answer was empty no longer leaves the popup blank when the source has something to say.
- The pill that adds a color to a window no longer disappears when the pointer moves toward it: it shows while the pointer is anywhere on the folder's name or on the pill, and stays a moment after, so it can be reached. It was drawn outside the name and shown only while the pointer was on the name itself. It now appears in windows on a host too.
- A request tab that comes back with the session is sent with the variables its `.http` file declares and the environments beside the file again, as when it is opened from the file; before, `{{host}}` and the like stayed unfilled until it was.

### Security

- `serde_json` is 1.0.157 and Wasmtime 48.0.11, which close RUSTSEC-2026-0649, -0650 and -0659 in reading JSON and RUSTSEC-2026-0633 to -0637 and the other advisories of Wasmtime and Cranelift that the language packs' runtime was open to.

## [1.1.0] - 2026-12-03

More themes and tabs that fit the way you work: GitHub, High Contrast, Catppuccin, One and Dracula, tab sizing and tabs on several rows, a tab bar that lines up with the sidebar, what Vireo ships listed as built-in extensions, and a `vireo` command that answers in a terminal on Windows.

### Added

- Tab Overflow, `workbench.tab_overflow`: `wrap` continues the tabs of a strip on more rows, and the strip grows to hold them, in place of scrolling them sideways (`scroll`, the default). A tab group stays whole in one row when it fits in one, the first row lines up with the sidebar's header, and tabs are dragged and dropped across the rows.
- Tab Sizing, `workbench.tab_sizing`, sets how wide the tabs of a strip are, in every editor group and split and at once: `fit` (the default, as wide as the name), `fixed` (all the same width, `workbench.tab_fixed_width`, with names that do not fit cut off by an ellipsis) or `shrink` (as wide as the name until the row is full, then all narrower together down to `workbench.tab_min_width`, and only then does the row scroll). A tab that is cut short shows its name whole in a tip, and its dot and close button are never cut off.
- Two bundled color themes, GitHub Light and GitHub Dark, in the colors of GitHub's interface and code view: the window, the editor, the syntax, the terminal's sixteen colors, the file icons, merge conflicts and the commit graph all follow Primer's palette, and both are opaque so the colors are exactly GitHub's. Choose them with Preferences: Color Theme. The palette is credited in the licenses that ship with Vireo.
- Two bundled themes for reading in poor light or with low vision, High Contrast Dark and High Contrast Light, designed for Vireo: black on white or white on black, with text, code and the terminal's colors at 7:1 or more against the editor, a border between every part of the window, a focus ring in a color of its own, and a current line, a selection and an active tab that stand out by more than a tint. They are the built-in extension *High Contrast Themes*.
- Four bundled themes in the colors of the Catppuccin palette, Catppuccin Latte, Catppuccin Frappé, Catppuccin Macchiato and Catppuccin Mocha, mapped to the interface, the code and the terminal as Catppuccin's style guide says. A color that is too faint to read on a flavor's canvas (3:1 for icons and graph lines, 4.5:1 for text) is moved along its lightness until it reads, which touches most of Latte's accents, and each theme file says what changed. They are the built-in extension *Catppuccin Themes*, and the palette is credited in the licenses that ship with Vireo.
- Two bundled themes in the colors of Atom's One themes, One Dark and One Light, which take the syntax colors of one-dark-syntax and one-light-syntax and the interface colors of one-dark-ui and one-light-ui; a color too faint to read on the editor is moved along its lightness until it reads, which touches most of One Light's, and each theme file says what changed. They are the built-in extension *One Themes*, and the colors are credited in the licenses that ship with Vireo.
- A bundled Dracula theme in the colors of the Dracula specification: the palette, the ANSI colors, the interface and the choice of color for each kind of code text are its own, and the few colors too faint to read on its canvas are lifted until they do, as the header of the theme file lists. It is the built-in extension *Dracula Theme*, and the colors are credited in the licenses that ship with Vireo.
- Themes can style Markdown and finer kinds of code text on their own: ten classes join the thirteen of the `[syntax]` table, `heading`, `link`, `link_url`, `emphasis`, `strong`, `code`, `quote`, `string_escape`, `regex` and `comment_doc`, and each can be bold or italic as well as colored. A class a theme leaves out is drawn as the class that colored the same text before (a heading as a keyword, a link as a function), so existing themes and your own look as they did. Documentation comments, the escapes in strings, regular expressions in JavaScript and TypeScript, and the quoted passages of Markdown are told apart too, and the theme schema lists every class. See Themes in the user guide.
- Go tests that are debugged from the Testing view now show in the tree as passed or failed as the test binary prints them, as Rust tests do, and `buildFlags` is completed and checked in `.vireo/launch.json` for Delve.
- `vireo --help` (and `-h`) prints how the command is used.
- The portable zip for Windows carries the `vireo` command too, as `bin\vireo.exe`: add that folder to the `PATH` to use it from a terminal.
- What Vireo ships is listed in the Extensions view as built-in extensions: one for each language or family of languages (Rust, Python, JavaScript and TypeScript, HTML and CSS and so on), one for the Vireo themes, one for the GitHub themes and one for each icon theme. A *Built-in* section after the installed extensions stays folded until it is opened or a search matches, and `@builtin` in the filter lists only those. A page says what each holds (languages with their files and names, grammars, queries, language servers, themes) and which provider is in use, and Disable and Enable apply at once and are remembered with the other extensions in `extensions.json`. A language that is off opens its files as plain text; a theme that is off leaves the picker, and if it was showing, the default for the appearance of the system shows and a notice says so. The default themes and icons cannot be switched off. Nothing is read at startup for any of it: the grammars stay compiled in.

### Changed

- The header of the sidebar and the tab bar next to it are drawn from one height, so their lines meet in one line across the window and their text sits on one baseline, at every zoom and screen scale, with the view switcher in the header as well. A pill tab has the same room above it, below it, before it and between neighbors, which also holds for tab group capsules and the pill row of the bottom panel.
- On Windows the `vireo` command of a terminal is a small console program, `bin\vireo.exe`, in place of the batch file `bin\vireo.cmd`. Vireo itself is a window program, which a shell neither waits for nor reads, so `vireo --version > version.txt`, `vireo --version | findstr 1` and the output of `vireo ext` and `vireo update` reached nothing, and a script could not see their exit codes. The command now runs what answers in text (`--version`, `--help`, `ext`, `update`, and an option it does not know, with the reason) with the terminal's input, output and exit code, and starts Vireo in the background, as before, for a file, a folder or a web address. `--foreground` and `--startup-time` keep it in the terminal until Vireo ends. Installing or updating over an earlier release removes the batch file.
- An extension that brings a grammar of its own for a language Vireo has now replaces the built-in grammar and queries, which are written for the built-in grammar; before, its queries were added to them and could not compile. Without a grammar it still adds its files and queries to the language. An extension whose id is that of a built-in extension is refused.

### Fixed

- The tabs of the bottom panel give up width and end their labels in an ellipsis before any of them goes behind the chevron, and the shells of the terminal no longer squeeze them out of a narrow panel.
- In a sidebar at its narrowest, the filters of the Requests view and the button of an empty view end their labels in an ellipsis instead of running into each other or past the edge.
- The note of an empty Installed list in the Extensions view no longer overlaps the Built-in header.

## [1.0.1] - 2026-12-03

The Linux files of 1.0.0, which did not come out with it.

### Fixed

- The Debian package and the Linux archive are published again: 1.0.0 went out without them, since its package did not list the C++ runtime that the program needs among its dependencies, and the release refused it. A release is now published only when the files of every system are ready.

## [1.0.0] - 2026-12-03

The first stable release, for Windows, Linux and macOS: an installer and a portable zip for Windows, a Debian package and an archive for Linux, and a disk image for macOS. Every copy updates itself from now on, whichever way it was installed, including copies of 0.29.0.

### Added

- The browser tab, the device preview and the web pages of extensions on macOS and Linux. macOS shows them with the system's WKWebView in a view of the window; Linux with WebKitGTK 4.1 on Wayland and X11 alike: the page is drawn into memory and the interface paints it, since a Wayland window cannot hold another one, so menus, toasts and dialogs lie over it as over anything else and a page that is still costs nothing. Vireo still starts without WebKitGTK: its libraries are opened when the first page is, and the page says what to install. Where the page is a window, the pages are cut where menus, toasts and the palette open over them; they follow the theme, and a panel's bridge, its files and its rules are those of Windows; the pretend server of a panel is `vireo-ext://` there. The device preview changes the size and the user agent there, not touch or density (DPR).
- A Debian package for Linux, `Vireo-<version>-amd64.deb`: `sudo apt install ./Vireo-<version>-amd64.deb` installs the program in `/usr/bin` with its menu entry, icons and licenses, and brings the libraries it needs. The archive stays for other distributions.
- A disk image for macOS, `Vireo-<version>-macos-arm64.dmg` (`-x64` for Intel), with `Vireo.app` and a link to Applications to drag it onto. The zip stays beside it.
- Shell Command: Install 'vireo' in PATH and Uninstall 'vireo' from PATH on macOS, so `vireo .` works from a terminal. It writes to `/usr/local/bin`, or to `~/.local/bin` when that is on the `PATH`, and asks for an administrator's password only when neither can be written.
- `vireo .` gives the terminal back at once on Linux and macOS, as it does on Windows: a release build started from a terminal runs in the background. `--foreground` keeps it in the terminal.
- A manual page for the Linux package and archive: `man vireo`.
- `vireo <web address>` opens the page in a browser tab, in the running Vireo or in a new one: `vireo http://localhost:5173`, or `vireo . http://localhost:5173` for a folder and its page.
- `vireo update`: looks for a newer version, downloads it, checks it and installs it from a terminal, with the same steps as the window (`--check` only looks). Its exit codes are documented in the user guide, for scripts and CI.
- The release publishes `feed-2.json`, which lists the files of every system, beside `feed.json`, which lists the Windows files only: copies of 0.29.0 read nothing else and fail on a kind of file they do not know, so they go on being offered updates. The reader of the new feed skips fields, kinds of file and platforms it does not know.
- The update prompt says "Vireo <version> is ready" with Restart to Update, Later and Release Notes once the download is done, so the restart is instant. Later brings it back at the next start and once a day, never more. The title bar pill shows the download's progress, and "Update failed" with a Retry button. An update that failed is told at the next start.
- A copy of the Debian package installs updates with the system's package tools, which ask for permission with the desktop's own dialog (`pkexec`), or `sudo` in a terminal, instead of opening the installer; without them the toast gives the command.
- A macOS application that is read-only or runs from a temporary place (macOS runs an application opened from the download that way) is told to move to Applications once.
- A continuous check, `update-check.yml`, installs the older build of every kind of copy on a Windows, a Linux and a macOS runner, updates it from a feed served on the machine, and checks the version, the settings and that a damaged, truncated or wrongly signed download is refused. The release workflow runs it before publishing.
- Vireo updates itself on Linux and macOS as it does on Windows. A build that failed is only missing from the feed. A Linux copy that `install.sh` put in a folder you may write replaces its program with the one of the new archive in one move and starts it again; a macOS application swaps its bundle for the new one and opens it; both keep the old files until the swap is done and put them back if anything fails, and the new program has to say its version before it takes the old one's place. Moving the update host takes one address: see Moving the update host in CONTRIBUTING.md.

### Fixed

- `vireo --version`, `vireo ext ...` and `vireo update` answer in the terminal that ran them on Windows, before the next prompt and with their exit code: the `vireo` command waits for them instead of starting the program on its own, where the answer came after the prompt or not at all.
- Restart to Update and Retry in the update toast did nothing until the window had been clicked.
- Downloaded updates were left in the temporary folder; Vireo and `vireo update` now remove those it no longer needs.
- An update check that cannot reach the server says so in plain words and offers Retry, instead of showing the system's error.
- Release Notes is offered only when the release has notes.
- The first message of an extension's web page could be lost when the page loaded before the extension's script had started, leaving the page waiting for an answer.

## [0.29.0] - 2026-12-02

The extension platform, and a large set of tools built into the editor.

### Added

- Extensions can now do most of what the editor does. Extension API version 1 is documented in [docs/extensions](docs/extensions/README.md) and in the [API reference](crates/extensions/README.md).
- Extension views: sidebar and panel views written in Luau as a tree of elements, with header tools, badges and rows between the lines of an editor (inline previews, code lenses, inline suggestions).
- Extension pages, web panels and custom editors, with undo, file changes and restore for the documents they edit. Pages and web panels follow the window zoom and work in remote folders.
- Language features from extensions: completion, hover, diagnostics, formatting and more, merged with what language servers answer. Languages can also choose how typing pairs brackets and indents.
- Language packs: an extension can add a language with a WebAssembly tree-sitter grammar, its queries, snippets and file icons. `vireo ext check` and `vireo ext new` know how to check and scaffold one.
- Extension debuggers and test providers, an activity monitor that shows what each extension costs, and an API for files, terminals, tasks, git, timers, explorer marks and storage behind permissions that are shown in plain words.
- An extension manager in the sidebar, and `vireo ext new`, `check`, `pack` and `publish` for authors, and `vireo ext keygen`, `yank`, `rotate-key` and `registry` for registries. Saving an extension under development reloads it, and its mistakes appear in the Problems panel.
- An extension gallery: registries you host yourself, signed packages, updates that can be turned on per extension, rollback, key rotation and withdrawn versions. Nothing is contacted until a registry is added.
- Luau support in the editor: a manifest schema for extension manifests, and `luau-lsp` as the language server for Luau when it is installed.
- A scratchpad for notes, todo lists and a whiteboard, kept as plain files per user or per project. Notes and drawings can refer to a file and line, and follow it through edits.
- A browser tab built on WebView2, with a responsive-design frame and a ruler.
- Chirp, an HTTP client that works on `.http` files in the repository. It has environments and variables, cookies, proxies and custom certificate authorities, server-sent events, a searchable history, and cURL import and export. Secrets of requests and environments are kept in the system keychain.
- Built-in formatters for JavaScript, TypeScript, CSS, SCSS, Less, HTML, Vue, Svelte, Markdown, JSON, XML, YAML and TOML, including the scripts and styles embedded in markup. They read `.prettierrc`, `biome.json` and `dprint.json`, and can run the project's own `prettier` or `biome` on request.
- A debugger for Java and Kotlin that speaks JDWP directly and needs only a JDK. It builds Maven and Gradle projects, steps through Kotlin coroutines, and debugs tests. Java can also be debugged through the debugger plugin of `jdtls`.
- Saved remote connections with groups, colors and import from `~/.ssh/config`, PuTTY, WinSCP and FileZilla, export to a Vireo file, and reconnecting in place. Passwords and passphrases go to the keychain only.
- Test runners for more tools, each tried against real projects: Vitest, Jest, Mocha, pytest, unittest, Go, .NET, Maven, Gradle, PHPUnit, RSpec, ExUnit and Dart, with the failing line placed in the source.
- The command palette suggests the rest of what is typed, remembers what you use, and runs calculator, conversion and generator tools (hashes, IDs, passwords, colors, cron, CIDR and more).
- A window accent color per folder, bookmarks and comment accents in the editor, and a lightbulb for code actions under the cursor.
- Dropping a file on the editor inserts its path.
- A large file says that it is still being read. Its tab shows a spinner and a small note in the corner of the editor says how big the file is and how much is in ("Loading 1.0 GB · 42%"); you can look around, select and scroll the part that is there meanwhile. A key that would change the text, or a save, says that the file is read-only until it has loaded instead of doing nothing: the note says so for a moment and a save shows a message. When the whole text arrives the note goes away, and the scroll position, the cursors and the width of the line numbers stay as they were. If the rest cannot be read (the file was removed, is not text all through, or cannot be opened), a message says why and offers Retry; the tab stays usable, read-only. Closing the tab stops the reading.
- macOS (Apple silicon and Intel) as a preview, written without a Mac to run it on and checked by CI. The menus are the system's, with an application menu (About, Settings, Hide, Quit) and the Window menu; Cmd+Q, Cmd+H and Cmd+M work as in other applications; the traffic lights sit in the middle of the title bar; files that Finder opens with Vireo, or that are dropped on its icon, open in the running window; fonts of drawings are found in the system's font folders; a copy started from Finder takes the `PATH` of the login shell, so that the tools and language servers the person installed are found. The request tab, the browser, the whiteboard and the lists of extensions use Cmd where the editor does. `cargo xtask dist` builds `Vireo-<version>-macos-arm64.zip` and, with `--target x86_64-apple-darwin`, `-macos-x64.zip`: an application bundle with its icon and version, not signed or notarized yet (the README in the zip says how to open it). macOS does not update itself, and has no browser tab or web pages of extensions yet. See [macOS](docs/user-guide.md#macos).
- Linux (x86_64, X11 and Wayland) as a preview. `cargo xtask dist` builds `Vireo-<version>-x86_64-linux.tar.gz` with the program, a desktop entry, icons and an `install.sh`, and the release workflow publishes it beside the Windows files. Linux does not update itself: it tells you when a newer version is out. The browser tab and the web pages of extensions are not available there yet. See [Linux](docs/user-guide.md#linux).
- Fonts of drawings and turned text are found through fontconfig on Unix.
- The tabs of files on a remote host are kept in the session. A window that comes back before the host is connected shows a page in each of them, with the name of the host and a button to connect, and why when the host could not be reached; the file is read into the tab once the connection is up, with the cursors and scroll it had.
- Tab and Shift+Tab move into the controls of a widget between the lines of an editor, through them and back out.

### Changed

- One control design system for fields, buttons, menus and popovers, with one popover surface for menus, tips and editor popups. Dialogs have a calm scrim in the tones of the theme and toasts are quieter.
- Sidebar views, the welcome page with recent projects, and the title bar were reworked, and rows drop what is secondary in a narrow sidebar. Tree indent guides, scrollbar gutters and loading states are drawn the same way everywhere.
- The editor area keeps a least width beside a wide sidebar, and the status bar drops its entries by rank in a narrow window.
- Faster: large files are colored where they are looked at, the search index is read and filed behind the window, the parser stops at 4 MiB, long Markdown previews draw only the blocks near the view, and blinking carets and spinners redraw only what changed.
- Remote hosts are named "Remote" throughout, and the host shows in the status bar.
- A test run that is stopped, an extension's `process.run` that times out and a debug adapter that has to be killed now end the programs they started as well, on Unix.
- CI also builds, lints and tests on Ubuntu and macOS, and the `CI` check requires both.
- Release builds keep their symbols in `vireo.pdb`, which is published as `Vireo-<version>-x64-symbols.zip` and, placed beside `vireo.exe`, makes the backtraces in `crash.log` readable. A crash log without it says where to get it.
- `vireo.process.run` starts programs in the home folder when only folders of other machines are open, and refuses a `cwd` on another machine.
- Restricted mode now covers the rest of what a folder can run. Language servers start in a safe mode (rust-analyzer without build scripts, procedural macros and check on save, TypeScript with its own `tsserver`, pylsp without the plugins that run project configuration) and the ones that have none are not started; the status bar says which. Git runs without the repository's hooks and the programs its configuration names. Cargo is not asked about the project, and a `prettier.config.js` is not run, until the folder is trusted.
- A trusted folder may set `format.formatter`, `terminal.shell` and the other keys that run programs in its own `.vireo/settings.json`.
- Keep Restricted is remembered for the folder, and Settings, Security lists the folders to forget.

### Fixed

- Many fixes to zoom: the gutter and its marks, selection handles, the title bar and tree guides scale with the interface at fractional zooms.
- Restored tabs come back in the order they were written, and tabs of a remote file's page are left out of the session.
- The debug toolbar, the values and names in the debug views, and long breakpoint file names fit the room they have.
- A short command on Windows no longer loses the end of its output, and PowerShell options with a dot are quoted.
- Names that differ only in case are the same file on macOS as on Windows in the local history, the whiteboard's references and the paths of dropped files.
- The crash log no longer says that `vireo.pdb` is missing on systems that have no such file.
- Widgets follow the size of the editor text, and keys typed in their fields no longer reach the document: Enter, Copy and the like stay in the field.
- The pill tabs of the bottom panel shrink with an ellipsis and a tip, and the shells of the terminal give way before the tabs do.
- The terminal shell that comes back with the layout moves to the host when the window opens a folder on one.
- Terminal output printed just before a shell ends is no longer lost on a busy machine.
## [0.28.0] - 2026-11-25

### Added

- Several folders in one window (multi-root workspaces), and several windows in one Vireo. Settings can be set per folder, per language and with an `.editorconfig`, and settings profiles can be imported and exported.
- A debugger: Run and Debug, breakpoints (conditional, counted, logpoints), a debug console and variable views over the Debug Adapter Protocol, with debugpy, CodeLLDB and js-debug. Breakpoints stop on exceptions, and programs a session starts are debugged too.
- Java support: syntax highlighting, and running programs and tests from the gutter.
- A Test Explorer for Cargo, Go, JavaScript, Python and more, one group per tool in a monorepo, with run buttons in the gutter.
- Remote folders gained search, file watching, jump hosts (`ProxyJump`), and programs, language servers, git, tasks and history that run on the host.
- Windows packaging and updates: `cargo xtask dist` makes a portable zip and an installer, and Vireo can check for, download, verify and apply signed updates.
- Local history keeps a copy of a file before a save, reload or discard replaces it. A save no longer overwrites changes another program made.
- Git: a commit graph, stashes, merge conflicts you can settle from the editor, commit details, cherry-pick, revert and reset, clone with progress and a redesigned Source Control panel.
- A unified Go To box for files, symbols, commands, lines and branches, a minimap, box selection, snippets with placeholders and choices, smart paste and code folding commands.
- A menu bar in the title bar, file icons and icon themes, a Spotlight-style palette with tools, a welcome page with first-run setup, an in-window confirmation dialog, a shortcuts editor, back and forward navigation, reopening closed tabs, and tab groups that open as a panel.
- Diagnostics explained in a panel, error lens text after the line, problems read from cargo's JSON, `.env` files that hide their values, and a performance overlay.
- The settings are read forgivingly: a mistake in the JSON is marked at its line and the rest still applies.

### Changed

- Tabs are small pills by default, with a compact strip; the sidebar switches views from a rail. Surfaces are flat, without gradients.
- Every list of the palette shares one fuzzy ranking.

## [0.27.0] - 2026-11-23

### Added

- Tooltips you can point into, select and copy from, and that keep their scrollbar in view.

### Changed

- Rounded tabs, a resizable diff, and a readable file history.
- Hovers wrap code instead of cutting it off.

### Fixed

- The blame card can start a text selection.

## [0.26.0] - 2026-11-23

### Added

- Pill tabs, submenus and a right-click menu in the editor, with Open With and Copy submenus in the file tree.
- Docs of the source itself in hovers, and peeking at a definition while Ctrl is held on a hover.
- A sticky blame card, the `workbench.tab_style` setting, and moving through breadcrumbs with the keyboard.

### Changed

- Tab splits and groups moved into submenus, and several tabs can be dragged together.

### Fixed

- A maximized panel is restored when an editor shows, and the tab strip scrolls only for a tab out of view.

## [0.25.0] - 2026-11-23

### Added

- Tasks with problem matchers, run in terminal sessions, with the Tasks settings page.
- Named tab groups, git blame, inline blame with a commit card, and staging a single hunk.
- Moving between changes and reverting a hunk, and peeking at a change from the gutter.

### Changed

- Performance pass: the index updates in one walk, the session is written on a background thread, folds and inlay hints move through edits in one pass, and searching a file runs in the background.

## [0.24.0] - 2026-11-23

### Added

- Editor groups: split the editor area into groups of tabs, restored with the session.
- Resizing and maximizing the bottom panel, and moving the focus between the sidebar, editor and panel with the keyboard.
- A log of how long each startup step takes.

### Changed

- Performance pass: large files are read off the UI thread, the file index updates on a background thread, and edits inside a line skip folding.

## [0.23.0] - 2026-11-23

### Added

- Sticky scroll, remembered cursors, folds and scroll position of each file, and restoring the window layout at start.
- Configuration profiles, and `VIREO_CONFIG_DIR` to keep configuration elsewhere.
- Shared list rows, tabs and status items.

## [0.22.0] - 2026-11-23

### Added

- Code folding, from the language and from servers.
- Git branches: list, switch, and a branch bar; fetch, pull, push and sync, with automatic background fetch (`git.autofetch`).
- A file's history, with each change opened as a diff.
- Shared form controls.

## [0.21.0] - 2026-11-23

### Added

- A redesigned settings tab grouped by topic, a menu builder with icons and shortcuts, and rich hover content that stays open and can be selected.

### Fixed

- The find bar takes clicks, wheel events stay in the palette, and clickable items show a pointer.

## [0.20.0] - 2026-11-23

### Added

- A settings editor, with a catalogue that describes every setting, and appearance settings for the editor's look: cursor styles and whitespace marks.
- Finding in the terminal, links and paths in terminal output, and terminal settings.

### Fixed

- Settings files that start with a byte order mark are accepted.

## [0.19.0] - 2026-11-23

### Added

- Inlay hints, breadcrumbs, custom key bindings and a list of keyboard shortcuts.

## [0.18.0] - 2026-11-23

### Added

- Highlighting other occurrences of the word, go to symbol in a file or the workspace, and replace in folder.

### Fixed

- Search results are counted by occurrence, and the search field takes the focus the first time.

## [0.17.0] - 2026-11-23

### Added

- Word wrap (Alt+Z), restarting language servers, outlined snippet placeholders, indentation guides, and palette matching of words in any order.

## [0.16.0] - 2026-11-23

### Added

- Shortcuts drawn as key caps, several terminals, moving through snippet tab stops, a diff that scrolls sideways, and the reason a language server stopped.

## [0.15.0] - 2026-11-23

### Added

- An interactive Markdown preview that is selectable, linked and synced with the editor.
- Crash reports written to `crash.log`.

### Fixed

- A crash on columns after wide characters.

## [0.14.1] - 2026-11-22

### Fixed

- Every icon the interface draws is embedded, folder paths drop the verbatim prefix, hover Markdown renders, and lists, menus and status texts were tidied.

## [0.14.0] - 2026-11-22

### Added

- Side-by-side changes, and comparing files with their committed version.

## [0.13.0] - 2026-11-22

### Added

- The Source Control panel: stage, unstage, discard and commit.
- Quick fixes from code actions, and snippet expansion.

## [0.12.0] - 2026-11-22

### Added

- Rename, find references, formatting, signature help, and the Problems panel.

## [0.11.0] - 2026-11-22

### Added

- Find and replace, auto-closing pairs, smart newlines, settings, session restore and auto save.

## [0.10.0] - 2026-11-22

### Added

- Extensions: manifests and the Luau host, themes from extensions, and a theme picker.

## [0.9.0] - 2026-11-22

### Added

- The command palette and context menus, a terminal panel with an emulated terminal, and git status with line changes marked in the gutter.

## [0.8.0] - 2026-11-22

### Added

- A Markdown preview beside the editor.

## [0.7.0] - 2026-11-22

### Added

- Remote folders over SSH and SFTP, through a file system abstraction.

## [0.6.0] - 2026-11-22

### Added

- Language servers: diagnostics, completion and hover.

## [0.5.0] - 2026-11-22

### Added

- Syntax highlighting with tree-sitter.

## [0.4.0] - 2026-11-22

### Added

- Folders, tabs, quick open, and search with fuzzy matching of paths and project text search.

## [0.3.0] - 2026-11-22

### Added

- A single-file editor, GPU-rendered, with multiple cursors.

## [0.2.0] - 2026-11-22

### Added

- The text buffer with grouped undo history, selections and streaming file input and output.

## [0.1.0] - 2026-11-22

### Added

- The application window, themes with inheritance, and live theme reload.

## [0.0.0] - 2026-11-22

### Added

- The workspace, tooling and a startup benchmark.

[Unreleased]: https://github.com/Jchnc/vireo/compare/v1.5.0...HEAD
[1.5.0]: https://github.com/Jchnc/vireo/compare/v1.4.1...v1.5.0
[1.4.1]: https://github.com/Jchnc/vireo/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/Jchnc/vireo/compare/v1.3.0...v1.4.0
[1.3.0]: https://github.com/Jchnc/vireo/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/Jchnc/vireo/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/Jchnc/vireo/compare/v1.0.1...v1.1.0
[1.0.1]: https://github.com/Jchnc/vireo/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/Jchnc/vireo/compare/v0.29.0...v1.0.0
[0.29.0]: https://github.com/Jchnc/vireo/compare/v0.28.0...v0.29.0
[0.28.0]: https://github.com/Jchnc/vireo/compare/v0.27.0...v0.28.0
[0.27.0]: https://github.com/Jchnc/vireo/compare/v0.26.0...v0.27.0
[0.26.0]: https://github.com/Jchnc/vireo/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/Jchnc/vireo/compare/v0.24.0...v0.25.0
[0.24.0]: https://github.com/Jchnc/vireo/compare/v0.23.0...v0.24.0
[0.23.0]: https://github.com/Jchnc/vireo/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/Jchnc/vireo/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/Jchnc/vireo/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/Jchnc/vireo/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/Jchnc/vireo/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/Jchnc/vireo/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/Jchnc/vireo/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/Jchnc/vireo/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/Jchnc/vireo/compare/v0.14.1...v0.15.0
[0.14.1]: https://github.com/Jchnc/vireo/compare/v0.14.0...v0.14.1
[0.14.0]: https://github.com/Jchnc/vireo/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/Jchnc/vireo/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/Jchnc/vireo/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/Jchnc/vireo/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/Jchnc/vireo/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/Jchnc/vireo/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/Jchnc/vireo/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Jchnc/vireo/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Jchnc/vireo/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Jchnc/vireo/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/Jchnc/vireo/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Jchnc/vireo/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Jchnc/vireo/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Jchnc/vireo/compare/v0.0.0...v0.1.0
[0.0.0]: https://github.com/Jchnc/vireo/releases/tag/v0.0.0
