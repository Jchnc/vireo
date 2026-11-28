//! What the adapter knows of the program: the connection, and what it has asked of it that
//! does not change, such as the methods of a class.

use std::collections::HashMap;
use std::sync::Arc;

use crate::jdwp::{
    ClassEntry, Connection, Error, Field, LineTable, Method, MethodId, Slot, TypeId,
};
use crate::signature::java_name;

/// What is known of one type.
#[derive(Default)]
struct Known {
    signature: Option<Arc<str>>,
    methods: Option<Arc<Vec<Method>>>,
    fields: Option<Arc<Vec<Field>>>,
    superclass: Option<TypeId>,
    interfaces: Option<Arc<Vec<TypeId>>>,
    lines: HashMap<MethodId, Arc<LineTable>>,
    slots: HashMap<MethodId, Option<Arc<Vec<Slot>>>>,
}

/// The program, as the adapter sees it.
pub struct Vm {
    /// The connection to the machine.
    pub conn: Arc<Connection>,
    known: HashMap<TypeId, Known>,
    by_name: HashMap<String, Option<TypeId>>,
    /// The file each type was compiled from, when the compiler said.
    sources: HashMap<TypeId, Option<Arc<str>>>,
}

impl Vm {
    /// A program reached over `conn`.
    pub fn new(conn: Arc<Connection>) -> Self {
        Self {
            conn,
            known: HashMap::new(),
            by_name: HashMap::new(),
            sources: HashMap::new(),
        }
    }

    /// Remembers a type that an event or a list named, so that its signature is not asked.
    pub fn learn(&mut self, entry: &ClassEntry) {
        self.known.entry(entry.id).or_default().signature =
            Some(Arc::from(entry.signature.as_str()));
    }

    /// Forgets what was learned of the types `ids`, whose code was replaced.
    pub fn forget(&mut self, ids: &[TypeId]) {
        for id in ids {
            // The signature stays: it is the type's name, which code does not change.
            let signature = self.known.remove(id).and_then(|known| known.signature);
            self.sources.remove(id);
            if signature.is_some() {
                self.known.entry(*id).or_default().signature = signature;
            }
        }
    }

    /// The signature of a type: `Lapp/Main;`.
    pub fn signature(&mut self, id: TypeId) -> Result<Arc<str>, Error> {
        if let Some(signature) = self
            .known
            .get(&id)
            .and_then(|known| known.signature.clone())
        {
            return Ok(signature);
        }
        let signature: Arc<str> = Arc::from(self.conn.signature(id)?.as_str());
        self.known.entry(id).or_default().signature = Some(signature.clone());
        Ok(signature)
    }

    /// The name of a type as Java writes it: `app.Main`.
    pub fn name(&mut self, id: TypeId) -> Result<String, Error> {
        Ok(java_name(&self.signature(id)?))
    }

    /// The methods a type declares.
    pub fn methods(&mut self, id: TypeId) -> Result<Arc<Vec<Method>>, Error> {
        if let Some(methods) = self.known.get(&id).and_then(|known| known.methods.clone()) {
            return Ok(methods);
        }
        let methods = Arc::new(self.conn.methods(id)?);
        self.known.entry(id).or_default().methods = Some(methods.clone());
        Ok(methods)
    }

    /// The fields a type declares.
    pub fn fields(&mut self, id: TypeId) -> Result<Arc<Vec<Field>>, Error> {
        if let Some(fields) = self.known.get(&id).and_then(|known| known.fields.clone()) {
            return Ok(fields);
        }
        let fields = Arc::new(self.conn.fields(id)?);
        self.known.entry(id).or_default().fields = Some(fields.clone());
        Ok(fields)
    }

    /// The class a class extends; zero for `Object`, and for what is not a class.
    pub fn superclass(&mut self, id: TypeId) -> TypeId {
        if let Some(superclass) = self.known.get(&id).and_then(|known| known.superclass) {
            return superclass;
        }
        let superclass = self.conn.superclass(id).unwrap_or(0);
        self.known.entry(id).or_default().superclass = Some(superclass);
        superclass
    }

    /// The interfaces a type implements directly.
    pub fn interfaces(&mut self, id: TypeId) -> Arc<Vec<TypeId>> {
        if let Some(interfaces) = self
            .known
            .get(&id)
            .and_then(|known| known.interfaces.clone())
        {
            return interfaces;
        }
        let interfaces = Arc::new(self.conn.interfaces(id).unwrap_or_default());
        self.known.entry(id).or_default().interfaces = Some(interfaces.clone());
        interfaces
    }

