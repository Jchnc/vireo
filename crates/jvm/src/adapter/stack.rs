//! The threads and the stack of the program, and the values in it: what the editor asks
//! of a program that is stopped.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde_json::{Value, json};

use super::Adapter;
use super::coroutine::is_coroutine_body;
use super::inspect::{Children, ELEMENT_LIMIT, Frame, Shown};
use super::run::SYSTEM_THREADS;
use crate::expr::{self, Target};
use crate::jdwp::{ObjectId, TypeId, Value as JavaValue};
use crate::signature::simple_name;

/// What a number given to the editor stands for.
#[derive(Debug, Clone)]
enum Handle {
    /// A frame of a thread.
    Frame { thread: ObjectId, frame: Frame },
    /// The variables of a frame.
    Locals { thread: ObjectId, frame: Frame },
    /// The static fields of the class of a frame.
    Statics {
        thread: ObjectId,
        frame: Frame,
        class: TypeId,
    },
    /// What a value holds.
    Inside {
        thread: ObjectId,
        frame: Option<Frame>,
        children: Children,
        /// The expression that gives the value.
        path: String,
    },
}

/// The numbers given to the editor for frames and for values that hold more, which mean
/// nothing once the program goes on.
#[derive(Default)]
pub struct Handles {
    next: i64,
    all: HashMap<i64, Handle>,
}

impl Handles {
    /// Forgets all, for the program went on.
    pub fn clear(&mut self) {
        self.all.clear();
    }

    fn add(&mut self, handle: Handle) -> i64 {
        self.next += 1;
        self.all.insert(self.next, handle);
        self.next
    }

    fn get(&self, id: i64) -> Option<Handle> {
        self.all.get(&id).cloned()
    }
}

fn number(arguments: &Value, name: &str) -> Option<u64> {
    arguments.get(name).and_then(Value::as_u64)
}

/// How a frame is called: the class and the method, and for the body of a lambda, which the
/// compiler makes a class of, named by the function around it and a number, the function and what
/// it is: a lambda, or the coroutine of a function, which has no code of the program's.
fn frame_title(class: &str, method: &str, generated: bool) -> String {
    let parts: Vec<&str> = class
        .rsplit('.')
        .next()
        .unwrap_or(class)
        .split('$')
        .collect();
    // `Main$work$1`, or `Main$work$text$1` for a lambda that a variable or a call of the
    // function names: the function around it is the second.
    if let [outer, function, .., number] = parts[..]
        && !number.is_empty()
        && number.chars().all(|ch| ch.is_ascii_digit())
        && matches!(method, "invoke" | "invokeSuspend")
    {
        let kind = if generated { "coroutine" } else { "lambda" };
        return format!("{outer}.{function} ({kind})");
    }
    format!("{}.{method}", simple_name(class))
}

impl Adapter {
    pub(super) fn threads(&mut self) -> Result<Value, String> {
        let vm = self.vm_ref()?;
        let ids = vm.conn.all_threads().map_err(|error| error.to_string())?;
        let mut threads = Vec::new();
        for id in ids {
            let name = vm.conn.thread_name(id).unwrap_or_default();
            if SYSTEM_THREADS.iter().any(|system| name.starts_with(system)) {
                continue;
            }
            threads.push(json!({"id": id, "name": name}));
        }
        Ok(json!({"threads": threads}))
    }

    pub(super) fn stack_trace(&mut self, arguments: &Value) -> Result<Value, String> {
        let thread = number(arguments, "threadId").ok_or("The request has no thread.")?;
        let start =
            number(arguments, "startFrame").map_or(0, |start| usize::try_from(start).unwrap_or(0));
        let levels = number(arguments, "levels")
            .filter(|levels| *levels > 0)
            .and_then(|levels| usize::try_from(levels).ok());
        let vm = self.vm_ref()?;
        let total = vm
            .conn
            .frame_count(thread)
            .map_err(|error| error.to_string())?;
        let frames = vm
            .conn
            .frames(thread, start, levels)
            .map_err(|error| error.to_string())?;
        let mut out = Vec::new();
        for (depth, (id, at)) in frames.into_iter().enumerate() {
            let frame = Frame {
                depth: start + depth,
                id,
                at,
            };
            out.push(self.frame_json(thread, frame));
        }
        Ok(json!({"stackFrames": out, "totalFrames": total}))
    }

