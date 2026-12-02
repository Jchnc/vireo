//! Puts the user's key bindings over the defaults, and finds the keys a
//! command is bound to.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use vireo_ui::gpui::{
    Action, App, Global, KeyBinding, KeyBindingContextPredicate, KeyBindingMetaIndex, Keymap,
    NoAction,
};

use crate::config_problems::Problem;
use crate::keymap::{self, Entry, KEYBINDINGS_FILE, Op, Parsed};
use crate::shortcuts::{Binding, Bound, Source};

/// Marks the bindings that come from the user's file.
const USER: KeyBindingMetaIndex = KeyBindingMetaIndex(0);

/// The bindings the application registers itself, to start over from
/// whenever the user's file changes.
struct Defaults(Vec<KeyBinding>);

impl Global for Defaults {}

/// The bindings extensions declare, which sit between the defaults and the
/// user's file: the file can remove or replace them.
#[derive(Default)]
struct ExtensionBindings(Vec<KeyBinding>);

impl Global for ExtensionBindings {}

/// Mistakes found in the file at startup, until a window reports them.
#[derive(Default)]
struct StartupProblems(Vec<String>);

impl Global for StartupProblems {}

/// Where the key bindings file lives.
pub(crate) fn keybindings_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(KEYBINDINGS_FILE))
}

/// Whether `path` is the key bindings file.
pub(crate) fn is_keybindings_file(path: &Path) -> bool {
    keybindings_path().as_deref() == Some(path)
}

/// Takes the bindings registered so far as the defaults and applies the
/// user's file over them. Call after every other binding is registered.
pub(crate) fn init(cx: &mut App) {
    let defaults = cx.key_bindings().borrow().bindings().cloned().collect();
    cx.set_global(Defaults(defaults));
    let text = keybindings_path().and_then(|path| std::fs::read_to_string(path).ok());
    let problems = match text {
        Some(text) => reload(&text, cx),
        None => Vec::new(),
    };
    for problem in &problems {
        tracing::warn!("{KEYBINDINGS_FILE} has a mistake: {problem}");
    }
    cx.set_global(StartupProblems(problems));
}

/// Replaces the bindings of extensions and puts them in the key map, over the
/// defaults and under the user's file.
pub(crate) fn set_extension_bindings(bindings: Vec<KeyBinding>, cx: &mut App) {
    // Most installs have no extension keys: the key map is left alone then.
    let had = cx
        .try_global::<ExtensionBindings>()
        .is_some_and(|before| !before.0.is_empty());
    let changed = had || !bindings.is_empty();
    cx.set_global(ExtensionBindings(bindings));
    // Before the defaults are taken there is no key map to rebuild yet.
    if !changed || cx.try_global::<Defaults>().is_none() {
        return;
    }
    let text = keybindings_path().and_then(|path| std::fs::read_to_string(path).ok());
    for problem in reload(text.as_deref().unwrap_or_default(), cx) {
        tracing::warn!("{KEYBINDINGS_FILE} has a mistake: {problem}");
    }
}

/// Mistakes in the file at startup, handed out once.
pub(crate) fn take_startup_problems(cx: &mut App) -> Vec<String> {
    let problems = cx
        .try_global::<StartupProblems>()
        .map(|problems| problems.0.clone())
        .unwrap_or_default();
    if !problems.is_empty() {
        cx.set_global(StartupProblems::default());
    }
    problems
}

