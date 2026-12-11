//! The tables a script builds for the richer elements, checked and turned into nodes.

use std::collections::HashSet;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use mlua::{Error, Result, Table, Value};

use super::{
    Builder, cut, describe, flag, items, join, key_for, opt_table, opt_text, required, tone,
};
use crate::ui::elements::{
    Align, Badge, Cell, Chart, ChartKind, Code, Column, Columns, Field, Form, Height, Image,
    ImageSource, Kbd, Markdown, Num, Series, Sort, Span, Split, SplitSize, Stack, Stat, TabItem,
    Table as TableNode, TableRow, Tabs, TextSpan,
};
use crate::ui::tree::{Node, Text};

/// The most columns a table has.
const MAX_COLUMNS: usize = 64;

/// The most points a series of a chart has.
const MAX_POINTS: usize = 10_000;

/// Most series of a chart. Each one holds its own points, up to `MAX_POINTS`.
const MAX_SERIES: usize = 32;

/// The tallest a chart may be, in pixels at a zoom of one.
const MAX_CHART_HEIGHT: u16 = 1_000;

/// How tall a chart is when its script does not say.
const CHART_HEIGHT: u16 = 160;

/// How tall a spark is.
const SPARK_HEIGHT: u16 = 28;

/// The longest a stack or a form pads or spaces its elements.
const MAX_SPACE: u8 = 64;

/// `value` as a whole number, rounded and kept within what a `u16` holds.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to the range of a u16 first"
)]
fn whole(value: f64) -> u16 {
    value.round().clamp(0.0, f64::from(u16::MAX)) as u16
}

/// A least size for a pane, in pixels.
const DEFAULT_MIN_PANE: u16 = 120;

