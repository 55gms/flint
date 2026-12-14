//! Objects, dynamic properties and classes.

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

use flint_heap::{ObjRef, Trace};

use crate::ir::Code;
use crate::link::Abc;
use crate::names::{Atom, FxMap, NsId, QName};
use crate::natives::NativeFn;
use crate::table::{PropMap, Table};
use crate::value::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClassId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MethodId(pub u32);

/// What the verifier knows about a value, and what slots, parameters and
/// return values are declared as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ty {
    Any,
    Void,
    Null,
    Int,
    Uint,
    /// Any numeric value: a `Number`, or an `int`/`uint` standing for one.
    Number,
    Boolean,
    /// A string or null.
    String,
    /// An instance of the class (or a subclass or implementor), or null.
    Class(ClassId),
}

/// A dynamic property key: an interned name, an array index, or (in a
/// Dictionary) an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(u64);

impl Key {
    #[inline]
    pub fn atom(a: Atom) -> Key {
        Key(a.0 as u64)
    }
    #[inline]
    pub fn index(i: u32) -> Key {
        Key(i as u64 | 1 << 32)
    }
    #[inline]
    pub fn object(o: ObjRef) -> Key {
        Key(o.bits() as u64 | 2 << 32)
    }
    pub fn kind(self) -> KeyKind {
        match self.0 >> 32 {
            0 => KeyKind::Atom(Atom(self.0 as u32)),
            1 => KeyKind::Index(self.0 as u32),
            _ => KeyKind::Object,
        }
    }
}

pub enum KeyKind {
    Atom(Atom),
    Index(u32),
    Object,
}

#[derive(Debug)]
struct Entry {
    key: Key,
    value: Value,
    /// `setPropertyIsEnumerable(false)` and built-in prototype members.
    hidden: bool,
    live: bool,
    /// The key object of a Dictionary entry.
    obj: Option<ObjRef>,
}

/// Dynamic properties in insertion order.
#[derive(Debug, Default)]
pub struct DynMap {
    entries: Vec<Entry>,
    /// Built once the list is longer than a scan is worth.
    index: FxMap<Key, u32>,
    live: usize,
}

const SCAN: usize = 8;

impl DynMap {
    #[inline]
    fn pos(&self, k: Key) -> Option<usize> {
        if self.entries.len() <= SCAN {
            self.entries.iter().position(|e| e.key == k && e.live)
        } else {
            self.index.get(&k).map(|i| *i as usize)
        }
    }

    #[inline]
    pub fn get(&self, k: Key) -> Option<&Value> {
        self.pos(k).map(|i| &self.entries[i].value)
    }

    pub fn contains(&self, k: Key) -> bool {
        self.pos(k).is_some()
    }

    pub fn set(&mut self, k: Key, v: Value) {
        self.insert(k, v, None, false);
    }

    pub fn insert(&mut self, k: Key, v: Value, obj: Option<ObjRef>, hidden: bool) {
        if let Some(i) = self.pos(k) {
            self.entries[i].value = v;
            return;
        }
        // Drop the holes deletes left once they are most of the list. Only
        // on inserts, so deleting while enumerating keeps positions.
        if self.entries.len() > 32 && self.live * 2 < self.entries.len() {
            self.entries.retain(|e| e.live);
            self.reindex();
        }
        self.entries.push(Entry { key: k, value: v, hidden, live: true, obj });
        self.live += 1;
        if self.entries.len() == SCAN + 1 {
            self.reindex();
        } else if self.entries.len() > SCAN {
            self.index.insert(k, self.entries.len() as u32 - 1);
        }
    }

    fn reindex(&mut self) {
        self.index.clear();
        if self.entries.len() > SCAN {
            for (i, e) in self.entries.iter().enumerate() {
                if e.live {
                    self.index.insert(e.key, i as u32);
                }
            }
        }
    }

    pub fn remove(&mut self, k: Key) -> bool {
        let Some(i) = self.pos(k) else {
            return false;
        };
        self.index.remove(&k);
        let e = &mut self.entries[i];
        e.live = false;
        e.value = Value::Undefined;
        e.obj = None;
        self.live -= 1;
        if self.live == 0 {
            self.entries.clear();
            self.index.clear();
        }
        true
    }

