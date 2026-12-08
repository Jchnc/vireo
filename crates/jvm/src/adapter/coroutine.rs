//! Stepping through the code of Kotlin coroutines.
//!
//! The compiler turns a suspend function, and the body of a suspend lambda, into a state
//! machine: a method that is left when it suspends, and entered again, at the line after the call,
//! when the coroutine goes on, maybe on another thread and long after. A step over such a call
//! would end in what the compiler wrote around it, and then in the code of the library that
//! schedules coroutines. So a step over or out in the body of a coroutine is followed:
//!
//! - when the method is left because it suspended, the step is not over: the program goes on
//!   until the coroutine is started again, which is told by a breakpoint where its object's
//!   `invokeSuspend` begins, that the machine reports only for that object, whichever thread the
//!   dispatcher goes on with it on. The breakpoint is there from the start of the step, for a
//!   coroutine can be started again on another thread before the thread that suspended it has
//!   left the method, and a breakpoint set at that point would be too late;
//! - when the method is left because it is done, and it had been suspended on the way, so that
//!   what it returns to is the library's code that goes on with the coroutine that called it, the
//!   same wait is made for that coroutine;
//! - when it is done and no coroutine of the program goes on with it, as with the work that
//!   `launch` starts, which the scope only waits for, the step goes on to the next code of the
//!   program that the thread runs, which is what the library does next on its behalf: the
//!   coroutine that waited for it, or the end of the program. A step out of the frames of the
//!   library would run past the code that goes on. That code may be run by another thread, as
//!   when the work was on another dispatcher than the coroutine that waits for it, so the step
//!   also stops where any coroutine of the program is started: the one that waited for the work
//!   is the next the library goes on with. When none is, the program runs on.
//!
//! Where a coroutine goes on, the step goes into its code, and does not end on the lines the
//! program has no statement on: the one where the state machine dispatches, which is before the
//! first line of the method, and the one of its declaration, which the compiler gives to what it
//! adds around each call. Nor does it end on the line of the call that suspended, which runs
//! once more to take the result.

use super::Adapter;
use super::inspect::Inspector;
use super::target::parameters;
use crate::expr::Target;
use crate::jdwp::{Location, MethodId, Modifier, ObjectId, Step, Suspend, TypeId, Value, kind};

/// The type of what a suspend function takes in last: the coroutine that goes on after it.
const CONTINUATION: &str = "Lkotlin/coroutines/Continuation;";

/// The class of the marker a suspend function returns when it suspends.
const MARKERS: &str = "Lkotlin/coroutines/intrinsics/CoroutineSingletons;";

/// The name of that marker.
const SUSPENDED: &str = "COROUTINE_SUSPENDED";

/// The local variable of a suspend function that holds its coroutine.
const CONTINUATION_LOCAL: &str = "$continuation";

/// The fields that tie a coroutine to the one it goes on with when it is done: `completion` of
/// what the compiler makes of a suspend function or lambda, and `uCont` of the coroutines that
/// functions of the library such as `withContext` start.
const FOLLOWED_FIELDS: &[&str] = &["completion", "uCont"];

/// How many objects of the library may stand between a coroutine and the one it goes on with.
const WRAPPERS: usize = 4;

/// The signature of the method that goes on with a coroutine.
const RESUME_SIGNATURE: &str = "(Ljava/lang/Object;)Ljava/lang/Object;";

/// Whether a method with this name and signature is the body of a suspend function or lambda.
pub fn is_coroutine_body(name: &str, signature: &str) -> bool {
    if !signature.ends_with(")Ljava/lang/Object;") {
        return false;
    }
    (name == "invokeSuspend" && signature == RESUME_SIGNATURE)
        || parameters(signature)
            .last()
            .is_some_and(|last| last == CONTINUATION)
}

/// Where a coroutine that was stepped over goes on: the object, and the breakpoint that tells.
#[derive(Debug)]
struct Wait {
    request: i32,
    coroutine: ObjectId,
}

/// The line of the call that suspended, which is passed on the way back.
#[derive(Debug)]
struct Origin {
    class: TypeId,
    method: MethodId,
    line: i32,
    passed: bool,
}