impl Builder<'_> {
    /// A paragraph: its `content`, or the words, links, badges and keys of its array part.
    pub(super) fn text(&mut self, table: &Table, id: String) -> Result<Text> {
        let content = opt_text(table, "content")?;
        let mut spans = Vec::new();
        if content.is_none() {
            for (index, value) in table.sequence_values::<Value>().enumerate() {
                if let Some(span) = self.span(&value?, &id, index)? {
                    spans.push(span);
                }
            }
        }
        if content.is_none() && spans.is_empty() {
            return Err(Error::runtime(
                "text: `content` must be a string, or give the words and elements of the paragraph",
            ));
        }
        Ok(Text {
            content: cut(&content.unwrap_or_default()),
            spans: merged(spans),
            tone: tone(table)?,
            markdown: flag(table, "markdown")?.unwrap_or(false),
            id,
        })
    }

    /// A piece of a paragraph: words, or an element that has a place among words.
    fn span(&mut self, value: &Value, parent: &str, index: usize) -> Result<Option<Span>> {
        let table = match value {
            Value::Boolean(false) => return Ok(None),
            Value::String(text) => {
                return Ok(Some(Span::Text(TextSpan {
                    text: cut(&text.to_str()?),
                    ..TextSpan::default()
                })));
            }
            Value::Table(table) => table,
            other => {
                return Err(Error::runtime(format!(
                    "a paragraph holds words and the elements `ui.link`, `ui.badge`, `ui.kbd` and \
                     `ui.span`, not a {}",
                    other.type_name()
                )));
            }
        };
        let kind = table.get::<Option<String>>("kind")?.unwrap_or_default();
        let id = join(parent, &key_for(table, &kind, index + 1)?);
        self.count()?;
        Ok(Some(match kind.as_str() {
            "link" => {
                let link = self.link(table, id)?;
                Span::Link {
                    label: link.label,
                    icon: link.icon,
                    disabled: link.disabled,
                    on_click: link.on_click,
                }
            }
            "badge" => Span::Badge(badge(table, id)?),
            "kbd" => Span::Kbd(kbd(table, id)?),
            "span" => Span::Text(TextSpan {
                text: cut(&required(table, "text", "span").or_else(|_| {
                    // The words may be the array part: `ui.span{ "words", bold = true }`.
                    table
                        .get::<Option<String>>(1)?
                        .ok_or_else(|| Error::runtime("span: `text` must be a string"))
                })?),
                bold: flag(table, "bold")?.unwrap_or(false),
                italic: flag(table, "italic")?.unwrap_or(false),
                code: flag(table, "code")?.unwrap_or(false),
                tone: tone(table)?,
            }),
            other => {
                return Err(Error::runtime(format!(
                    "a paragraph holds `ui.link`, `ui.badge`, `ui.kbd` and `ui.span`, not `{other}`"
                )));
            }
        }))
    }

    pub(super) fn markdown(&mut self, table: &Table, id: String) -> Result<Markdown> {
        Ok(Markdown {
            content: cut(&required(table, "content", "markdown")?),
            on_link: self.handler(table, "on_link", &id)?,
            id,
        })
    }

    pub(super) fn table(&mut self, table: &Table, id: String) -> Result<TableNode> {
        let columns = columns(table)?;
        let mut rows = Vec::new();
        let mut keys = HashSet::new();
        for (index, value) in items(table, "rows")?.sequence_values::<Value>().enumerate() {
            let Value::Table(row) = value? else {
                continue;
            };
            self.count()?;
            let key = key_for(&row, "row", index + 1)?;
            if !keys.insert(key.clone()) {
                return Err(Error::runtime(format!(
                    "two rows of a table have the key `{key}`; row keys must differ within a table"
                )));
            }
            let cells = columns
                .iter()
                .map(|column| cell(&row.get::<Value>(column.key.as_str())?))
                .collect::<Result<Vec<_>>>()?;
            rows.push(Arc::new(TableRow {
                key,
                cells,
                tone: tone(&row)?,
            }));
        }
        let height = match table.get::<Value>("height")? {
            Value::Nil => Height::Fit,
            Value::String(text) => match &*text.to_str()? {
                "fit" => Height::Fit,
                "fill" => Height::Fill,
                other => {
                    return Err(Error::runtime(format!(
                        "table `height` is a number of pixels, \"fit\" or \"fill\", not `{other}`"
                    )));
                }
            },
            Value::Integer(_) | Value::Number(_) => {
                let pixels: f64 = table.get("height")?;
                Height::Pixels(whole(pixels.clamp(40.0, 10_000.0)))
            }
            other => {
                return Err(Error::runtime(format!(
                    "table `height` is a number of pixels, \"fit\" or \"fill\", not a {}",
                    describe(&other)
                )));
            }
        };
        let sort = match opt_table(table, "sort")? {
            Some(sort) => {
                let column = required(&sort, "column", "table sort")?;
                if !columns.iter().any(|known| known.key == column) {
                    return Err(Error::runtime(format!(
                        "table sort: there is no column `{column}`"
                    )));
                }
                Some(Sort {
                    column,
                    descending: flag(&sort, "descending")?.unwrap_or(false),
                })
            }
            None => None,
        };
        let menu = self.menu(table, &id)?;
        Ok(TableNode {
            selected: opt_text(table, "selected")?,
            multiple: flag(table, "multiple")?.unwrap_or(false),
            empty: opt_text(table, "empty")?,
            on_select: self.handler(table, "on_select", &id)?,
            on_click: self.handler(table, "on_click", &id)?,
            on_sort: self.handler(table, "on_sort", &id)?,
            columns,
            rows,
            sort,
            height,
            menu,
            id,
        })
    }

    pub(super) fn tabs(&mut self, table: &Table, id: String, depth: usize) -> Result<Tabs> {
        let mut tabs = Vec::new();
        let mut keys = HashSet::new();
        let list = opt_table(table, "tabs")?.unwrap_or_else(|| table.clone());
        for (index, value) in list.sequence_values::<Table>().enumerate() {
            self.count()?;
            let tab = value?;
            let key = key_for(&tab, "tab", index + 1)?;
            if !keys.insert(key.clone()) {
                return Err(Error::runtime(format!("two tabs have the key `{key}`")));
            }
            let owner = join(&id, &key);
            let content = match tab.get::<Value>("content")? {
                Value::Nil => Vec::new(),
                value @ Value::Table(_) => self.children_of(&value, &owner, depth)?,
                other => {
                    return Err(Error::runtime(format!(
                        "tab `{key}`: `content` must be an element or a table of them, not a {}",
                        describe(&other)
                    )));
                }
            };
            tabs.push(TabItem {
                label: required(&tab, "label", "tab")?,
                icon: opt_text(&tab, "icon")?,
                badge: opt_text(&tab, "badge")?,
                children: content,
                key,
            });
        }
        Ok(Tabs {
            selected: opt_text(table, "selected")?,
            on_change: self.handler(table, "on_change", &id)?,
            tabs,
            id,
        })
    }

    pub(super) fn stack(&mut self, table: &Table, id: String, depth: usize) -> Result<Stack> {
        let horizontal = flag(table, "horizontal")?.unwrap_or(false);
        // A line of elements is centered across by default, as a toolbar is; a column starts.
        let across = if table.contains_key("align")? {
            align(table, "align")?
        } else if horizontal {
            Align::Center
        } else {
            Align::Start
        };
        Ok(Stack {
            horizontal,
            gap: space(table, "gap", 8)?,
            padding: space(table, "padding", 0)?,
            align: across,
            wrap: flag(table, "wrap")?.unwrap_or(false),
            children: self.elements(&items(table, "children")?, &id, depth + 1)?,
            id,
        })
    }

    pub(super) fn columns(&mut self, table: &Table, id: String, depth: usize) -> Result<Columns> {
        let mut weights = Vec::new();
        if let Some(list) = opt_table(table, "weights")? {
            for weight in list.sequence_values::<f64>() {
                let weight = weight?;
                if !(weight >= 1.0 && weight <= f64::from(u16::MAX)) {
                    return Err(Error::runtime(
                        "columns `weights` are whole numbers from 1: how much of the width each takes",
                    ));
                }
                weights.push(whole(weight));
            }
        }
        Ok(Columns {
            gap: space(table, "gap", 16)?,
            children: self.elements(&items(table, "children")?, &id, depth + 1)?,
            weights,
            id,
        })
    }

    pub(super) fn split(&mut self, table: &Table, id: String, depth: usize) -> Result<Split> {
        let horizontal = match opt_text(table, "direction")?.as_deref() {
            None | Some("horizontal") => true,
            Some("vertical") => false,
            Some(other) => {
                return Err(Error::runtime(format!(
                    "split `direction` is \"horizontal\" (side by side) or \"vertical\", not `{other}`"
                )));
            }
        };
        let size = match (
            table.get::<Option<f64>>("size")?,
            table.get::<Option<f64>>("share")?,
        ) {
            (Some(pixels), None) if pixels >= 1.0 => SplitSize::Pixels(whole(pixels)),
            (None, Some(share)) if share > 0.0 && share < 1.0 => {
                SplitSize::Share(whole(share * 1000.0))
            }
            (None, None) => SplitSize::Share(500),
            _ => {
                return Err(Error::runtime(
                    "split: give the first pane `size` in pixels, or `share` as a number between \
                     0 and 1, not both",
                ));
            }
        };
        let (first, second) = match (opt_table(table, "first")?, opt_table(table, "second")?) {
            (Some(first), Some(second)) => (
                self.elements(&first, &join(&id, "first"), depth + 1)?,
                self.elements(&second, &join(&id, "second"), depth + 1)?,
            ),
            (None, None) => {
                let panes: Vec<Value> = table.sequence_values().collect::<Result<_>>()?;
                let [first, second] = <[Value; 2]>::try_from(panes).map_err(|_| {
                    Error::runtime("a split holds two elements: the first pane and the second")
                })?;
                (
                    self.children_of(&first, &join(&id, "first"), depth)?,
                    self.children_of(&second, &join(&id, "second"), depth)?,
                )
            }
            _ => {
                return Err(Error::runtime(
                    "split: give both `first` and `second`, or the two panes as its array part",
                ));
            }
        };
        let min = match table.get::<Option<f64>>("min")? {
            Some(min) if min >= 0.0 => whole(min),
            Some(_) => return Err(Error::runtime("split `min` must not be negative")),
            None => DEFAULT_MIN_PANE,
        };
        Ok(Split {
            id,
            horizontal,
            size,
            min,
            first,
            second,
        })
    }

    pub(super) fn field(&mut self, table: &Table, id: String, depth: usize) -> Result<Field> {
        Ok(Field {
            label: required(table, "label", "field")?,
            hint: opt_text(table, "hint")?,
            error: opt_text(table, "error")?,
            required: flag(table, "required")?.unwrap_or(false),
            children: self.elements(&items(table, "children")?, &id, depth + 1)?,
            id,
        })
    }

    pub(super) fn form(&mut self, table: &Table, id: String, depth: usize) -> Result<Form> {
        let mut actions = Vec::new();
        if let Some(list) = opt_table(table, "actions")? {
            for (index, value) in list.sequence_values::<Table>().enumerate() {
                self.count()?;
                let button = value?;
                if button.get::<Option<String>>("kind")?.as_deref() != Some("button") {
                    return Err(Error::runtime(
                        "form `actions` are buttons made by `vireo.ui.button`",
                    ));
                }
                let owner = join(&id, &format!("action-{index}"));
                actions.push(self.button(&button, owner)?);
            }
        }
        Ok(Form {
            children: self.elements(&items(table, "children")?, &id, depth + 1)?,
            actions,
            id,
        })
    }

    /// What a pane or a tab holds, given as one element or as a table of them.
    fn children_of(&mut self, value: &Value, owner: &str, depth: usize) -> Result<Vec<Node>> {
        match value {
            Value::Table(table) if table.get::<Option<String>>("kind")?.is_none() => {
                self.elements(table, owner, depth + 1)
            }
            other => {
                Self::check_depth(depth + 1)?;
                Ok(self
                    .element(other, owner, 1, depth + 1)?
                    .into_iter()
                    .collect())
            }
        }
    }
}