/// Replaces the key map with the defaults and the entries in `text` on
/// top. Returns what was wrong with entries, which are left out.
pub(crate) fn reload(text: &str, cx: &mut App) -> Vec<String> {
    let names = keymap::Names(cx.all_action_names().iter().copied().collect());
    let Parsed { entries, problems } = keymap::parse(text, &names);
    let mut problems: Vec<String> = problems.iter().map(Problem::located).collect();
    let defaults = &cx.global::<Defaults>().0;
    let from_extensions = cx
        .try_global::<ExtensionBindings>()
        .map(|bindings| bindings.0.clone())
        .unwrap_or_default();
    let mut bindings: Vec<KeyBinding> = defaults
        .iter()
        .chain(&from_extensions)
        .filter(|binding| !is_removed(binding, &entries))
        .cloned()
        .collect();
    for entry in &entries {
        match user_binding(entry, defaults, cx) {
            Ok(Some(binding)) => bindings.push(binding),
            Ok(None) => {}
            Err(problem) => problems.push(problem),
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    crate::native_menu::refresh(cx);
    problems
}

fn is_removed(binding: &KeyBinding, entries: &[Entry]) -> bool {
    if !entries
        .iter()
        .any(|entry| matches!(entry.op, Op::Remove(_)))
    {
        return false;
    }
    let strokes: Vec<_> = binding
        .keystrokes()
        .iter()
        .map(|stroke| stroke.inner().clone())
        .collect();
    let context = binding.predicate().map(|predicate| predicate.to_string());
    let command = binding.action().name();
    entries
        .iter()
        .any(|entry| entry.removes(command, &strokes, context.as_deref()))
}

/// The binding an entry adds, if it adds one.
fn user_binding(
    entry: &Entry,
    defaults: &[KeyBinding],
    cx: &App,
) -> Result<Option<KeyBinding>, String> {
    let Some(keys) = &entry.keys else {
        return Ok(None);
    };
    let (action, context): (Box<dyn Action>, _) = match &entry.op {
        Op::Remove(_) => return Ok(None),
        Op::Clear => (Box::new(NoAction), entry.context.clone()),
        Op::Bind(command) => {
            let action = cx
                .build_action(command, None)
                .map_err(|err| format!("\"{command}\" cannot be bound to a key: {err}"))?;
            let context = entry
                .context
                .clone()
                .or_else(|| natural_context(command, defaults));
            (action, context)
        }
    };
    let predicate = context
        .map(|context| KeyBindingContextPredicate::parse(&context).map(Rc::new))
        .transpose()
        .map_err(|err| format!("\"{}\": the context is not valid: {err}", keys.text))?;
    KeyBinding::load(&keys.text, action, predicate, false, None, cx)
        .map(|binding| Some(binding.with_meta(USER)))
        .map_err(|err| format!("\"{}\": {err}", keys.text))
}

/// Where a command's default keys apply, which is where new keys for it do.
fn natural_context(command: &str, defaults: &[KeyBinding]) -> Option<String> {
    defaults
        .iter()
        .find(|binding| binding.action().name() == command)
        .map_or_else(
            || keymap::default_context(command).map(str::to_owned),
            |binding| binding.predicate().map(|predicate| predicate.to_string()),
        )
}

/// The keys that run `action`, as `Ctrl+Shift+P`: the user's latest, or
/// else the first default.
pub(crate) fn shortcut(action: &dyn Action, cx: &App) -> Option<String> {
    label(&cx.key_bindings().borrow(), action)
}

/// `text` followed by the keys of `action` in parentheses, as tooltips
/// show them: `Explorer (Ctrl+Shift+E)`.
pub(crate) fn with_shortcut(text: &str, action: &dyn Action, cx: &App) -> String {
    match shortcut(action, cx) {
        Some(keys) => format!("{text} ({keys})"),
        None => text.to_owned(),
    }
}

/// Every binding of the key map, defaults and the user's in the order they
/// were added, as the shortcuts tab lists them.
pub(crate) fn bound(cx: &App) -> Vec<Bound> {
    let no_action = NoAction.name();
    cx.key_bindings()
        .borrow()
        .bindings()
        .map(|binding| {
            let strokes = binding.keystrokes();
            Bound {
                command: binding.action().name().to_owned(),
                binding: Binding {
                    keys: strokes
                        .iter()
                        .map(|stroke| stroke.inner().unparse(keymap::host_os()))
                        .collect::<Vec<_>>()
                        .join(" "),
                    label: strokes
                        .iter()
                        .map(|stroke| keymap::stroke_label(*stroke.modifiers(), stroke.key()))
                        .collect::<Vec<_>>()
                        .join(" "),
                    context: binding.predicate().map(|predicate| predicate.to_string()),
                    source: if binding.meta() == Some(USER) {
                        Source::User
                    } else {
                        Source::Default
                    },
                },
                clears: binding.action().name() == no_action,
            }
        })
        .collect()
}

/// The commands the entries of the key bindings file in `text` bind or
/// remove keys of.
pub(crate) fn touched(text: &str) -> HashSet<String> {
    keymap::parse(text, &keymap::AnyCommand)
        .entries
        .into_iter()
        .filter_map(|entry| match entry.op {
            Op::Bind(command) | Op::Remove(command) => Some(command),
            Op::Clear => None,
        })
        .collect()
}

fn label(keymap: &Keymap, action: &dyn Action) -> Option<String> {
    let bindings: Vec<&KeyBinding> = keymap.bindings_for_action(action).collect();
    let chosen = bindings
        .iter()
        .rev()
        .find(|binding| binding.meta() == Some(USER))
        .or_else(|| bindings.first())?;
    Some(
        chosen
            .keystrokes()
            .iter()
            .map(|stroke| keymap::stroke_label(*stroke.modifiers(), stroke.key()))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

#[cfg(test)]
mod tests {
    use vireo_ui::gpui::{KeyContext, Keystroke};

    use super::*;
    use crate::actions::{Save, ToggleSidebar};

    const CONTEXT: Option<&str> = Some("Workspace");

    fn defaults() -> Vec<KeyBinding> {
        vec![
            KeyBinding::new("ctrl-b", ToggleSidebar, CONTEXT),
            KeyBinding::new("ctrl-k b", ToggleSidebar, CONTEXT),
            KeyBinding::new("ctrl-s", Save, CONTEXT),
        ]
    }

    fn entries(text: &str) -> Vec<Entry> {
        keymap::parse(text, &keymap::AnyCommand).entries
    }

    fn pressed(keymap: &Keymap, keys: &'static str) -> Vec<&'static str> {
        let context = KeyContext::parse("Workspace").expect("valid context");
        let (bindings, _) =
            keymap.bindings_for_input(&[Keystroke::parse(keys).expect("a key")], &[context]);
        bindings
            .iter()
            .map(|binding| binding.action().name())
            .collect()
    }

    #[test]
    fn removals_drop_default_keys() {
        let all = entries(r#"[{ "command": "-workspace::ToggleSidebar" }]"#);
        let kept: Vec<_> = defaults()
            .into_iter()
            .filter(|binding| !is_removed(binding, &all))
            .map(|binding| binding.action().name())
            .collect();
        assert_eq!(kept, ["workspace::Save"]);
        let one = entries(r#"[{ "key": "ctrl-b", "command": "-workspace::ToggleSidebar" }]"#);
        let kept = defaults()
            .into_iter()
            .filter(|binding| !is_removed(binding, &one))
            .count();
        assert_eq!(kept, 2);
    }

    #[test]
    fn the_latest_user_keys_are_shown() {
        let mut bindings = defaults();
        assert_eq!(
            label(&Keymap::new(bindings.clone()), &ToggleSidebar).as_deref(),
            Some("Ctrl+B")
        );
        bindings.push(KeyBinding::new("ctrl-alt-b", ToggleSidebar, CONTEXT).with_meta(USER));
        let keymap = Keymap::new(bindings);
        assert_eq!(
            label(&keymap, &ToggleSidebar).as_deref(),
            Some("Ctrl+Alt+B")
        );
        assert_eq!(label(&keymap, &Save).as_deref(), Some("Ctrl+S"));
    }

    #[test]
    fn a_null_binding_frees_its_key() {
        let mut bindings = defaults();
        bindings.push(KeyBinding::new("ctrl-b", NoAction, CONTEXT).with_meta(USER));
        let keymap = Keymap::new(bindings);
        assert_eq!(pressed(&keymap, "ctrl-b"), Vec::<&str>::new());
        assert_eq!(label(&keymap, &ToggleSidebar).as_deref(), Some("Ctrl+K B"));
        assert_eq!(pressed(&keymap, "ctrl-s"), ["workspace::Save"]);
    }

    #[test]
    fn user_keys_win_over_defaults() {
        let mut bindings = defaults();
        bindings.push(KeyBinding::new("ctrl-s", ToggleSidebar, CONTEXT).with_meta(USER));
        let keymap = Keymap::new(bindings);
        assert_eq!(
            pressed(&keymap, "ctrl-s"),
            ["workspace::ToggleSidebar", "workspace::Save"]
        );
    }
}