/// A step over that follows the coroutine it began in.
#[derive(Debug)]
pub struct Watch {
    /// The thread the step began in.
    thread: ObjectId,
    /// The method that was stepped in.
    method: MethodId,
    /// How many frames the thread had.
    depth: usize,
    /// The object of the coroutine, which is the same each time the method is entered again.
    coroutine: ObjectId,
    /// The line the step began at.
    origin: Origin,
    /// The request that tells when the method is left.
    exit: Option<i32>,
    /// What the program goes on until, once the method was left.
    wait: Option<Wait>,
    /// Whether the coroutine went on, and the step goes to the next line of its code.
    landed: bool,
    /// The breakpoints where any coroutine of the program is started, which tell where the code
    /// that goes on after work that nothing waits for is run.
    anywhere: Vec<i32>,
}

impl Adapter {
    /// Begins to follow the step over that is about to be made in `thread`, when it is made in
    /// the body of a coroutine whose object can be told.
    pub(super) fn begin_watch(&mut self, thread: ObjectId) {
        self.watch = self.new_watch(thread);
    }

    fn new_watch(&mut self, thread: ObjectId) -> Option<Watch> {
        let frame = self.top_frame(thread)?;
        let vm = self.vm.as_mut()?;
        let class = frame.at.type_id;
        let methods = vm.methods(class).ok()?;
        let method = methods.iter().find(|method| method.id == frame.at.method)?;
        if !is_coroutine_body(&method.name, &method.signature) {
            return None;
        }
        let lines = vm.lines(class, method.id);
        let line = lines.line_at(frame.at.index)?;
        let depth = vm.conn.frame_count(thread).ok()?;
        let (method_id, lambda) = (method.id, method.name == "invokeSuspend");
        let coroutine = coroutine_of(
            &mut Inspector {
                vm,
                thread,
                frame: Some(frame),
            },
            lambda,
        )?;
        let exit = vm
            .conn
            .request_events(
                kind::METHOD_EXIT_WITH_VALUE,
                Suspend::Thread,
                &[Modifier::Thread(thread), Modifier::ClassOnly(class)],
            )
            .ok()?;
        let wait = watch_resume(vm, coroutine);
        Some(Watch {
            thread,
            method: method_id,
            depth,
            coroutine,
            origin: Origin {
                class,
                method: method_id,
                line,
                passed: false,
            },
            exit: Some(exit),
            wait,
            landed: false,
            anywhere: Vec::new(),
        })
    }

    /// Stops following the step over, and takes back what it asked of the machine.
    pub(super) fn end_watch(&mut self) {
        let (Some(watch), Some(vm)) = (self.watch.take(), &self.vm) else {
            return;
        };
        if let Some(exit) = watch.exit {
            let _ = vm.conn.clear_event(kind::METHOD_EXIT_WITH_VALUE, exit);
        }
        if let Some(wait) = watch.wait {
            let _ = vm.conn.clear_event(kind::BREAKPOINT, wait.request);
        }
        for request in watch.anywhere {
            let _ = vm.conn.clear_event(kind::BREAKPOINT, request);
        }
    }

    /// Whether the request is one that waits for a coroutine to go on.
    pub(super) fn is_resume(&self, request: i32) -> bool {
        self.watch.as_ref().is_some_and(|watch| {
            watch.anywhere.contains(&request)
                || watch
                    .wait
                    .as_ref()
                    .is_some_and(|wait| wait.request == request)
        })
    }

    /// A method that is followed was left, with `value`. When it suspended, the step waits for
    /// its coroutine to go on; when it is done, and returns to what goes on with the coroutine
    /// that called it, for that one.
    pub(super) fn method_left(
        &mut self,
        request: i32,
        thread: ObjectId,
        at: &Location,
        value: &Value,
    ) {
        let Some(watch) = self.watch.as_ref() else {
            return;
        };
        if watch.exit != Some(request) || watch.thread != thread || watch.method != at.method {
            return;
        }
        let (depth, coroutine) = (watch.depth, watch.coroutine);
        let here = self
            .vm
            .as_ref()
            .and_then(|vm| vm.conn.frame_count(thread).ok());
        if here != Some(depth) {
            // A call of the method from itself, further down.
            return;
        }
        if self.is_suspension(thread, value) {
            self.wait_for(coroutine);
        } else if self.returns_to_machinery(thread) {
            match self.caller_of(thread, coroutine) {
                Some(caller) => self.wait_for(caller),
                None => self.step_to_next_code(thread),
            }
        }
    }