/// Adjacent plain words are one span, so a paragraph written in pieces is drawn as one.
fn merged(spans: Vec<Span>) -> Vec<Span> {
    let mut merged: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        if let (Some(Span::Text(last)), Span::Text(next)) = (merged.last_mut(), &span)
            && last.bold == next.bold
            && last.italic == next.italic
            && last.code == next.code
            && last.tone == next.tone
        {
            last.text.push_str(&next.text);
            continue;
        }
        merged.push(span);
    }
    merged
}

fn space(table: &Table, field: &str, default: u8) -> Result<u8> {
    match table.get::<Option<f64>>(field)? {
        None => Ok(default),
        Some(value) if (0.0..=f64::from(MAX_SPACE)).contains(&value) => {
            Ok(u8::try_from(whole(value)).unwrap_or(MAX_SPACE))
        }
        Some(_) => Err(Error::runtime(format!(
            "`{field}` is a number of pixels from 0 to {MAX_SPACE}"
        ))),
    }
}

fn align(table: &Table, field: &str) -> Result<Align> {
    match opt_text(table, field)?.as_deref() {
        None | Some("start") => Ok(Align::Start),
        Some("center") => Ok(Align::Center),
        Some("end") => Ok(Align::End),
        Some(other) => Err(Error::runtime(format!(
            "`{field}` is \"start\", \"center\" or \"end\", not `{other}`"
        ))),
    }
}