    /// The classes from `id` up to `Object`, the nearest first.
    pub fn lineage(&mut self, id: TypeId) -> Vec<TypeId> {
        let mut classes = Vec::new();
        let mut current = id;
        while current != 0 && classes.len() < 64 {
            classes.push(current);
            current = self.superclass(current);
        }
        classes
    }

    /// The name of the file a type was compiled from, when the compiler kept it.
    pub fn source_file(&mut self, id: TypeId) -> Result<Option<Arc<str>>, Error> {
        if let Some(source) = self.sources.get(&id) {
            return Ok(source.clone());
        }
        let source = match self.conn.source_file(id) {
            Ok(name) => Some(Arc::from(name.as_str())),
            Err(error) if error.code() == Some(101) => None,
            Err(error) => return Err(error),
        };
        self.sources.insert(id, source.clone());
        Ok(source)
    }

    /// The lines of a method.
    pub fn lines(&mut self, class: TypeId, method: MethodId) -> Arc<LineTable> {
        if let Some(lines) = self
            .known
            .get(&class)
            .and_then(|known| known.lines.get(&method).cloned())
        {
            return lines;
        }
        // A method without code, or compiled without lines, has no lines to give.
        let lines = Arc::new(self.conn.line_table(class, method).unwrap_or_default());
        self.known
            .entry(class)
            .or_default()
            .lines
            .insert(method, lines.clone());
        lines
    }

    /// The variables of a method that the compiler kept the names of; `None` when it did not.
    pub fn slots(
        &mut self,
        class: TypeId,
        method: MethodId,
    ) -> Result<Option<Arc<Vec<Slot>>>, Error> {
        if let Some(slots) = self
            .known
            .get(&class)
            .and_then(|known| known.slots.get(&method).cloned())
        {
            return Ok(slots);
        }
        let slots = match self.conn.variable_table(class, method) {
            Ok(slots) => Some(Arc::new(slots)),
            Err(error) if error.code() == Some(101) => None,
            Err(error) => return Err(error),
        };
        self.known
            .entry(class)
            .or_default()
            .slots
            .insert(method, slots.clone());
        Ok(slots)
    }

    /// The loaded class called `name`, as Java writes it: `app.Main`.
    pub fn find_class(&mut self, name: &str) -> Result<Option<TypeId>, Error> {
        if let Some(found) = self.by_name.get(name) {
            return Ok(*found);
        }
        let signature = crate::signature::class_signature(name);
        let found = self
            .conn
            .classes_by_signature(&signature)?
            .into_iter()
            .find(|entry| entry.prepared)
            .map(|entry| {
                self.learn(&entry);
                entry.id
            });
        if found.is_some() {
            self.by_name.insert(name.to_owned(), found);
        }
        Ok(found)
    }

    /// The method `name` that `class` or what it extends or implements has, with a signature
    /// that `accepts`; the one of the nearest class, as the machine would pick.
    pub fn find_method(
        &mut self,
        class: TypeId,
        name: &str,
        accepts: &mut dyn FnMut(&Method) -> bool,
    ) -> Result<Option<(TypeId, Method)>, Error> {
        let mut queue = vec![class];
        let mut seen = Vec::new();
        while let Some(current) = queue.first().copied() {
            queue.remove(0);
            if current == 0 || seen.contains(&current) {
                continue;
            }
            seen.push(current);
            let methods = self.methods(current)?;
            if let Some(method) = methods
                .iter()
                .find(|method| method.name == name && accepts(method))
            {
                return Ok(Some((current, method.clone())));
            }
            queue.push(self.superclass(current));
            queue.extend(self.interfaces(current).iter().copied());
        }
        Ok(None)
    }

    /// Whether `class`, or something it extends or implements, is called `name`.
    pub fn is_a(&mut self, class: TypeId, name: &str) -> Result<bool, Error> {
        let mut queue = vec![class];
        let mut seen = Vec::new();
        while let Some(current) = queue.pop() {
            if current == 0 || seen.contains(&current) {
                continue;
            }
            seen.push(current);
            if self.name(current)? == name {
                return Ok(true);
            }
            queue.push(self.superclass(current));
            queue.extend(self.interfaces(current).iter().copied());
        }
        Ok(false)
    }
}