    /// Replaces the step, which would leave the frames of the library that called the coroutine
    /// and end where they return to, with a step into whatever code of the program the thread
    /// runs next, and a wait for any coroutine of the program to be started, for the code that
    /// goes on may be run by another thread.
    fn step_to_next_code(&mut self, thread: ObjectId) {
        self.clear_step();
        let (Some(vm), Some(watch)) = (self.vm.as_mut(), self.watch.as_mut()) else {
            return;
        };
        // The coroutine the step began in is done: nothing starts it again.
        if let Some(exit) = watch.exit.take() {
            let _ = vm.conn.clear_event(kind::METHOD_EXIT_WITH_VALUE, exit);
        }
        if let Some(old) = watch.wait.take() {
            let _ = vm.conn.clear_event(kind::BREAKPOINT, old.request);
        }
        watch.anywhere = watch_any_resume(vm);
        if let Ok(request) = self.request_step(thread, Step::Into) {
            self.step_request = Some(request);
        }
    }

    /// Replaces the step, which would end in the code that schedules coroutines, with a wait for
    /// `coroutine` to be started again: the one the step began in, which the wait of the start
    /// of the step is for already, or the one it goes on with.
    fn wait_for(&mut self, coroutine: ObjectId) {
        self.clear_step();
        let (Some(vm), Some(watch)) = (self.vm.as_mut(), self.watch.as_mut()) else {
            return;
        };
        if let Some(exit) = watch.exit.take() {
            let _ = vm.conn.clear_event(kind::METHOD_EXIT_WITH_VALUE, exit);
        }
        if watch
            .wait
            .as_ref()
            .is_some_and(|wait| wait.coroutine == coroutine)
        {
            return;
        }
        if let Some(old) = watch.wait.take() {
            let _ = vm.conn.clear_event(kind::BREAKPOINT, old.request);
        }
        match watch_resume(vm, coroutine) {
            Some(wait) => watch.wait = Some(wait),
            None => self.end_watch(),
        }
    }

    /// Whether the frame that called the method on top of `thread` is code that only goes on
    /// with coroutines: the library's, or what the compiler made without lines.
    fn returns_to_machinery(&mut self, thread: ObjectId) -> bool {
        let Some(vm) = self.vm.as_mut() else {
            return false;
        };
        let Some((_, caller)) = vm
            .conn
            .frames(thread, 1, Some(1))
            .ok()
            .and_then(|frames| frames.into_iter().next())
        else {
            return false;
        };
        let library = vm
            .signature(caller.type_id)
            .is_ok_and(|signature| is_library(&signature));
        library || vm.lines(caller.type_id, caller.method).lines.is_empty()
    }

    /// The coroutine that `coroutine` goes on with when it is done: the one that called it,
    /// when it is code of the program. A function of the library that the program calls with a
    /// lambda, such as `withContext`, stands between the lambda and its caller, with the caller
    /// in a field of it.
    fn caller_of(&mut self, thread: ObjectId, coroutine: ObjectId) -> Option<ObjectId> {
        let mut inspector = self.inspector_for(thread, None).ok()?;
        let mut current = coroutine;
        for _ in 0..WRAPPERS {
            let next = FOLLOWED_FIELDS.iter().find_map(|name| {
                match inspector.field(&Value::Object(b'L', current), name).ok()? {
                    Value::Object(_, id) if id != 0 => Some(id),
                    _ => None,
                }
            })?;
            if is_program_coroutine(inspector.vm, next) {
                return Some(next);
            }
            current = next;
        }
        None
    }

    /// Whether `value`, returned by a method of `thread`, is the mark of a suspension.
    fn is_suspension(&mut self, thread: ObjectId, value: &Value) -> bool {
        let Value::Object(_, id) = *value else {
            return false;
        };
        if id == 0 {
            return false;
        }
        let Ok(mut inspector) = self.inspector_for(thread, None) else {
            return false;
        };
        let is_marker = inspector
            .vm
            .conn
            .object_type(id)
            .and_then(|(_, class)| inspector.vm.signature(class))
            .is_ok_and(|signature| &*signature == MARKERS);
        is_marker
            && inspector
                .field(value, "name")
                .ok()
                .and_then(|name| inspector.string_of(&name))
                .is_some_and(|name| name == SUSPENDED)
    }