fn columns(table: &Table) -> Result<Vec<Column>> {
    let Some(list) = opt_table(table, "columns")? else {
        return Err(Error::runtime(
            "table: `columns` must be a table of columns",
        ));
    };
    let mut columns = Vec::new();
    let mut keys = HashSet::new();
    for column in list.sequence_values::<Value>() {
        let column = match column? {
            // A column may be just its key.
            Value::String(key) => {
                let key = key.to_str()?.to_owned();
                Column {
                    title: key.clone(),
                    key,
                    width: None,
                    align: Align::Start,
                    sortable: false,
                }
            }
            Value::Table(column) => {
                let key = required(&column, "key", "table column")?;
                let width = match column.get::<Option<f64>>("width")? {
                    Some(width) if width >= 24.0 => Some(whole(width.min(2_000.0))),
                    Some(_) => {
                        return Err(Error::runtime(format!(
                            "column `{key}`: `width` is at least 24 pixels"
                        )));
                    }
                    None => None,
                };
                Column {
                    title: opt_text(&column, "title")?.unwrap_or_else(|| key.clone()),
                    width,
                    align: align(&column, "align")?,
                    sortable: flag(&column, "sortable")?.unwrap_or(false),
                    key,
                }
            }
            _ => {
                return Err(Error::runtime(
                    "table columns are tables with a `key` and a `title`, or just a key",
                ));
            }
        };
        if !keys.insert(column.key.clone()) {
            return Err(Error::runtime(format!(
                "two columns have the key `{}`",
                column.key
            )));
        }
        columns.push(column);
    }
    if columns.is_empty() || columns.len() > MAX_COLUMNS {
        return Err(Error::runtime(format!(
            "a table has from 1 to {MAX_COLUMNS} columns"
        )));
    }
    Ok(columns)
}

