//! Turns the tables a script builds into a [`ViewTree`].
//!
//! Every element is a table with a `kind`, made by the helpers of `vireo.ui`.
//! The conversion checks what the script wrote and says what is wrong in the
//! script's own words (`list row "src": label must be a string`), registers
//! every function under an id the interface can name, and stops a runaway
//! render at [`MAX_NODES`] elements.

mod rich;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use mlua::{Error, Function, Result, Table, Value};

use crate::decoration::Tone;

use super::tree::{
    Action, Button, ButtonKind, Children, Divider, Empty, HandlerId, Input, Link, List, MAX_DEPTH,
    MAX_NODES, MAX_TEXT_BYTES, MenuEntry, Node, Progress, Row, Section, Select, SelectOption, Text,
    Toggle, ViewTree,
};
use rich::{badge, chart, code, image, kbd, stat};

/// Joins the parts of an id. It never occurs in what a person types.
const SEPARATOR: char = '\u{1f}';

/// Largest value of `progress`, in thousandths.
const FULL: f64 = 1000.0;

/// A converted render: the tree, and the functions its handler ids name.
pub(crate) struct Built {
    pub tree: ViewTree,
    pub handlers: HashMap<String, Function>,
}

/// Converts what `render` returned: one element, or a list of them.
///
/// `open_lazy` holds the ids of the rows with lazy children that the person
/// opened; their children are read now, the others stay unread.
pub(crate) fn build(root: &Value, open_lazy: &HashSet<String>) -> Result<Built> {
    let mut builder = Builder {
        handlers: HashMap::new(),
        count: 0,
        open_lazy,
        keys: HashSet::new(),
    };
    let nodes = match root {
        Value::Nil => Vec::new(),
        Value::Table(table) if table.get::<Option<String>>("kind")?.is_some() => {
            builder.element(root, "", 1, 0)?.into_iter().collect()
        }
        Value::Table(table) => builder.elements(table, "", 0)?,
        other => {
            return Err(Error::runtime(format!(
                "a view renders a table of elements, not a {}",
                other.type_name()
            )));
        }
    };
    Ok(Built {
        tree: ViewTree { nodes },
        handlers: builder.handlers,
    })
}

struct Builder<'a> {
    handlers: HashMap<String, Function>,
    count: usize,
    open_lazy: &'a HashSet<String>,
    /// The keys of the rows of the list being read, which are unique in it.
    keys: HashSet<String>,
}

