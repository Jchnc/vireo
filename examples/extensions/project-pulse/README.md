# Project Pulse

A dashboard page for the open project. Run **Project Pulse: Project Pulse** from the command palette. It reads up to 600 source files of the project and shows how many there are and how many lines they have, the largest files in a table that sorts by any column, the languages in a bar chart, and the notes (`TODO` and `FIXME`) left in the code. Click a file or a note to open it. **Scan again** reads the project again.

## What it shows of the API

- `[[pages]]` and `vireo.pages.register`, a page that is a tab of the editor area and comes back with the session.
- `vireo.workspace.find_files` and `read_file` for a scan whose results arrive as callbacks, and `page:refresh()` to draw again as they do, with a badge that counts the files read.
- `ui.columns` of `ui.stat`s, `ui.tabs` with a badge, `ui.table` with sortable columns, `ui.chart`, and a `ui.list` for the notes.

It needs no permission: it reads only inside the folders that are open.