/// The cell for what a row holds under a column.
fn cell(value: &Value) -> Result<Cell> {
    Ok(match value {
        Value::Nil => Cell::default(),
        Value::String(text) => Cell {
            text: cut(&text.to_str()?),
            ..Cell::default()
        },
        Value::Boolean(on) => Cell {
            text: if *on { "Yes" } else { "No" }.to_owned(),
            ..Cell::default()
        },
        Value::Integer(_) | Value::Number(_) => number_cell(value),
        Value::Table(table) => {
            let text = match table.get::<Value>("text")? {
                Value::Nil => String::new(),
                Value::String(text) => cut(&text.to_str()?),
                number @ (Value::Integer(_) | Value::Number(_)) => number_cell(&number).text,
                other => {
                    return Err(Error::runtime(format!(
                        "cell `text` must be a string, not a {}",
                        describe(&other)
                    )));
                }
            };
            Cell {
                number: table
                    .get::<Option<f64>>("value")?
                    .and_then(Num::new)
                    .or_else(|| text.parse::<f64>().ok().and_then(Num::new)),
                tone: tone(table)?,
                icon: opt_text(table, "icon")?,
                badge: flag(table, "badge")?.unwrap_or(false),
                text,
            }
        }
        other => {
            return Err(Error::runtime(format!(
                "a cell is text, a number, a switch or a table, not a {}",
                describe(other)
            )));
        }
    })
}

/// A number written for a cell: whole when it is, otherwise to two places.
fn number_cell(value: &Value) -> Cell {
    let number = match value {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a cell shows a number, not all its digits"
        )]
        Value::Integer(integer) => *integer as f64,
        Value::Number(number) => *number,
        _ => 0.0,
    };
    let text = if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{number:.0}")
    } else {
        let text = format!("{number:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    Cell {
        text,
        number: Num::new(number),
        ..Cell::default()
    }
}

pub(super) fn code(table: &Table, id: String) -> Result<Code> {
    let first = match table.get::<Value>("first_line")? {
        Value::Nil => None,
        Value::Integer(line) if line >= 1 => u32::try_from(line).ok(),
        Value::Number(line) if line >= 1.0 && line.fract() == 0.0 && line < 1e9 =>
        {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Some(line as u32)
        }
        _ => {
            return Err(Error::runtime(
                "code `first_line` must be a whole number from 1",
            ));
        }
    };
    let numbered = flag(table, "line_numbers")?.unwrap_or(first.is_some());
    Ok(Code {
        content: cut(&required(table, "content", "code")?),
        language: opt_text(table, "language")?,
        first_line: numbered.then(|| first.unwrap_or(1)),
        id,
    })
}

pub(super) fn image(table: &Table, id: String) -> Result<Image> {
    let source = match (
        opt_text(table, "src")?,
        opt_text(table, "svg")?,
        opt_text(table, "data")?,
    ) {
        (Some(src), None, None) => match src.strip_prefix("project:") {
            Some(path) => ImageSource::Project(check_path(path)?),
            None => ImageSource::Extension(check_path(&src)?),
        },
        (None, Some(svg), None) => ImageSource::Svg(svg),
        (None, None, Some(data)) => {
            let bytes = STANDARD
                .decode(data.trim())
                .map_err(|error| Error::runtime(format!("image `data` is not base64: {error}")))?;
            ImageSource::Bytes(bytes.into())
        }
        _ => {
            return Err(Error::runtime(
                "image: give exactly one of `src` (a file), `svg` (the text of an SVG) or \
                 `data` (a PNG or JPEG as base64)",
            ));
        }
    };
    let side = |field: &str| -> Result<Option<u16>> {
        match table.get::<Option<f64>>(field)? {
            Some(pixels) if pixels >= 1.0 => Ok(Some(whole(pixels.min(8_000.0)))),
            Some(_) => Err(Error::runtime(format!(
                "image `{field}` is at least 1 pixel"
            ))),
            None => Ok(None),
        }
    };
    Ok(Image {
        alt: opt_text(table, "alt")?.unwrap_or_default(),
        width: side("width")?,
        height: side("height")?,
        zoomable: flag(table, "zoom")?.unwrap_or(true),
        source,
        id,
    })
}

/// A relative path with `/` separators that stays inside the folder it is relative to.
fn check_path(path: &str) -> Result<String> {
    let escapes = path.is_empty()
        || path.starts_with('/')
        || path.contains(['\\', ':'])
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if escapes {
        return Err(Error::runtime(format!(
            "image `src` `{path}` must be a relative path with `/` separators that stays inside \
             its folder"
        )));
    }
    Ok(path.to_owned())
}