impl Builder<'_> {
    fn count(&mut self) -> Result<()> {
        self.count += 1;
        if self.count > MAX_NODES {
            return Err(Error::runtime(format!(
                "a view can hold at most {MAX_NODES} elements; show fewer, or give rows lazy children"
            )));
        }
        Ok(())
    }

    fn check_depth(depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::runtime(format!(
                "elements are nested more than {MAX_DEPTH} deep"
            )));
        }
        Ok(())
    }

    /// The elements in the array part of `table`; `false` leaves a place out.
    fn elements(&mut self, table: &Table, parent: &str, depth: usize) -> Result<Vec<Node>> {
        Self::check_depth(depth)?;
        let mut nodes = Vec::new();
        let mut siblings = HashSet::new();
        for (index, value) in table.sequence_values::<Value>().enumerate() {
            let value = value?;
            if matches!(value, Value::Boolean(false)) {
                continue;
            }
            let Some(node) = self.element(&value, parent, index + 1, depth)? else {
                continue;
            };
            if !siblings.insert(node.id().to_owned()) {
                return Err(Error::runtime(format!(
                    "two elements have the key `{}`; keys must differ among siblings",
                    key_of(node.id())
                )));
            }
            nodes.push(node);
        }
        Ok(nodes)
    }

    fn element(
        &mut self,
        value: &Value,
        parent: &str,
        index: usize,
        depth: usize,
    ) -> Result<Option<Node>> {
        let table = match value {
            Value::String(text) => {
                self.count()?;
                return Ok(Some(Node::Text(Text {
                    id: join(parent, &format!("text-{index}")),
                    content: cut(&text.to_str()?),
                    spans: Vec::new(),
                    tone: None,
                    markdown: false,
                })));
            }
            Value::Table(table) => table,
            other => {
                return Err(Error::runtime(format!(
                    "expected an element made by `vireo.ui`, found a {}",
                    other.type_name()
                )));
            }
        };
        let kind: String = table.get::<Option<String>>("kind")?.ok_or_else(|| {
            Error::runtime("a table is not an element; build elements with `vireo.ui`")
        })?;
        self.count()?;
        let id = join(parent, &key_for(table, &kind, index)?);
        let node = match kind.as_str() {
            "section" => Node::Section(self.section(table, id, depth)?),
            "list" => Node::List(self.list(table, id, depth)?),
            "text" => Node::Text(self.text(table, id)?),
            "button" => Node::Button(self.button(table, id)?),
            "link" => Node::Link(self.link(table, id)?),
            "input" => Node::Input(self.input(table, id)?),
            "toggle" => Node::Toggle(self.toggle(table, id)?),
            "select" => Node::Select(self.select(table, id)?),
            "progress" => Node::Progress(progress(table, id)?),
            "empty" => Node::Empty(self.empty(table, id)?),
            "divider" => Node::Divider(Divider { id }),
            "table" => Node::Table(self.table(table, id)?),
            "markdown" => Node::Markdown(self.markdown(table, id)?),
            "code" => Node::Code(code(table, id)?),
            "image" => Node::Image(image(table, id)?),
            "chart" => Node::Chart(chart(table, id)?),
            "tabs" => Node::Tabs(self.tabs(table, id, depth)?),
            "stack" => Node::Stack(self.stack(table, id, depth)?),
            "columns" => Node::Columns(self.columns(table, id, depth)?),
            "split" => Node::Split(self.split(table, id, depth)?),
            "field" => Node::Field(self.field(table, id, depth)?),
            "form" => Node::Form(self.form(table, id, depth)?),
            "badge" => Node::Badge(badge(table, id)?),
            "kbd" => Node::Kbd(kbd(table, id)?),
            "stat" => Node::Stat(stat(table, id)?),
            "span" => {
                return Err(Error::runtime(
                    "a `ui.span` belongs in a paragraph: put it inside `vireo.ui.text`",
                ));
            }
            "row" => {
                return Err(Error::runtime(
                    "a row belongs in a list: put it inside `vireo.ui.list`",
                ));
            }
            other => {
                return Err(Error::runtime(format!("unknown element kind `{other}`")));
            }
        };
        Ok(Some(node))
    }

    /// Registers the function in `field` of `table`, if there is one.
    fn handler(&mut self, table: &Table, field: &str, owner: &str) -> Result<Option<HandlerId>> {
        let function = match table.get::<Value>(field)? {
            Value::Nil => return Ok(None),
            Value::Function(function) => function,
            other => {
                return Err(Error::runtime(format!(
                    "`{field}` must be a function, not a {}",
                    other.type_name()
                )));
            }
        };
        let id = format!("{owner}#{field}");
        self.handlers.insert(id.clone(), function);
        Ok(Some(Arc::from(id)))
    }

    fn section(&mut self, table: &Table, id: String, depth: usize) -> Result<Section> {
        let title = required(table, "title", "section")?;
        let actions = self.actions(table, &id)?;
        let children = self.elements(&items(table, "children")?, &id, depth + 1)?;
        Ok(Section {
            icon: opt_text(table, "icon")?,
            count: opt_count(table, "count")?,
            collapsed: flag(table, "collapsed")?.unwrap_or(false),
            foldable: flag(table, "foldable")?.unwrap_or(true),
            actions,
            children,
            title,
            id,
        })
    }

    fn actions(&mut self, table: &Table, owner: &str) -> Result<Vec<Action>> {
        let Some(list) = opt_table(table, "actions")? else {
            return Ok(Vec::new());
        };
        let mut actions = Vec::new();
        for (index, action) in list.sequence_values::<Table>().enumerate() {
            let action = action?;
            let owner = format!("{owner}{SEPARATOR}action-{index}");
            actions.push(Action {
                icon: required(&action, "icon", "action")?,
                tooltip: required(&action, "tooltip", "action")?,
                on_click: self.handler(&action, "on_click", &owner)?,
            });
        }
        Ok(actions)
    }

    fn list(&mut self, table: &Table, id: String, depth: usize) -> Result<List> {
        self.keys.clear();
        let on_select = self.handler(table, "on_select", &id)?;
        let on_move = self.handler(table, "on_move", &id)?;
        let multiple = flag(table, "multiple")?.unwrap_or(false);
        let group = opt_text(table, "group")?;
        let key = key_of(&id).to_owned();
        let selected = opt_text(table, "selected")?.map(|key| join(&id, &key));
        let rows = self.rows(&items(table, "rows")?, &id, depth + 1)?;
        self.keys.clear();
        Ok(List {
            id,
            rows,
            selected,
            on_select,
            multiple,
            on_move,
            group,
            key,
        })
    }

    /// The rows in the array part of `table`, in the list `list`.
    fn rows(&mut self, table: &Table, list: &str, depth: usize) -> Result<Vec<Arc<Row>>> {
        Self::check_depth(depth)?;
        let mut rows = Vec::new();
        for (index, value) in table.sequence_values::<Value>().enumerate() {
            let value = value?;
            match value {
                Value::Boolean(false) => {}
                Value::Table(row) => rows.push(Arc::new(self.row(&row, list, index + 1, depth)?)),
                other => {
                    return Err(Error::runtime(format!(
                        "a list holds rows made by `vireo.ui.row`, found a {}",
                        other.type_name()
                    )));
                }
            }
        }
        Ok(rows)
    }

    fn row(&mut self, table: &Table, list: &str, index: usize, depth: usize) -> Result<Row> {
        if table.get::<Option<String>>("kind")?.as_deref() != Some("row") {
            return Err(Error::runtime(
                "a list holds rows made by `vireo.ui.row`, not other elements",
            ));
        }
        self.count()?;
        let key = key_for(table, "row", index)?;
        if !self.keys.insert(key.clone()) {
            return Err(Error::runtime(format!(
                "two rows of a list have the key `{key}`; row keys must differ within a list"
            )));
        }
        let id = join(list, &key);
        let label = table
            .get::<Option<String>>("label")
            .ok()
            .flatten()
            .ok_or_else(|| Error::runtime(format!("list row `{key}`: label must be a string")))?;
        let open = flag(table, "open")?.unwrap_or(false);
        let actions = self.actions(table, &id)?;
        let menu = self.menu(table, &id)?;
        let on_click = self.handler(table, "on_click", &id)?;
        let children = self.children(table, list, &id, open, depth)?;
        Ok(Row {
            description: opt_text(table, "description")?,
            icon: opt_text(table, "icon")?,
            badge: opt_text(table, "badge")?,
            tone: tone(table)?,
            label: cut(&label),
            id,
            key,
            actions,
            menu,
            on_click,
            children,
            open,
        })
    }

    fn children(
        &mut self,
        table: &Table,
        list: &str,
        id: &str,
        open: bool,
        depth: usize,
    ) -> Result<Children> {
        match table.get::<Value>("children")? {
            Value::Nil => Ok(Children::None),
            Value::Table(children) => {
                Ok(Children::Loaded(self.rows(&children, list, depth + 1)?))
            }
            Value::Function(loader) => {
                if !open && !self.open_lazy.contains(id) {
                    return Ok(Children::Lazy);
                }
                match loader.call::<Value>(())? {
                    Value::Table(children) => {
                        Ok(Children::Loaded(self.rows(&children, list, depth + 1)?))
                    }
                    Value::Nil => Ok(Children::Loaded(Vec::new())),
                    other => Err(Error::runtime(format!(
                        "`children` must return a table of rows, not a {}",
                        other.type_name()
                    ))),
                }
            }
            other => Err(Error::runtime(format!(
                "`children` must be a table of rows or a function, not a {}",
                other.type_name()
            ))),
        }
    }

    fn menu(&mut self, table: &Table, owner: &str) -> Result<Vec<MenuEntry>> {
        let Some(list) = opt_table(table, "menu")? else {
            return Ok(Vec::new());
        };
        let mut entries = Vec::new();
        for (index, entry) in list.sequence_values::<Value>().enumerate() {
            match entry? {
                Value::String(text) if &*text.to_str()? == "-" => {
                    entries.push(MenuEntry::Separator);
                }
                Value::Table(entry) => {
                    let owner = format!("{owner}{SEPARATOR}menu-{index}");
                    entries.push(MenuEntry::Item {
                        label: required(&entry, "label", "menu entry")?,
                        icon: opt_text(&entry, "icon")?,
                        danger: flag(&entry, "danger")?.unwrap_or(false),
                        on_click: self.handler(&entry, "on_click", &owner)?,
                    });
                }
                _ => {
                    return Err(Error::runtime(
                        "a menu holds tables with a `label`, and \"-\" for a separator",
                    ));
                }
            }
        }
        Ok(entries)
    }

    fn button(&mut self, table: &Table, id: String) -> Result<Button> {
        let kind = match opt_text(table, "style")?.as_deref() {
            None | Some("secondary") => ButtonKind::Secondary,
            Some("primary") => ButtonKind::Primary,
            Some("ghost") => ButtonKind::Ghost,
            Some(other) => {
                return Err(Error::runtime(format!(
                    "button style `{other}` is not one of \"primary\", \"secondary\", \"ghost\""
                )));
            }
        };
        Ok(Button {
            label: required(table, "label", "button")?,
            icon: opt_text(table, "icon")?,
            kind,
            disabled: flag(table, "disabled")?.unwrap_or(false),
            on_click: self.handler(table, "on_click", &id)?,
            id,
        })
    }

    fn link(&mut self, table: &Table, id: String) -> Result<Link> {
        Ok(Link {
            label: required(table, "label", "link")?,
            icon: opt_text(table, "icon")?,
            disabled: flag(table, "disabled")?.unwrap_or(false),
            on_click: self.handler(table, "on_click", &id)?,
            id,
        })
    }

    fn input(&mut self, table: &Table, id: String) -> Result<Input> {
        Ok(Input {
            value: opt_text(table, "value")?,
            placeholder: opt_text(table, "placeholder")?.unwrap_or_default(),
            search: flag(table, "search")?.unwrap_or(false),
            disabled: flag(table, "disabled")?.unwrap_or(false),
            on_change: self.handler(table, "on_change", &id)?,
            on_submit: self.handler(table, "on_submit", &id)?,
            id,
        })
    }

    fn toggle(&mut self, table: &Table, id: String) -> Result<Toggle> {
        Ok(Toggle {
            label: required(table, "label", "toggle")?,
            value: flag(table, "value")?.unwrap_or(false),
            disabled: flag(table, "disabled")?.unwrap_or(false),
            on_change: self.handler(table, "on_change", &id)?,
            id,
        })
    }

    fn select(&mut self, table: &Table, id: String) -> Result<Select> {
        let mut options = Vec::new();
        for option in opt_table(table, "options")?
            .into_iter()
            .flat_map(|list| list.sequence_values::<Value>().collect::<Vec<_>>())
        {
            options.push(match option? {
                Value::String(value) => {
                    let value = cut(&value.to_str()?);
                    SelectOption {
                        label: value.clone(),
                        value,
                    }
                }
                Value::Table(option) => {
                    let value = required(&option, "value", "select option")?;
                    SelectOption {
                        label: opt_text(&option, "label")?.unwrap_or_else(|| value.clone()),
                        value,
                    }
                }
                _ => {
                    return Err(Error::runtime(
                        "select options are strings or tables with a `value` and a `label`",
                    ));
                }
            });
        }
        Ok(Select {
            value: opt_text(table, "value")?,
            placeholder: opt_text(table, "placeholder")?.unwrap_or_default(),
            options,
            disabled: flag(table, "disabled")?.unwrap_or(false),
            on_change: self.handler(table, "on_change", &id)?,
            id,
        })
    }

    fn empty(&mut self, table: &Table, id: String) -> Result<Empty> {
        let action = match opt_table(table, "action")? {
            Some(action) => {
                let id = join(&id, "action");
                Some(self.button(&action, id)?)
            }
            None => None,
        };
        Ok(Empty {
            icon: opt_text(table, "icon")?,
            title: required(table, "title", "empty")?,
            hint: opt_text(table, "hint")?,
            action,
            id,
        })
    }
}

