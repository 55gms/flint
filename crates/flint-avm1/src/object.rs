//! Heap objects: properties shaped by hidden classes, a prototype, and what
//! kind of built-in object it is.

use std::rc::Rc;

use flint_heap::{Atom, ObjRef, PropMap, Trace};

use crate::compile::FuncDef;
use crate::interp::{Scope, TraceScope};
use crate::value::Value;
use crate::{Avm1, Avm1Host, DisplayId, Res};

/// Property attributes (ASSetPropFlags bits).
pub const DONT_ENUM: u8 = 1;
pub const DONT_DELETE: u8 = 2;
pub const READ_ONLY: u8 = 4;

#[derive(Debug, Clone)]
pub struct Prop {
    pub value: Value,
    pub flags: u8,
    /// addProperty getter and setter.
    pub accessor: Option<Box<(Value, Value)>>,
}

impl Prop {
    pub fn new(value: Value, flags: u8) -> Prop {
        Prop { value, flags, accessor: None }
    }
}

/// A function written in Rust.
pub type NativeFn = fn(&mut Avm1, &mut dyn Avm1Host, Value, &[Value]) -> Res<Value>;

#[derive(Clone)]
pub enum Func {
    /// `call` is what calling runs; `construct` (if set) what `new` runs,
    /// with `this` the fresh object.
    Native { call: NativeFn, construct: Option<NativeFn> },
    Script(Rc<ScriptFunc>),
    /// A function bound to `this` (Delegate-like natives use it).
    Bound { target: ObjRef, this: Value },
}

pub struct ScriptFunc {
    pub def: Rc<FuncDef>,
    pub scope: Option<Scope>,
    /// The clip whose timeline defined the function.
    pub base: Option<DisplayId>,
    pub version: u8,
}

/// Built-in object state. Later built-ins add variants.
pub enum Native {
    Sound { clip: Option<DisplayId>, sound: Option<(u32, u16)>, volume: f64, pan: f64, instance: Option<u32>, position: f64 },
    SharedObject { key: String },
    Xml(crate::builtins::xml::XmlNode),
    BitmapData(u32),
    TextFormat,
    LoadVars,
    Color { target: Option<DisplayId> },
    /// flash.geom.Transform of a clip.
    Transform { target: Option<DisplayId> },
    ClipLoader,
    LocalConnection,
}

pub enum Kind {
    Plain,
    Function(Func),
    Array(Vec<Value>),
    /// A display object: a clip, button or text field.
    Clip(DisplayId),
    /// String, Number or Boolean wrapper.
    Boxed(Value),
    Date(f64),
    /// `super` inside a method: calls go to `proto`'s constructor and
    /// lookups start at `proto`, with `this` kept.
    Super { this: Value, proto: Option<ObjRef> },
    Native(Box<Native>),
}

pub struct Object {
    pub props: PropMap<Prop>,
    pub proto: Option<ObjRef>,
    pub kind: Kind,
    /// Object.watch callbacks: (name, callback, user data).
    pub watchers: Vec<(Atom, Value, Value)>,
    /// Interfaces (ImplementsOp), for instanceof.
    pub interfaces: Vec<ObjRef>,
}

impl Object {
    pub fn new(proto: Option<ObjRef>, kind: Kind) -> Object {
        Object { props: PropMap::new(), proto, kind, watchers: Vec::new(), interfaces: Vec::new() }
    }

    pub fn is_function(&self) -> bool {
        matches!(self.kind, Kind::Function(_))
    }
}

fn trace_value(v: &Value, out: &mut Vec<ObjRef>) {
    if let Value::Object(o) = v {
        out.push(*o);
    }
}

impl Trace for Object {
    fn trace(&self, out: &mut Vec<ObjRef>) {
        for p in self.props.values() {
            trace_value(&p.value, out);
            if let Some(a) = &p.accessor {
                trace_value(&a.0, out);
                trace_value(&a.1, out);
            }
        }
        if let Some(p) = self.proto {
            out.push(p);
        }
        for (_, a, b) in &self.watchers {
            trace_value(a, out);
            trace_value(b, out);
        }
        out.extend(self.interfaces.iter().copied());
        match &self.kind {
            Kind::Function(Func::Script(f)) => {
                if let Some(s) = &f.scope {
                    s.trace(out);
                }
            }
            Kind::Function(Func::Bound { target, this }) => {
                out.push(*target);
                trace_value(this, out);
            }
            Kind::Array(v) => v.iter().for_each(|x| trace_value(x, out)),
            Kind::Boxed(v) => trace_value(v, out),
            Kind::Super { this, proto } => {
                trace_value(this, out);
                if let Some(p) = proto {
                    out.push(*p);
                }
            }
            Kind::Native(n) => {
                if let Native::Xml(x) = &**n {
                    x.trace(out);
                }
            }
            _ => {}
        }
    }
}