pub(super) fn chart(table: &Table, id: String) -> Result<Chart> {
    let kind = match opt_text(table, "type")?.as_deref() {
        None | Some("line") => ChartKind::Line,
        Some("area") => ChartKind::Area,
        Some("bar") => ChartKind::Bar,
        Some("spark") => ChartKind::Spark,
        Some(other) => {
            return Err(Error::runtime(format!(
                "chart `type` is \"line\", \"area\", \"bar\" or \"spark\", not `{other}`"
            )));
        }
    };
    let mut series = Vec::new();
    if let Some(list) = opt_table(table, "series")? {
        for (index, one) in list.sequence_values::<Table>().enumerate() {
            if index == MAX_SERIES {
                return Err(Error::runtime(format!(
                    "a chart has at most {MAX_SERIES} series; show fewer, or add them up"
                )));
            }
            let one = one?;
            series.push(Series {
                name: opt_text(&one, "name")?.unwrap_or_else(|| format!("Series {}", index + 1)),
                values: numbers(&one, "values")?,
                tone: tone(&one)?,
            });
        }
    } else if table.contains_key("values")? {
        series.push(Series {
            name: opt_text(table, "name")?.unwrap_or_default(),
            values: numbers(table, "values")?,
            tone: tone(table)?,
        });
    }
    if series.is_empty() {
        return Err(Error::runtime(
            "chart: give `values`, or `series` with a `values` table in each",
        ));
    }
    let mut labels = Vec::new();
    if let Some(list) = opt_table(table, "labels")? {
        for label in list.sequence_values::<Value>() {
            if labels.len() == MAX_POINTS {
                return Err(Error::runtime(format!(
                    "a chart has at most {MAX_POINTS} labels; one for each point at most"
                )));
            }
            labels.push(match label? {
                Value::String(text) => cut(&text.to_str()?),
                number @ (Value::Integer(_) | Value::Number(_)) => number_cell(&number).text,
                _ => return Err(Error::runtime("chart `labels` are text or numbers")),
            });
        }
    }
    let height = match table.get::<Option<f64>>("height")? {
        Some(height) if height >= 16.0 => whole(height.min(f64::from(MAX_CHART_HEIGHT))),
        Some(_) => return Err(Error::runtime("chart `height` is at least 16 pixels")),
        None if kind == ChartKind::Spark => SPARK_HEIGHT,
        None => CHART_HEIGHT,
    };
    let bound = |field: &str| -> Result<Option<Num>> {
        Ok(table.get::<Option<f64>>(field)?.and_then(Num::new))
    };
    Ok(Chart {
        kind,
        series,
        labels,
        height,
        min: bound("min")?,
        max: bound("max")?,
        unit: opt_text(table, "unit")?,
        id,
    })
}

/// A table of finite numbers.
fn numbers(table: &Table, field: &str) -> Result<Vec<Num>> {
    let Some(list) = opt_table(table, field)? else {
        return Err(Error::runtime(format!(
            "`{field}` must be a table of numbers"
        )));
    };
    let mut values = Vec::new();
    for value in list.sequence_values::<f64>() {
        if values.len() == MAX_POINTS {
            return Err(Error::runtime(format!(
                "a series has at most {MAX_POINTS} points; average or sample it first"
            )));
        }
        values.push(Num::new(value?).ok_or_else(|| {
            Error::runtime(format!("`{field}` holds a number that is not finite"))
        })?);
    }
    Ok(values)
}

pub(super) fn badge(table: &Table, id: String) -> Result<Badge> {
    Ok(Badge {
        label: required(table, "label", "badge")?,
        tone: tone(table)?,
        icon: opt_text(table, "icon")?,
        id,
    })
}

pub(super) fn kbd(table: &Table, id: String) -> Result<Kbd> {
    Ok(Kbd {
        keys: required(table, "keys", "kbd")?,
        id,
    })
}