    /// A frame as the editor is told of it, with the number it is asked for by.
    fn frame_json(&mut self, thread: ObjectId, frame: Frame) -> Value {
        let (class, method, index) = (frame.at.type_id, frame.at.method, frame.at.index);
        let handle = self.handles.add(Handle::Frame { thread, frame });
        let Some(vm) = self.vm.as_mut() else {
            return json!({"id": handle, "name": "?", "line": 0, "column": 0});
        };
        let class_name = vm.name(class).unwrap_or_default();
        let found = vm.methods(class).ok().and_then(|methods| {
            methods
                .iter()
                .find(|candidate| candidate.id == method)
                .cloned()
        });
        let method_name = found
            .as_ref()
            .map(|found| found.name.clone())
            .unwrap_or_default();
        let lines = vm.lines(class, method);
        let line = lines.line_at(index).unwrap_or(0);
        // What the compiler makes to go on with a coroutine has no lines, and is no code to
        // look at.
        let generated = lines.lines.is_empty()
            && found
                .as_ref()
                .is_some_and(|found| is_coroutine_body(&found.name, &found.signature));
        let signature = vm.signature(class).unwrap_or_default();
        let source = vm.source_file(class).ok().flatten();
        let package = crate::signature::package_of(&signature);
        let path = source
            .as_ref()
            .and_then(|name| self.sources.find(&package, name));
        let name = frame_title(&class_name, &method_name, generated);
        let mut json = json!({
            "id": handle,
            "name": name,
            "line": line,
            "column": 1,
        });
        match (source, path) {
            (Some(name), Some(path)) => {
                json["source"] = json!({"name": &*name, "path": path.display().to_string()});
                // What has no lines is made by the compiler, as the `main` that Kotlin adds to
                // call yours, and is no code to look at.
                if lines.lines.is_empty() {
                    json["presentationHint"] = json!("subtle");
                }
            }
            (Some(name), None) => {
                json["source"] = json!({"name": &*name});
                json["presentationHint"] = json!("subtle");
            }
            _ => json["presentationHint"] = json!("subtle"),
        }
        json
    }

    pub(super) fn scopes(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = number(arguments, "frameId")
            .and_then(|id| i64::try_from(id).ok())
            .ok_or("The request has no frame.")?;
        let Some(Handle::Frame { thread, frame }) = self.handles.get(id) else {
            return Err("The frame is gone: the program went on.".to_owned());
        };
        let mut scopes = vec![json!({
            "name": "Locals",
            "variablesReference": self.handles.add(Handle::Locals { thread, frame }),
            "expensive": false,
        })];
        let class = frame.at.type_id;
        let has_statics = {
            let mut inspector = self.inspector_for(thread, Some(frame))?;
            inspector
                .static_fields(class)
                .is_ok_and(|fields| !fields.is_empty())
        };
        if has_statics {
            scopes.push(json!({
                "name": "Static",
                "variablesReference": self.handles.add(Handle::Statics { thread, frame, class }),
                "expensive": false,
            }));
        }
        Ok(json!({"scopes": scopes}))
    }

    /// What a value holds, as a number the editor asks about.
    fn children_handle(
        &mut self,
        shown: &Shown,
        thread: ObjectId,
        frame: Option<Frame>,
        path: &str,
    ) -> i64 {
        if shown.children == Children::None {
            return 0;
        }
        self.handles.add(Handle::Inside {
            thread,
            frame,
            children: shown.children.clone(),
            path: path.to_owned(),
        })
    }

    /// A variable as the editor is told of it.
    fn variable_json(
        &mut self,
        name: &str,
        value: &JavaValue,
        (thread, frame): (ObjectId, Option<Frame>),
        path: &str,
    ) -> Value {
        let shown = match self.inspector_for(thread, frame) {
            Ok(mut inspector) => inspector.show(value),
            Err(error) => Shown {
                text: error,
                type_name: String::new(),
                children: Children::None,
            },
        };
        let reference = self.children_handle(&shown, thread, frame, path);
        json!({
            "name": name,
            "value": shown.text,
            "type": shown.type_name,
            "variablesReference": reference,
            "evaluateName": path,
        })
    }

