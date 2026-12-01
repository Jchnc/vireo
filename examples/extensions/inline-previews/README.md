# Inline Previews

Shows what a file talks about right between its lines, as widgets:

- **Pictures.** A Markdown image, a CSS `url()` or an HTML `src` that names a PNG,
  JPEG or SVG of the project is shown under its line. Click a picture to see it at
  its own size.
- **Colors.** The line of the cursor gets a swatch for each color written on it
  (`#3366cc`, `#fff`, `#3366cc80`).
- **CSV charts.** Under the header of a `.csv` file, a chart of each of the first
  four columns that hold numbers, with the lowest and the highest value.

**Inline Previews: Toggle Previews** (also in the editor menu) turns all of it
off and on; the settings choose which kinds are shown and how many pictures a file
gets.

The widgets are drawn by Vireo like any view of an extension, but they live in
the text: they take the room they need, move with their line, fold away with it
and follow the zoom. The script only describes them, when the file opens, when
typing pauses and when the cursor moves, and is never asked about one that is out
of sight.

It is a tour of `vireo.decorations.set` with `above` and `below` given an element:
`key` and `height` keep a widget in its place while the text moves and before it
is drawn, `ui.image` shows project files and inline SVG, and `ui.chart` and
`ui.columns` lay the charts out.