fn progress(table: &Table, id: String) -> Result<Progress> {
    let permille = match table.get::<Value>("value")? {
        Value::Nil => None,
        Value::Integer(_) | Value::Number(_) => {
            let value: f64 = table.get("value")?;
            // The cast keeps what is within 0 and 1000, which is all of it.
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Some((value.clamp(0.0, 1.0) * FULL).round() as u16)
        }
        other => {
            return Err(Error::runtime(format!(
                "progress `value` must be a number from 0 to 1, not a {}",
                other.type_name()
            )));
        }
    };
    Ok(Progress {
        permille,
        label: opt_text(table, "label")?,
        id,
    })
}

fn tone(table: &Table) -> Result<Option<Tone>> {
    match opt_text(table, "tone")?.as_deref() {
        None | Some("plain") => Ok(None),
        Some(name) => Tone::from_name(name).map(Some).ok_or_else(|| {
            Error::runtime(format!(
                "tone `{name}` is not one of \"plain\", \"accent\", \"info\", \"success\",                  \"warning\", \"error\", \"muted\""
            ))
        }),
    }
}

/// What an element holds: the table in `field` when it has one, otherwise the element's own
/// array part, so that `ui.list{ rows = rows }` and `ui.list{ row_a, row_b }` both read.
fn items(table: &Table, field: &str) -> Result<Table> {
    Ok(opt_table(table, field)?.unwrap_or_else(|| table.clone()))
}