    pub(super) fn variables(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = number(arguments, "variablesReference")
            .and_then(|id| i64::try_from(id).ok())
            .ok_or("The request has no reference.")?;
        let handle = self
            .handles
            .get(id)
            .ok_or("That is gone: the program went on.")?;
        let mut out = Vec::new();
        match handle {
            Handle::Frame { .. } => {}
            Handle::Locals { thread, frame } => {
                let locals = {
                    let mut inspector = self.inspector_for(thread, Some(frame))?;
                    inspector.locals().map_err(|error| error.to_string())?
                };
                match locals {
                    Some(locals) => {
                        for (name, value) in locals {
                            let path = name.clone();
                            out.push(self.variable_json(
                                &name,
                                &value,
                                (thread, Some(frame)),
                                &path,
                            ));
                        }
                    }
                    None => out.push(json!({
                        "name": "(variable names)",
                        "value": "compile with -g to see them",
                        "variablesReference": 0,
                    })),
                }
            }
            Handle::Statics {
                thread,
                frame,
                class,
            } => {
                let statics = {
                    let mut inspector = self.inspector_for(thread, Some(frame))?;
                    inspector
                        .static_fields(class)
                        .map_err(|error| error.to_string())?
                };
                for (name, value) in statics {
                    let path = name.clone();
                    out.push(self.variable_json(&name, &value, (thread, Some(frame)), &path));
                }
            }
            Handle::Inside {
                thread,
                frame,
                children,
                path,
            } => {
                for (name, value, evaluate) in self.members(thread, frame, &children, &path)? {
                    out.push(self.variable_json(&name, &value, (thread, frame), &evaluate));
                }
            }
        }
        Ok(json!({"variables": out}))
    }

    /// What a value holds: the name of each part, its value, and the expression that gives it.
    fn members(
        &mut self,
        thread: ObjectId,
        frame: Option<Frame>,
        children: &Children,
        path: &str,
    ) -> Result<Vec<(String, JavaValue, String)>, String> {
        let mut inspector = self.inspector_for(thread, frame)?;
        let failed = |error: crate::jdwp::Error| error.to_string();
        Ok(match children {
            Children::None => Vec::new(),
            Children::Object(id) => inspector
                .object_fields(*id)
                .map_err(failed)?
                .into_iter()
                .map(|(name, value, _)| {
                    let evaluate = format!("{path}.{name}");
                    (name, value, evaluate)
                })
                .collect(),
            Children::Array(id, length) => {
                let values = inspector.array_elements(*id, 0, *length).map_err(failed)?;
                values
                    .into_iter()
                    .enumerate()
                    .map(|(at, value)| (format!("[{at}]"), value, format!("{path}[{at}]")))
                    .collect()
            }
            Children::Collection(id) => inspector
                .collection_elements(*id)?
                .into_iter()
                .take(ELEMENT_LIMIT)
                .enumerate()
                .map(|(at, value)| (format!("[{at}]"), value, format!("{path}.toArray()[{at}]")))
                .collect(),
            Children::Pairs(pairs) => pairs
                .iter()
                .map(|(name, value)| (name.clone(), *value, format!("{path}.{name}")))
                .collect(),
        })
    }

    pub(super) fn set_variable(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = number(arguments, "variablesReference")
            .and_then(|id| i64::try_from(id).ok())
            .ok_or("The request has no reference.")?;
        let name = arguments["name"]
            .as_str()
            .ok_or("The request has no name.")?
            .to_owned();
        let text = arguments["value"]
            .as_str()
            .ok_or("The request has no value.")?
            .to_owned();
        let handle = self
            .handles
            .get(id)
            .ok_or("That is gone: the program went on.")?;
        let (thread, frame) = match &handle {
            Handle::Locals { thread, frame } | Handle::Statics { thread, frame, .. } => {
                (*thread, Some(*frame))
            }
            Handle::Inside { thread, frame, .. } => (*thread, *frame),
            Handle::Frame { .. } => return Err("That cannot be changed.".to_owned()),
        };
        let parsed = expr::parse(&text)?;
        let mut inspector = self.inspector_for(thread, frame)?;
        let value = expr::evaluate(&parsed, &mut inspector)?;
        match &handle {
            Handle::Locals { .. } | Handle::Statics { .. } => {
                inspector.assign_variable(&name, &value)?;
            }
            Handle::Inside { children, .. } => match children {
                Children::Object(object) => {
                    inspector.assign_field(
                        &JavaValue::Object(crate::jdwp::TAG_OBJECT, *object),
                        &name,
                        &value,
                    )?;
                }
                Children::Array(array, _) => {
                    let index = name
                        .trim_matches(|ch| ch == '[' || ch == ']')
                        .parse::<i32>()
                        .map_err(|_| "That is no element.".to_owned())?;
                    inspector.assign_element(
                        &JavaValue::Object(crate::jdwp::TAG_ARRAY, *array),
                        index,
                        &value,
                    )?;
                }
                _ => return Err("That cannot be changed.".to_owned()),
            },
            Handle::Frame { .. } => {}
        }
        // The new value is read again, since the program may have turned it into another.
        let again = match &handle {
            Handle::Locals { .. } | Handle::Statics { .. } => {
                inspector.variable(&name)?.unwrap_or(value)
            }
            _ => value,
        };
        let shown = inspector.show(&again);
        let reference = self.children_handle(&shown, thread, frame, &name);
        Ok(json!({"value": shown.text, "type": shown.type_name, "variablesReference": reference}))
    }