    pub fn clear(&mut self) {
        *self = DynMap::default();
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    pub fn set_hidden(&mut self, k: Key, hidden: bool) {
        if let Some(i) = self.pos(k) {
            self.entries[i].hidden = hidden;
        }
    }

    pub fn is_hidden(&self, k: Key) -> bool {
        self.pos(k).is_some_and(|i| self.entries[i].hidden)
    }

    /// The next enumerable entry at or after position `from` (0-based).
    pub fn next(&self, from: usize) -> Option<usize> {
        (from..self.entries.len()).find(|i| self.entries[*i].live && !self.entries[*i].hidden)
    }

    pub fn at(&self, i: usize) -> Option<(Key, Option<ObjRef>, &Value)> {
        self.entries.get(i).filter(|e| e.live).map(|e| (e.key, e.obj, &e.value))
    }

    pub fn iter(&self) -> impl Iterator<Item = (Key, Option<ObjRef>, &Value)> + '_ {
        self.entries.iter().filter(|e| e.live && !e.hidden).map(|e| (e.key, e.obj, &e.value))
    }

    pub fn iter_all(&self) -> impl Iterator<Item = (Key, Option<ObjRef>, &Value)> + '_ {
        self.entries.iter().filter(|e| e.live).map(|e| (e.key, e.obj, &e.value))
    }

    fn trace(&self, out: &mut Vec<ObjRef>) {
        for e in &self.entries {
            if let Value::Obj(o) = &e.value {
                out.push(*o);
            }
            if let Some(o) = e.obj {
                out.push(o);
            }
        }
    }
}

/// Anything the embedding core keeps on an object.
pub trait HostData: Any {
    fn trace(&self, _out: &mut Vec<ObjRef>) {}
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

#[derive(Debug, Clone)]
pub struct VecData<T> {
    pub v: Vec<T>,
    pub fixed: bool,
}

#[derive(Debug, Clone)]
pub struct VecObj {
    pub v: Vec<Value>,
    pub fixed: bool,
    /// The element type (elements are kept coerced to it).
    pub ty: Ty,
}

/// What a method call runs.
#[derive(Debug, Clone, Copy)]
pub enum Func {
    Native(NativeFn),
    Abc(MethodId),
}

/// A captured scope chain, outermost first.
#[derive(Debug, Default)]
pub struct Scope {
    pub objs: Vec<(Value, bool)>,
}

#[derive(Debug, Clone)]
pub struct FuncData {
    pub func: Func,
    pub scope: Rc<Scope>,
    /// A method closure's object.
    pub this: Option<Value>,
    /// The class whose method this is (super lookups).
    pub def: Option<ClassId>,
    pub name: Atom,
}

pub enum NativeData {
    None,
    Array(Vec<Value>),
    VecInt(Box<VecData<i32>>),
    VecUint(Box<VecData<u32>>),
    VecNumber(Box<VecData<f64>>),
    VecObj(Box<VecObj>),
    Func(Box<FuncData>),
    Class(ClassId),
    Date(f64),
    RegExp(Box<crate::builtins::regexp::RegExpData>),
    Bytes(Box<crate::bytes::ByteArray>),
    Dict,
    Xml(crate::builtins::xml::Node),
    XmlList(Box<crate::builtins::xml::List>),
    Namespace(Box<crate::builtins::xml::NsData>),
    QName(Box<crate::builtins::xml::QNameData>),
    /// A display object: the core's packed node id.
    Display(u64),
    /// The prototype object of a class.
    Proto(ClassId),
    /// A BitmapData's id in the core.
    Bitmap(u32),
    Host(Box<dyn HostData>),
}

/// An EventDispatcher's listener.
#[derive(Debug, Clone)]
pub struct Listener {
    pub event: Atom,
    pub func: ObjRef,
    pub capture: bool,
    pub priority: i32,
    pub weak: bool,
}

#[derive(Default, Debug)]
pub struct Ext {
    pub props: DynMap,
    /// Method closures already made, by dispatch id: the same closure
    /// comes back each time (`removeEventListener(this.f)`).
    pub bound: Vec<(u32, ObjRef)>,
    /// By priority, then age.
    pub listeners: Vec<Listener>,
}

pub struct Object {
    pub class: ClassId,
    pub proto: Option<ObjRef>,
    pub slots: Box<[Value]>,
    pub ext: Option<Box<Ext>>,
    pub native: NativeData,
}

impl Object {
    pub fn dynamic(&self) -> Option<&DynMap> {
        self.ext.as_ref().map(|e| &e.props)
    }

