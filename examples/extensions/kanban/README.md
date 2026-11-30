# Kanban

Opens `*.board.json` files as a board: columns of cards that you drag between columns, add, delete and count. Open `welcome.board.json` from this folder to try it.

## Using it

Open a board file as any other. The text editor is one step away: **File: Open With…** lists it next to *Kanban Board*. Drag a card to another place of its column or to another column, and a line shows where it would land; Ctrl+click or Shift+click selects several cards, which move together. Type in the field under a column and press Enter to add a card, use the trash button or the right-click menu to delete one, and add a column with the form at the bottom. Every change marks the tab as unsaved, and Ctrl+S writes the file.

A board file looks like this:

```json
{ "title": "Launch plan", "columns": [
  { "id": "todo", "title": "To do", "cards": [ { "id": "c1", "title": "Write the announcement", "note": "Two paragraphs", "tag": "docs" } ] }
] }
```

## What it shows of the API

- `[[pages]]` and `[[editors]]` with `default = true`, so that the file opens in the page; `page.instance` is the path of the file and each file has a tab of its own.
- `page.document`: `text`, `set_text`, `dirty`, `save` and `revert`, with `vireo.json.decode` and `vireo.json.encode` for the file format.
- Lists with a shared `group` and `on_move`, which hears the list the cards came from, and an empty list that can still be dropped on.
- `ui.columns`, `ui.stat`, `ui.chart`, `ui.form` with a `ui.field` that shows an error, `ui.badge` and `ui.stack`.