    pub(super) fn evaluate(&mut self, arguments: &Value) -> Result<Value, String> {
        let text = arguments["expression"]
            .as_str()
            .ok_or("The request has no expression.")?
            .trim()
            .to_owned();
        let known = number(arguments, "frameId")
            .and_then(|id| i64::try_from(id).ok())
            .and_then(|id| self.handles.get(id));
        let (thread, frame) = if let Some(Handle::Frame { thread, frame }) = known {
            (thread, Some(frame))
        } else {
            let stopped = self
                .stopped
                .ok_or("The program is running: stop it to look at its values.")?;
            (stopped.thread, self.top_frame(stopped.thread))
        };
        let value = self.eval_in(thread, frame, &text)?;
        let shown = self.inspector_for(thread, frame)?.show(&value);
        let reference = self.children_handle(&shown, thread, frame, &text);
        Ok(json!({"result": shown.text, "type": shown.type_name, "variablesReference": reference}))
    }

    pub(super) fn exception_info(&mut self, arguments: &Value) -> Result<Value, String> {
        let thread = number(arguments, "threadId").ok_or("The request has no thread.")?;
        let exception = self
            .stopped
            .and_then(|stop| stop.exception)
            .ok_or("The program did not stop on an exception.")?;
        let mut inspector = self.inspector_for(thread, None)?;
        let (_, class) = inspector
            .vm
            .conn
            .object_type(exception)
            .map_err(|error| error.to_string())?;
        let name = inspector
            .vm
            .name(class)
            .map_err(|error| error.to_string())?;
        let message = inspector.message_of(exception);
        let trace = self.trace_text(thread);
        Ok(json!({
            "exceptionId": name,
            "description": message,
            "breakMode": "always",
            "details": {
                "message": message,
                "typeName": simple_name(&name),
                "fullTypeName": name,
                "stackTrace": trace,
            }
        }))
    }

    /// The stack of a thread as Java prints it: `at app.Main.run(Main.java:12)`.
    fn trace_text(&mut self, thread: ObjectId) -> String {
        let Some(vm) = self.vm.as_mut() else {
            return String::new();
        };
        let frames = vm.conn.frames(thread, 0, Some(40)).unwrap_or_default();
        let mut out = String::new();
        for (_, at) in frames {
            let class = vm.name(at.type_id).unwrap_or_default();
            let method = vm
                .methods(at.type_id)
                .ok()
                .and_then(|methods| {
                    methods
                        .iter()
                        .find(|method| method.id == at.method)
                        .map(|found| found.name.clone())
                })
                .unwrap_or_default();
            let file = vm.source_file(at.type_id).ok().flatten();
            let line = vm.lines(at.type_id, at.method).line_at(at.index);
            let place = match (file, line) {
                (Some(file), Some(line)) => format!("{file}:{line}"),
                (Some(file), None) => file.to_string(),
                _ => "Unknown Source".to_owned(),
            };
            let _ = writeln!(out, "at {class}.{method}({place})");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lambda_is_called_by_the_function_around_it() {
        assert_eq!(
            frame_title("demo.MainKt$main$1", "invokeSuspend", false),
            "MainKt.main (lambda)"
        );
        assert_eq!(
            frame_title("demo.MainKt$work$1", "invokeSuspend", true),
            "MainKt.work (coroutine)"
        );
        assert_eq!(
            frame_title("demo.MainKt$load$text$1", "invokeSuspend", false),
            "MainKt.load (lambda)"
        );
        assert_eq!(frame_title("demo.Main", "run", false), "Main.run");
        assert_eq!(frame_title("demo.Main$Inner", "run", false), "Inner.run");
        assert_eq!(frame_title("Demo$1", "run", false), "1.run");
    }
}
