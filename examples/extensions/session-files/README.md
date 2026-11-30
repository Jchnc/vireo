# Session Files

A sidebar view of the files you opened or saved in this session, grouped by language, with a pinned section on top.

## Using it

Open **Session Files** from the view rail. Type in the filter to narrow the list, switch *Group by language* off for a flat list, press a row to open the file. Hover a row for its pin button, or right-click it, or press Shift+F10, for *Open*, *Pin* and *Forget*. Ctrl+click or Shift+click selects several files, and the menu then acts on all of them; drag a pinned file onto another to reorder the pins. The count on the view's icon is the number of pinned files, and pins are kept per folder, so they are there the next time you open it.

## What it shows of the API

- `vireo.views.register` with a render function that returns a tree built with `vireo.ui`: a section with actions, a search field, a switch, a tree whose rows have icons, badges, buttons and a context menu, and an empty state.
- `vireo.on("open")` and `vireo.on("save")`, and `view:refresh()` to draw again when a file comes in.
- Lists with `multiple = true`, whose row functions hear the keys of every selected row, and `on_move` to reorder the pins by dragging.
- `vireo.storage.get` and `vireo.storage.set` with the `"workspace"` scope, so the pins survive a restart.
- `view:set_badge` for the count on the rail icon.

The extension starts with Vireo (`activation = ["onStartup"]`), because it has to hear every file that opens, not only the ones after its view is first shown.