/// The key of an element: its `key`, or its place among its siblings.
fn key_for(table: &Table, kind: &str, index: usize) -> Result<String> {
    Ok(match table.get::<Value>("key")? {
        Value::Nil => format!("{kind}-{index}"),
        Value::String(key) => key.to_str()?.to_owned(),
        Value::Integer(key) => key.to_string(),
        other => {
            return Err(Error::runtime(format!(
                "`key` must be a string or a number, not a {}",
                other.type_name()
            )));
        }
    })
}

/// The last part of an id.
fn key_of(id: &str) -> &str {
    id.rsplit(SEPARATOR).next().unwrap_or(id)
}

fn join(parent: &str, key: &str) -> String {
    if parent.is_empty() {
        key.to_owned()
    } else {
        format!("{parent}{SEPARATOR}{key}")
    }
}

/// `text` cut to [`MAX_TEXT_BYTES`] at a character boundary.
fn cut(text: &str) -> String {
    if text.len() <= MAX_TEXT_BYTES {
        return text.to_owned();
    }
    let mut end = MAX_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn describe(value: &Value) -> &'static str {
    value.type_name()
}

fn required(table: &Table, field: &str, what: &str) -> Result<String> {
    opt_text(table, field)?
        .ok_or_else(|| Error::runtime(format!("{what}: `{field}` must be a string")))
}