pub(super) fn stat(table: &Table, id: String) -> Result<Stat> {
    let spark = match opt_table(table, "spark")? {
        Some(_) => numbers(table, "spark")?,
        None => Vec::new(),
    };
    Ok(Stat {
        label: required(table, "label", "stat")?,
        value: required(table, "value", "stat")?,
        delta: opt_text(table, "delta")?,
        tone: tone(table)?,
        hint: opt_text(table, "hint")?,
        spark,
        id,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use mlua::Lua;

    use super::super::{Built, build};
    use super::*;
    use crate::ui::ui_table;

    fn built(source: &str) -> Result<Built> {
        let lua = Lua::new();
        lua.globals().set("ui", ui_table(&lua)?)?;
        let root: Value = lua.load(source).eval()?;
        build(&root, &HashSet::new())
    }

    fn node(source: &str) -> Node {
        built(source).expect("builds").tree.nodes.remove(0)
    }

    fn failure(source: &str) -> String {
        match built(source) {
            Ok(_) => panic!("{source} should not build"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn a_table_reads_its_cells_by_column_key() {
        let Node::Table(table) = node(
            r#"return ui.table{ key = "t", sort = { column = "size", descending = true },
                columns = { "name", { key = "size", title = "Size", align = "end", sortable = true, width = 80 } },
                rows = {
                    { key = "a", name = "main.rs", size = 1200 },
                    { key = "b", name = { text = "lib.rs", tone = "muted", icon = "file" }, size = 3.14159 },
                } }"#,
        ) else {
            panic!("a table");
        };
        assert_eq!(table.columns[1].width, Some(80));
        assert_eq!(table.columns[1].align, Align::End);
        let texts: Vec<_> = table
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(texts, [["main.rs", "1200"], ["lib.rs", "3.14"]]);
        assert_eq!(table.rows[0].cells[1].number, Num::new(1200.0));
        assert_eq!(table.rows[1].cells[0].icon.as_deref(), Some("file"));
        assert_eq!(table.sort.as_ref().map(|sort| sort.descending), Some(true));
    }

    #[test]
    fn a_table_refuses_what_cannot_be_drawn() {
        assert!(failure(r"return ui.table{ rows = {} }").contains("`columns`"));
        assert!(
            failure(r#"return ui.table{ columns = { "a", "a" } }"#)
                .contains("two columns have the key")
        );
        assert!(
            failure(
                r#"return ui.table{ columns = { "a" }, rows = { { key = "x" }, { key = "x" } } }"#
            )
            .contains("two rows of a table")
        );
        assert!(
            failure(r#"return ui.table{ columns = { "a" }, sort = { column = "z" } }"#)
                .contains("no column `z`")
        );
        assert!(
            failure(r#"return ui.table{ columns = { "a" }, height = "tall" }"#)
                .contains("\"fit\" or \"fill\"")
        );
    }

    #[test]
    fn a_paragraph_holds_words_and_elements_and_joins_neighbouring_words() {
        let Node::Text(text) = node(
            r#"return ui.text{ "Run ", "the ", ui.link{ label = "build", on_click = function() end },
                " or press ", ui.kbd("Ctrl+B"), ui.span{ "!", bold = true }, tone = "muted" }"#,
        ) else {
            panic!("a text");
        };
        assert_eq!(text.content, "");
        let kinds: Vec<_> = text
            .spans
            .iter()
            .map(|span| match span {
                Span::Text(words) => format!("text:{}:{}", words.text, words.bold),
                Span::Link { label, .. } => format!("link:{label}"),
                Span::Badge(_) => "badge".to_owned(),
                Span::Kbd(kbd) => format!("kbd:{}", kbd.keys),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "text:Run the :false",
                "link:build",
                "text: or press :false",
                "kbd:Ctrl+B",
                "text:!:true"
            ]
        );
        assert!(failure(r"return ui.text{ ui.divider() }").contains("holds `ui.link`"));
        assert!(failure(r"return ui.text{}").contains("`content` must be a string"));
        assert!(failure(r#"return ui.span{ "x" }"#).contains("belongs in a paragraph"));
    }

    #[test]
    fn layouts_hold_elements_and_a_split_holds_exactly_two_panes() {
        let Node::Split(split) = node(
            r#"return ui.split{ key = "s", size = 240, ui.text("left"), ui.stack{ ui.text("a"), ui.text("b") } }"#,
        ) else {
            panic!("a split");
        };
        assert_eq!(split.size, SplitSize::Pixels(240));
        assert!(split.horizontal);
        assert_eq!((split.first.len(), split.second.len()), (1, 1));
        assert!(failure(r#"return ui.split{ ui.text("one") }"#).contains("two elements"));
        assert!(
            failure(r#"return ui.split{ size = 200, share = 0.4, ui.text("a"), ui.text("b") }"#)
                .contains("not both")
        );
        let Node::Columns(columns) = node(
            r#"return ui.columns{ weights = { 2, 1 }, gap = 12, ui.text("a"), ui.text("b") }"#,
        ) else {
            panic!("columns");
        };
        assert_eq!((columns.weights.as_slice(), columns.gap), (&[2, 1][..], 12));
        assert!(failure(r"return ui.stack{ gap = 900 }").contains("0 to 64"));
    }

    #[test]
    fn tabs_hold_one_element_or_many_and_keys_are_unique() {
        let Node::Tabs(tabs) = node(
            r#"return ui.tabs{ key = "t", selected = "b", tabs = {
                { key = "a", label = "A", content = ui.text("one") },
                { key = "b", label = "B", badge = 3, content = { ui.text("x"), ui.text("y") } },
            } }"#,
        ) else {
            panic!("tabs");
        };
        assert_eq!(tabs.selected.as_deref(), Some("b"));
        assert_eq!(
            tabs.tabs
                .iter()
                .map(|tab| tab.children.len())
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(tabs.tabs[1].badge.as_deref(), Some("3"));
        assert!(
            failure(
                r#"return ui.tabs{ tabs = { { key = "a", label = "A" }, { key = "a", label = "B" } } }"#
            )
            .contains("two tabs have the key")
        );
    }

    #[test]
    fn a_chart_takes_a_series_or_just_values_and_only_finite_numbers() {
        let Node::Chart(chart) = node(
            r#"return ui.chart{ type = "bar", values = { 1, 2, 3 }, labels = { "a", "b", 3 } }"#,
        ) else {
            panic!("a chart");
        };
        assert_eq!(chart.kind, ChartKind::Bar);
        assert_eq!(chart.series[0].values.len(), 3);
        assert_eq!(chart.labels, ["a", "b", "3"]);
        assert_eq!(chart.height, 160);
        let Node::Chart(spark) = node(r#"return ui.chart{ type = "spark", values = { 1, 2 } }"#)
        else {
            panic!("a chart");
        };
        assert_eq!(spark.height, 28);
        assert!(failure(r#"return ui.chart{ type = "pie", values = {} }"#).contains("\"line\""));
        assert!(failure(r"return ui.chart{}").contains("`values`"));
        assert!(failure(r"return ui.chart{ values = { 1, 0/0 } }").contains("not finite"));
    }

    #[test]
    fn an_image_has_one_source_and_stays_inside_its_folder() {
        let Node::Image(image) = node(r#"return ui.image{ src = "assets/logo.svg", width = 64 }"#)
        else {
            panic!("an image");
        };
        assert_eq!(
            image.source,
            ImageSource::Extension("assets/logo.svg".to_owned())
        );
        let Node::Image(project) = node(r#"return ui.image{ src = "project:docs/a.png" }"#) else {
            panic!("an image");
        };
        assert_eq!(
            project.source,
            ImageSource::Project("docs/a.png".to_owned())
        );
        assert!(failure(r#"return ui.image{ src = "../x.png" }"#).contains("stays inside"));
        assert!(failure(r#"return ui.image{ src = "C:/x.png" }"#).contains("stays inside"));
        assert!(failure(r"return ui.image{}").contains("exactly one of"));
        assert!(failure(r#"return ui.image{ data = "***" }"#).contains("not base64"));
    }

    #[test]
    fn a_form_holds_fields_and_buttons_and_a_stat_holds_a_spark() {
        let Node::Form(form) = node(
            r#"return ui.form{ ui.field{ label = "Name", error = "Required", ui.input{ key = "n" } },
                actions = { ui.button{ label = "Save", style = "primary" } } }"#,
        ) else {
            panic!("a form");
        };
        assert_eq!(form.actions.len(), 1);
        let Node::Field(field) = &form.children[0] else {
            panic!("a field");
        };
        assert_eq!(field.error.as_deref(), Some("Required"));
        assert_eq!(field.children.len(), 1);
        let Node::Stat(stat) = node(
            r#"return ui.stat{ label = "Commits", value = "128", delta = "+12%", tone = "success", spark = { 1, 3, 2 } }"#,
        ) else {
            panic!("a stat");
        };
        assert_eq!(stat.spark.len(), 3);
        assert!(failure(r#"return ui.form{ actions = { ui.text("x") } }"#).contains("buttons"));
    }
}