    /// A coroutine is started again, or another one is: when it is the one that is waited for,
    /// or any is, the step goes into its code, which is said by `true`.
    pub(super) fn coroutine_resumed(&mut self, request: i32, thread: ObjectId) -> bool {
        if self
            .watch
            .as_ref()
            .is_some_and(|watch| watch.anywhere.contains(&request))
        {
            self.stop_waiting_anywhere();
            return self.step_into_code(thread);
        }
        let Some(wait) = self
            .watch
            .as_ref()
            .and_then(|watch| watch.wait.as_ref())
            .map(|wait| (wait.request, wait.coroutine))
        else {
            return false;
        };
        let Some(frame) = self.top_frame(thread) else {
            return false;
        };
        let Ok(mut inspector) = self.inspector_for(thread, Some(frame)) else {
            return false;
        };
        if coroutine_of(&mut inspector, true) != Some(wait.1) {
            return false;
        }
        let _ = inspector.vm.conn.clear_event(kind::BREAKPOINT, wait.0);
        let exit = self.watch.as_mut().and_then(|watch| {
            watch.wait = None;
            watch.landed = true;
            watch.exit.take()
        });
        // It may have gone on before the thread that began the step left the method.
        if let (Some(exit), Some(vm)) = (exit, self.vm.as_ref()) {
            let _ = vm.conn.clear_event(kind::METHOD_EXIT_WITH_VALUE, exit);
        }
        self.step_into_code(thread)
    }

    /// Takes back the breakpoints that wait for any coroutine to be started.
    fn stop_waiting_anywhere(&mut self) {
        let (Some(watch), Some(vm)) = (self.watch.as_mut(), self.vm.as_ref()) else {
            return;
        };
        for request in watch.anywhere.drain(..) {
            let _ = vm.conn.clear_event(kind::BREAKPOINT, request);
        }
    }

    /// Goes on with a step into the code of the coroutine that was started in `thread`.
    fn step_into_code(&mut self, thread: ObjectId) -> bool {
        self.clear_step();
        match self.request_step(thread, Step::Into) {
            Ok(request) => {
                self.step_request = Some(request);
                self.resume_machine();
                true
            }
            Err(_) => false,
        }
    }

    /// Whether a step ended where the program has no statement: on the line where the state
    /// machine of a coroutine dispatches, or on the line of the call that was suspended, which
    /// is run again to take the result. The step then goes on.
    pub(super) fn is_in_between(&mut self, at: &Location) -> bool {
        let Some(vm) = self.vm.as_mut() else {
            return false;
        };
        let Ok(methods) = vm.methods(at.type_id) else {
            return false;
        };
        let Some(method) = methods.iter().find(|method| method.id == at.method) else {
            return false;
        };
        if !is_coroutine_body(&method.name, &method.signature) {
            return false;
        }
        let lines = vm.lines(at.type_id, at.method);
        let Some(first) = lines
            .lines
            .iter()
            .min_by_key(|(index, _)| *index)
            .map(|(_, line)| *line)
        else {
            // What the compiler made to go on with a function has no lines at all.
            return true;
        };
        let line = lines.line_at(at.index);
        // Before the first line there is code that has none, and the first line is the one of
        // the declaration, which both are the compiler's.
        let has_body = lines.lines.iter().any(|(_, line)| *line != first);
        if has_body && (line.is_none() || line == Some(first)) {
            return true;
        }
        // The call that suspended, after the coroutine went on.
        match self.watch.as_mut() {
            Some(watch)
                if watch.landed
                    && !watch.origin.passed
                    && watch.origin.class == at.type_id
                    && watch.origin.method == at.method
                    && line == Some(watch.origin.line) =>
            {
                watch.origin.passed = true;
                true
            }
            _ => false,
        }
    }
}

/// Whether the coroutine `object` is the program's own, and not the library's, and so has the
/// `invokeSuspend` that it goes on with.
fn is_program_coroutine(vm: &mut super::vm::Vm, object: ObjectId) -> bool {
    let Ok((_, class)) = vm.conn.object_type(object) else {
        return false;
    };
    let library = vm
        .signature(class)
        .is_ok_and(|signature| is_library(&signature));
    !library && resume_point(vm, object).is_some()
}