/// A string field; a number is written out as one.
fn opt_text(table: &Table, field: &str) -> Result<Option<String>> {
    match table.get::<Value>(field)? {
        Value::Nil => Ok(None),
        Value::String(text) => Ok(Some(cut(&text.to_str()?))),
        value @ (Value::Integer(_) | Value::Number(_)) => {
            Ok(Some(value.to_string().map_err(|_| {
                Error::runtime(format!("`{field}` cannot be written as text"))
            })?))
        }
        other => Err(Error::runtime(format!(
            "`{field}` must be a string, not a {}",
            describe(&other)
        ))),
    }
}

fn opt_table(table: &Table, field: &str) -> Result<Option<Table>> {
    match table.get::<Value>(field)? {
        Value::Nil => Ok(None),
        Value::Table(value) => Ok(Some(value)),
        other => Err(Error::runtime(format!(
            "`{field}` must be a table, not a {}",
            describe(&other)
        ))),
    }
}

fn flag(table: &Table, field: &str) -> Result<Option<bool>> {
    match table.get::<Value>(field)? {
        Value::Nil => Ok(None),
        Value::Boolean(value) => Ok(Some(value)),
        other => Err(Error::runtime(format!(
            "`{field}` must be true or false, not a {}",
            describe(&other)
        ))),
    }
}