    pub fn dynamic_mut(&mut self) -> &mut DynMap {
        &mut self.ext.get_or_insert_with(Default::default).props
    }
}

impl Trace for Value {
    fn trace(&self, out: &mut Vec<ObjRef>) {
        if let Value::Obj(o) = self {
            out.push(*o);
        }
    }
}

impl Trace for Scope {
    fn trace(&self, out: &mut Vec<ObjRef>) {
        for (v, _) in &self.objs {
            v.trace(out);
        }
    }
}

impl Trace for Object {
    fn trace(&self, out: &mut Vec<ObjRef>) {
        if let Some(p) = self.proto {
            out.push(p);
        }
        for v in self.slots.iter() {
            v.trace(out);
        }
        if let Some(e) = &self.ext {
            e.props.trace(out);
            out.extend(e.bound.iter().map(|b| b.1));
            out.extend(e.listeners.iter().filter(|l| !l.weak).map(|l| l.func));
        }
        match &self.native {
            NativeData::Array(v) => v.iter().for_each(|x| x.trace(out)),
            NativeData::VecObj(v) => v.v.iter().for_each(|x| x.trace(out)),
            NativeData::Func(f) => {
                f.scope.trace(out);
                if let Some(t) = &f.this {
                    t.trace(out);
                }
            }
            NativeData::Host(h) => h.trace(out),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    Slot(u32),
    Method(u32),
    Accessor { get: Option<u32>, set: Option<u32> },
}

/// Where a slot's declared type comes from.
#[derive(Debug, Clone)]
pub enum TyRef {
    Known(Ty),
    /// A multiname of an ABC, resolved the first time it matters.
    Mn(Rc<Abc>, u32),
    /// A native class by its short name.
    Native(&'static str),
    /// The class object of an ABC's class.
    ClassOf(Rc<Abc>, u32),
}

/// The properties sharing one local name; nearly always just one.
#[derive(Debug, Clone)]
pub enum Props {
    One(NsId, Prop),
    Many(Rc<Vec<(NsId, Prop)>>),
}

impl Props {
    #[inline]
    pub fn find(&self, nss: &[NsId]) -> Option<Prop> {
        match self {
            Props::One(n, p) => nss.contains(n).then_some(*p),
            Props::Many(l) => l.iter().find(|e| nss.contains(&e.0)).map(|e| e.1),
        }
    }
    pub fn list(&self) -> Vec<(NsId, Prop)> {
        match self {
            Props::One(n, p) => vec![(*n, *p)],
            Props::Many(l) => l.to_vec(),
        }
    }
    pub fn first(&self) -> Option<(NsId, Prop)> {
        match self {
            Props::One(n, p) => Some((*n, *p)),
            Props::Many(l) => l.first().copied(),
        }
    }
    fn put(&mut self, ns: NsId, p: Prop) {
        match self {
            Props::One(n, o) if *n == ns => *o = p,
            Props::One(n, o) => *self = Props::Many(Rc::new(vec![(*n, *o), (ns, p)])),
            Props::Many(l) => {
                let l = Rc::make_mut(l);
                match l.iter_mut().find(|e| e.0 == ns) {
                    Some(e) => e.1 = p,
                    None => l.push((ns, p)),
                }
            }
        }
    }
    /// Replaces a property under every namespace it is known by.
    fn swap(&mut self, old: Prop, new: Prop) {
        match self {
            Props::One(_, o) => {
                if *o == old {
                    *o = new;
                }
            }
            Props::Many(l) => {
                for e in Rc::make_mut(l) {
                    if e.1 == old {
                        e.1 = new;
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct SlotDef {
    pub name: QName,
    pub ty: TyRef,
    pub default: Value,
    pub is_const: bool,
}

/// One entry of a dispatch table.
#[derive(Debug, Clone)]
pub struct VtEntry {
    pub func: Func,
    /// The class that defines it: its scope chain.
    pub def: ClassId,
    /// The declared return type.
    pub ret: TyRef,
    pub name: Atom,
    /// Cannot be overridden (final, private or static).
    pub fixed: bool,
}

pub type AllocFn = fn(&mut crate::Cx, ClassId) -> crate::Res<NativeData>;

/// A class's instance side, or (`meta_of`) its static side. Built at link
/// time; `object`, `prototype` and `scope` are filled in when the class is
/// created.
pub struct ClassDef {
    pub name: QName,
    pub super_class: Option<ClassId>,
    /// Every ancestor by depth, itself last.
    pub supers: Vec<ClassId>,
    /// Every interface implemented, inherited ones included.
    pub interfaces: Vec<ClassId>,
    pub sealed: bool,
    pub final_: bool,
    pub interface: bool,
    pub props: PropMap,
    pub slots: Table<SlotDef>,
    pub slot_ty: Table<Cell<Option<Ty>>>,
    /// What new instances' slots start as.
    pub defaults: Table<Value>,
    pub vtable: Table<VtEntry>,
    /// The static side of this class.
    pub meta: ClassId,
    pub meta_of: Option<ClassId>,
    pub ctor: Option<VtEntry>,
    pub alloc: Option<AllocFn>,
    /// `Class(x)`.
    pub call: Option<NativeFn>,
    /// Replaces the whole of `new Class(…)`.
    pub construct: Option<NativeFn>,
    /// The ABC's protected namespace.
    pub protected: Option<NsId>,
    pub object: Option<ObjRef>,
    pub prototype: Option<ObjRef>,
    pub scope: Rc<Scope>,
    pub proxy: bool,
    /// The ABC class (its ABC and index) behind it.
    pub abc: Option<(Rc<Abc>, u32)>,
    /// Vector.<T>'s element type.
    pub elem: Option<Ty>,
    /// `getslot`'s numbering: slot id - 1 to slot index.
    pub slot_ids: Vec<u32>,
    pub cinit: Option<MethodId>,
    /// Only ever one instance (script globals and class objects).
    pub single: bool,
}

impl ClassDef {
    pub fn empty(name: QName, id: ClassId) -> ClassDef {
        ClassDef {
            name,
            super_class: None,
            supers: vec![id],
            interfaces: Vec::new(),
            sealed: false,
            final_: false,
            interface: false,
            props: PropMap::default(),
            slots: Table::default(),
            slot_ty: Table::default(),
            defaults: Table::default(),
            vtable: Table::default(),
            meta: id,
            meta_of: None,
            ctor: None,
            alloc: None,
            call: None,
            construct: None,
            protected: None,
            object: None,
            prototype: None,
            scope: Rc::new(Scope::default()),
            proxy: false,
            abc: None,
            elem: None,
            slot_ids: Vec::new(),
            cinit: None,
            single: false,
        }
    }

    /// Takes over what a subclass inherits.
    pub fn inherit(&mut self, base: &mut ClassDef, base_id: ClassId, id: ClassId) {
        self.super_class = Some(base_id);
        self.supers = base.supers.clone();
        self.supers.push(id);
        self.interfaces = base.interfaces.clone();
        self.props = base.props.child();
        self.slots = base.slots.child();
        self.slot_ty = base.slot_ty.child();
        self.defaults = base.defaults.child();
        self.vtable = base.vtable.child();
        self.alloc = base.alloc;
        self.proxy = base.proxy;
        self.elem = base.elem;
    }

    /// The property a name in any of the namespaces refers to.
    #[inline]
    pub fn find(&self, name: Atom, nss: &[NsId]) -> Option<Prop> {
        self.props.get(name)?.find(nss)
    }

    pub fn find_any_ns(&self, name: Atom) -> Option<Prop> {
        self.props.get(name)?.first().map(|e| e.1)
    }

    /// Names a property, replacing an entry of the same name.
    pub fn put(&mut self, q: QName, p: Prop) {
        match self.props.get_mut(q.name) {
            Some(l) => l.put(q.ns, p),
            None => {
                self.props.insert(q.name, Props::One(q.ns, p));
            }
        }
    }

    pub fn swap(&mut self, name: Atom, old: Prop, new: Prop) {
        if let Some(l) = self.props.get_mut(name) {
            l.swap(old, new);
        }
    }

    pub fn add_slot(&mut self, name: QName, ty: TyRef, default: Value, is_const: bool) -> u32 {
        let i = self.slots.len() as u32;
        self.slots.push(SlotDef { name, ty, default: default.clone(), is_const });
        self.slot_ty.push(Cell::new(None));
        self.defaults.push(default);
        self.put(name, Prop::Slot(i));
        i
    }

    /// Adds a method, or overrides the inherited one of that name.
    pub fn add_method(&mut self, name: QName, e: VtEntry) {
        if let Some(Prop::Method(d)) = self.find(name.name, &[name.ns]) {
            self.vtable.set(d as usize, e);
            return;
        }
        self.vtable.push(e);
        self.put(name, Prop::Method(self.vtable.len() as u32 - 1));
    }

    pub fn add_accessor(&mut self, name: QName, e: VtEntry, setter: bool) {
        let old = self.find(name.name, &[name.ns]);
        let (mut get, mut set) = match old {
            Some(Prop::Accessor { get, set }) => (get, set),
            _ => (None, None),
        };
        let half = if setter { &mut set } else { &mut get };
        match half {
            Some(d) => self.vtable.set(*d as usize, e),
            None => {
                self.vtable.push(e);
                *half = Some(self.vtable.len() as u32 - 1);
            }
        }
        let new = Prop::Accessor { get, set };
        match old {
            Some(o) if o != new => self.swap(name.name, o, new),
            Some(_) => {}
            None => self.put(name, new),
        }
    }
}

/// A method body: native or from an ABC, compiled on its first call.
pub struct Method {
    pub abc: Rc<Abc>,
    pub idx: u32,
    pub body: Option<u32>,
    pub code: Option<Rc<Code>>,
    /// The body failed to verify: every call throws this message.
    pub bad: Option<Rc<str>>,
    /// Compiled without assumptions about the captured scopes, for
    /// closures made under different ones.
    pub loose: Option<Rc<Code>>,
    pub owner: Option<ClassId>,
    pub name: Atom,
    /// Time and calls (debug profiling).
    pub prof: Cell<(f64, u32)>,
}