/// Whether a type is one of the system's or of the language's libraries, whose code a step does
/// not go into and whose coroutines are not the program's.
fn is_library(signature: &str) -> bool {
    ["Lkotlin", "Ljava", "Ljavax/", "Ljdk/", "Lsun/", "Lcom/sun/"]
        .iter()
        .any(|prefix| signature.starts_with(prefix))
}

/// Asks the machine to stop the program where any coroutine of the program is started, which is
/// in the `invokeSuspend` of the classes the compiler makes of its suspend lambdas and of the
/// functions that suspend. Those classes have a `$` in their names. Returns the requests.
fn watch_any_resume(vm: &mut super::vm::Vm) -> Vec<i32> {
    let Ok(classes) = vm.conn.all_classes() else {
        return Vec::new();
    };
    let mut requests = Vec::new();
    for class in classes {
        if !class.prepared
            || class.type_tag != 1
            || !class.signature.contains('$')
            || is_library(&class.signature)
        {
            continue;
        }
        vm.learn(&class);
        let Some(at) = resume_location(vm, class.id) else {
            continue;
        };
        if let Ok(request) =
            vm.conn
                .request_events(kind::BREAKPOINT, Suspend::All, &[Modifier::Location(at)])
        {
            requests.push(request);
        }
    }
    requests
}

/// Asks the machine to stop the program where `coroutine` is started again, which only that
/// object does when the machine can tell, so that the other coroutines of its class, which other
/// threads run at the same time, do not stop it.
fn watch_resume(vm: &mut super::vm::Vm, coroutine: ObjectId) -> Option<Wait> {
    let at = resume_point(vm, coroutine)?;
    let ask = |modifiers: &[Modifier]| {
        vm.conn
            .request_events(kind::BREAKPOINT, Suspend::All, modifiers)
            .ok()
    };
    let request = ask(&[Modifier::Location(at), Modifier::InstanceOnly(coroutine)])
        .or_else(|| ask(&[Modifier::Location(at)]))?;
    Some(Wait { request, coroutine })
}

/// Where a coroutine is started again: the first instruction of the `invokeSuspend` of its
/// class, which is where the library goes on with it. `None` when its class has none, as the
/// library's coroutines have not, that nothing of the program is waiting for.
fn resume_point(vm: &mut super::vm::Vm, coroutine: ObjectId) -> Option<Location> {
    let (_, class) = vm.conn.object_type(coroutine).ok()?;
    resume_location(vm, class)
}

/// [`resume_point`] of a class.
fn resume_location(vm: &mut super::vm::Vm, class: TypeId) -> Option<Location> {
    let methods = vm.methods(class).ok()?;
    let method = methods
        .iter()
        .find(|method| method.name == "invokeSuspend" && method.signature == RESUME_SIGNATURE)?;
    Some(Location {
        type_tag: 1,
        type_id: class,
        method: method.id,
        index: 0,
    })
}

/// The object of the coroutine a frame is in: the `this` of the body of a lambda, and of the
/// method that goes on with a coroutine, and the local variable the compiler keeps it in for a
/// function.
fn coroutine_of(inspector: &mut Inspector<'_>, lambda: bool) -> Option<ObjectId> {
    let value = if lambda {
        inspector.this().ok()?
    } else {
        inspector.variable(CONTINUATION_LOCAL).ok()??
    };
    match value {
        Value::Object(_, id) if id != 0 => Some(id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_of_a_suspend_function_or_lambda_is_told_by_its_signature() {
        assert!(is_coroutine_body(
            "fetch",
            "(ILkotlin/coroutines/Continuation;)Ljava/lang/Object;"
        ));
        assert!(is_coroutine_body(
            "invokeSuspend",
            "(Ljava/lang/Object;)Ljava/lang/Object;"
        ));
        // Neither takes a coroutine that goes on, nor gives an object back.
        assert!(!is_coroutine_body("main", "([Ljava/lang/String;)V"));
        assert!(!is_coroutine_body(
            "later",
            "(Lkotlin/coroutines/Continuation;)V"
        ));
        assert!(!is_coroutine_body("get", "(I)Ljava/lang/Object;"));
        assert!(!is_coroutine_body(
            "run",
            "(Ljava/lang/Object;)Ljava/lang/Object;"
        ));
    }
}