fn opt_count(table: &Table, field: &str) -> Result<Option<usize>> {
    match table.get::<Value>(field)? {
        Value::Nil => Ok(None),
        Value::Integer(value) => Ok(usize::try_from(value).ok()),
        Value::Number(value) if value >= 0.0 =>
        {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Ok(Some(value as usize))
        }
        other => Err(Error::runtime(format!(
            "`{field}` must be a number, not a {}",
            describe(&other)
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use mlua::Lua;

    use super::super::ui_table;
    use super::*;

    fn lua() -> Lua {
        let lua = Lua::new();
        lua.globals()
            .set("ui", ui_table(&lua).expect("helpers"))
            .expect("global");
        lua
    }

    fn built(lua: &Lua, source: &str) -> Result<Built> {
        let root: Value = lua.load(source).eval()?;
        build(&root, &HashSet::new())
    }

    fn failure(source: &str) -> String {
        match built(&lua(), source) {
            Ok(_) => panic!("{source} should not build"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn a_handler_is_named_by_the_element_and_the_event() {
        let lua = lua();
        let built = built(
            &lua,
            r#"return ui.section{ key = "s", title = "T",
                ui.button{ key = "go", label = "Go", on_click = function() end },
                ui.list{ key = "l", on_select = function() end,
                    ui.row{ key = "a", label = "A", on_click = function() end,
                        actions = { { icon = "x", tooltip = "X", on_click = function() end } } } } }"#,
        )
        .expect("builds");
        let mut ids: Vec<_> = built
            .handlers
            .keys()
            .map(|id| id.replace('\u{1f}', "/"))
            .collect();
        ids.sort();
        assert_eq!(
            ids,
            [
                "s/go#on_click",
                "s/l#on_select",
                "s/l/a#on_click",
                "s/l/a/action-0#on_click"
            ]
        );
    }

    #[test]
    fn a_mistake_names_the_field_and_what_was_found() {
        assert!(failure(r"return ui.button{ label = 3 > 2 }").contains("`label` must be a string"));
        assert!(
            failure(r#"return ui.button{ label = "x", on_click = "no" }"#)
                .contains("`on_click` must be a function, not a string")
        );
        assert!(
            failure(r#"return ui.button{ label = "x", style = "huge" }"#)
                .contains("button style `huge`")
        );
        assert!(
            failure(r#"return ui.text{ content = "x", tone = "loud" }"#).contains("tone `loud`")
        );
        assert!(failure(r#"return ui.list{ ui.text("a") }"#).contains("not other elements"));
        assert!(failure(r#"return ui.row{ label = "a" }"#).contains("belongs in a list"));
        assert!(failure(r"return 5").contains("a view renders a table of elements"));
        assert!(failure(r"return { 5 }").contains("expected an element"));
    }

    #[test]
    fn keys_are_unique_among_siblings_and_among_the_rows_of_a_list() {
        assert!(
            failure(r#"return { ui.divider{ key = "a" }, ui.divider{ key = "a" } }"#)
                .contains("two elements have the key `a`")
        );
        assert!(failure(
            r#"return ui.list{ ui.row{ key = "a", label = "A", children = { ui.row{ key = "a", label = "B" } } } }"#
        )
        .contains("two rows of a list have the key `a`"));
        // The same key in two lists is fine.
        built(
            &lua(),
            r#"return { ui.list{ ui.row{ key = "a", label = "A" } }, ui.list{ ui.row{ key = "a", label = "A" } } }"#,
        )
        .expect("builds");
    }

    #[test]
    fn a_tree_that_nests_too_deep_or_holds_too_much_is_refused() {
        let nested = "local node = ui.divider{}\nfor i = 1, 40 do node = ui.section{ title = 'x', node } end\nreturn node";
        assert!(failure(nested).contains("nested more than"));
        let wide = format!(
            "local rows = {{}}\nfor i = 1, {} do rows[i] = ui.row{{ key = i, label = 'x' }} end\nreturn ui.list{{ rows = rows }}",
            MAX_NODES + 1
        );
        assert!(failure(&wide).contains("at most"));
    }

    #[test]
    fn tabs_actions_series_and_labels_are_counted_too() {
        let tabs = format!(
            "local tabs = {{}}
for i = 1, {} do tabs[i] = {{ key = tostring(i), label = 'x' }} end
return ui.tabs{{ tabs = tabs }}",
            MAX_NODES + 1
        );
        assert!(failure(&tabs).contains("at most"));
        let actions = format!(
            "local actions = {{}}
for i = 1, {} do actions[i] = ui.button{{ label = 'x' }} end
return ui.form{{ actions = actions }}",
            MAX_NODES + 1
        );
        assert!(failure(&actions).contains("at most"));
        let series = "local series = {}
for i = 1, 33 do series[i] = { values = { 1, 2 } } end
return ui.chart{ series = series }";
        assert!(failure(series).contains("at most 32 series"));
        let labels = "local labels = {}
for i = 1, 10001 do labels[i] = i end
return ui.chart{ values = { 1, 2 }, labels = labels }";
        assert!(failure(labels).contains("at most 10000 labels"));
        built(
            &lua(),
            "return ui.chart{ series = { { values = { 1, 2 } }, { values = { 3, 4 } } }, labels = { 'a', 'b' } }",
        )
        .expect("builds");
    }

    #[test]
    fn a_progress_is_a_whole_number_of_thousandths_within_the_bar() {
        let lua = lua();
        let permille = |value: &str| {
            let built =
                built(&lua, &format!("return ui.progress{{ value = {value} }}")).expect("builds");
            match &built.tree.nodes[0] {
                Node::Progress(progress) => progress.permille,
                _ => panic!("a progress"),
            }
        };
        assert_eq!(permille("0.4"), Some(400));
        assert_eq!(permille("2"), Some(1000));
        assert_eq!(permille("-1"), Some(0));
        let unknown = built(&lua, "return ui.progress{}").expect("builds");
        assert!(matches!(&unknown.tree.nodes[0], Node::Progress(p) if p.permille.is_none()));
    }

    #[test]
    fn select_options_may_be_words_or_tables() {
        let built = built(
            &lua(),
            r#"return ui.select{ options = { "a", { value = "b", label = "Bee" }, { value = "c" } } }"#,
        )
        .expect("builds");
        let Node::Select(select) = &built.tree.nodes[0] else {
            panic!("a select");
        };
        let options: Vec<_> = select
            .options
            .iter()
            .map(|option| (option.value.as_str(), option.label.as_str()))
            .collect();
        assert_eq!(options, [("a", "a"), ("b", "Bee"), ("c", "c")]);
    }

    /// `cargo xtask bench extensions`: what a render of ten thousand rows costs the thread of
    /// the extension, which is all it costs: the window only ever sees the finished tree.
    #[test]
    #[ignore = "timing"]
    fn timing_ten_thousand_rows() {
        let lua = lua();
        let source = r#"
            local rows = {}
            for i = 1, 10000 do
                rows[i] = ui.row{ key = "r" .. i, label = "Item " .. i, description = "row number " .. i,
                    icon = "file", badge = if i % 100 == 0 then "x" else nil, on_click = function() end }
            end
            return { ui.input{ key = "f", search = true }, ui.section{ title = "Items", count = #rows,
                children = { ui.list{ key = "items", rows = rows } } } }
        "#;
        let render = lua.load(source).into_function().expect("compiles");
        let started = Instant::now();
        let root: Value = render.call(()).expect("renders");
        let described = started.elapsed();
        let started = Instant::now();
        let built = build(&root, &HashSet::new()).expect("builds");
        let converted = started.elapsed();
        // The next render builds every row anew, so none of them is the same allocation.
        let again = build(&root, &HashSet::new()).expect("builds");
        let started = Instant::now();
        let same = built.tree == again.tree;
        let compared = started.elapsed();
        println!(
            "10,000 rows: describe in Luau {described:?}, convert {converted:?}, compare with the last tree {compared:?} ({same})"
        );
    }
}
