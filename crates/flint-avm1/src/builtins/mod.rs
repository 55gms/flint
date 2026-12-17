//! Built-in objects. `create` builds the global object; each module adds
//! its class.

pub mod array;
pub mod as_broadcaster;
pub mod bitmap_data;
pub mod boolean;
pub mod button;
pub mod color;
pub mod context_menu;
pub mod date;
pub mod error;
pub mod filters;
pub mod function;
pub mod geom;
pub mod globals;
pub mod key;
pub mod load_vars;
pub mod local_connection;
pub mod math;
pub mod mouse;
pub mod movie_clip_loader;
pub mod movieclip;
pub mod number;
pub mod object;
pub mod selection;
pub mod shared_object;
pub mod sound;
pub mod stage;
pub mod string;
pub mod system;
pub mod textfield;
pub mod textformat;
pub mod timers;
pub mod xml;

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use flint_heap::{Atoms, Heap, ObjRef, Shapes};

use crate::object::{DONT_DELETE, DONT_ENUM, Func, Kind, Object};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Names, Protos, Res};

/// Argument `i`, or undefined.
pub fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Undefined)
}

pub fn undef(_: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Undefined)
}

pub fn ret_null(_: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Null)
}

pub fn ret_this(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(this)
}

pub fn ret_true(_: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Bool(true))
}

pub fn ret_false(_: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Bool(false))
}

pub fn create() -> Avm1 {
    let mut heap: Heap<Object> = Heap::new();
    let mut atoms = Atoms::new();
    let object = heap.alloc(Object::new(None, Kind::Plain));
    let function = heap.alloc(Object::new(Some(object), Kind::Function(Func::Native { call: undef, construct: None })));
    let mk = |heap: &mut Heap<Object>| heap.alloc(Object::new(Some(object), Kind::Plain));
    let array = heap.alloc(Object::new(Some(object), Kind::Array(Vec::new())));
    let string = heap.alloc(Object::new(Some(object), Kind::Boxed(Value::str(""))));
    let number = heap.alloc(Object::new(Some(object), Kind::Boxed(Value::Number(0.0))));
    let boolean = heap.alloc(Object::new(Some(object), Kind::Boxed(Value::Bool(false))));
    let date = mk(&mut heap);
    let error = mk(&mut heap);
    let movieclip = mk(&mut heap);
    let button = mk(&mut heap);
    let textfield = mk(&mut heap);
    let textformat = mk(&mut heap);
    let sound = mk(&mut heap);
    let xml_node = mk(&mut heap);
    let xml = heap.alloc(Object::new(Some(xml_node), Kind::Plain));
    let load_vars = mk(&mut heap);
    let shared_object = mk(&mut heap);
    let color = mk(&mut heap);
    let bitmap_data = mk(&mut heap);
    let rectangle = mk(&mut heap);
    let matrix = mk(&mut heap);
    let point = mk(&mut heap);
    let transform = mk(&mut heap);
    let color_transform = mk(&mut heap);
    let blur_filter = mk(&mut heap);
    let context_menu = mk(&mut heap);
    let context_menu_item = mk(&mut heap);
    let clip_loader = mk(&mut heap);
    let local_connection = mk(&mut heap);
    let global = mk(&mut heap);
    let key = mk(&mut heap);
    let mouse = mk(&mut heap);
    let stage = mk(&mut heap);
    let selection = mk(&mut heap);
    let names = Names {
        length: atoms.intern("length"),
        prototype: atoms.intern("prototype"),
        proto: atoms.intern("__proto__"),
        constructor: atoms.intern("constructor"),
        constructor_: atoms.intern("__constructor__"),
        to_string: atoms.intern("toString"),
        value_of: atoms.intern("valueOf"),
        this: atoms.intern("this"),
        global: atoms.intern("_global"),
        arguments: atoms.intern("arguments"),
        callee: atoms.intern("callee"),
        caller: atoms.intern("caller"),
        super_: atoms.intern("super"),
        root: atoms.intern("_root"),
        parent: atoms.intern("_parent"),
        on_enter_frame: atoms.intern("onEnterFrame"),
        on_load: atoms.intern("onLoad"),
        on_unload: atoms.intern("onUnload"),
        listeners: atoms.intern("_listeners"),
        data: atoms.intern("data"),
        resolve: atoms.intern("__resolve"),
        message: atoms.intern("message"),
        name: atoms.intern("name"),
        empty: atoms.intern(""),
    };
    let protos = Protos {
        object,
        function,
        array,
        string,
        number,
        boolean,
        date,
        error,
        movieclip,
        button,
        textfield,
        textformat,
        sound,
        xml,
        xml_node,
        load_vars,
        shared_object,
        color,
        bitmap_data,
        rectangle,
        matrix,
        point,
        transform,
        color_transform,
        blur_filter,
        context_menu,
        context_menu_item,
        clip_loader,
        local_connection,
    };
    let mut avm = Avm1 {
        heap,
        atoms,
        shapes: Shapes::new(),
        global,
        protos,
        names,
        stack: Vec::new(),
        frames: Vec::new(),
        cache: HashMap::new(),
        clip_objects: HashMap::new(),
        queue: VecDeque::new(),
        construct_queue: VecDeque::new(),
        timers: Vec::new(),
        next_timer: 1,
        registered: HashMap::new(),
        key,
        mouse,
        stage,
        selection,
        shared_objects: HashMap::new(),
        version: 8,
        max_recursion: crate::DEFAULT_MAX_RECURSION,
        timeout_ms: crate::DEFAULT_TIMEOUT_MS,
        deadline: f64::INFINITY,
        reentry: 0,
        errors: Vec::new(),
        empty_pool: Rc::from(Vec::new()),
        last_pool: Rc::from(Vec::new()),
        seed: 0,
        ret: Value::Undefined,
        sounds: HashMap::new(),
        loaders: Vec::new(),
        global_scope: Rc::new(crate::interp::ScopeNode { obj: global, kind: crate::interp::ScopeKind::Global, parent: None }),
        empty_code: Rc::new(crate::compile::Code { instrs: Vec::new(), offsets: Vec::new(), ics: Vec::new(), version: 8 }),
    };
    object::init(&mut avm);
    function::init(&mut avm);
    array::init(&mut avm);
    string::init(&mut avm);
    number::init(&mut avm);
    boolean::init(&mut avm);
    math::init(&mut avm);
    date::init(&mut avm);
    error::init(&mut avm);
    globals::init(&mut avm);
    as_broadcaster::init(&mut avm);
    timers::init(&mut avm);
    movieclip::init(&mut avm);
    button::init(&mut avm);
    stage::init(&mut avm);
    key::init(&mut avm);
    mouse::init(&mut avm);
    system::init(&mut avm);
    color::init(&mut avm);
    textfield::init(&mut avm);
    textformat::init(&mut avm);
    selection::init(&mut avm);
    sound::init(&mut avm);
    context_menu::init(&mut avm);
    shared_object::init(&mut avm);
    load_vars::init(&mut avm);
    xml::init(&mut avm);
    movie_clip_loader::init(&mut avm);
    local_connection::init(&mut avm);
    geom::init(&mut avm);
    filters::init(&mut avm);
    bitmap_data::init(&mut avm);
    avm
}

/// Argument `i` as a number (NaN if absent).
pub fn num(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize) -> Res<f64> {
    match args.get(i) {
        Some(v) => avm.to_number(h, v),
        None => Ok(f64::NAN),
    }
}

/// Argument `i` as a string, or None when absent or undefined.
pub fn opt_str(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize) -> Res<Option<String>> {
    match args.get(i) {
        None | Some(Value::Undefined) | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(avm.to_string(h, v)?.to_string())),
    }
}

/// The display object behind `this`.
pub fn this_clip(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value) -> Option<crate::DisplayId> {
    avm.clip_of(h, this)
}

/// A new plain object with these number fields.
pub fn object_with(avm: &mut Avm1, h: &mut dyn Avm1Host, fields: &[(&str, f64)]) -> Res<Value> {
    let o = avm.new_object();
    for (k, v) in fields {
        avm.set_str(h, o, k, Value::Number(*v))?;
    }
    Ok(Value::Object(o))
}

/// Puts a value on `_global`.
pub fn global(avm: &mut Avm1, name: &str, v: Value) {
    let g = avm.global;
    avm.define(g, name, v, DONT_ENUM);
}

/// Hides every own property of `o` from for..in.
pub fn hide_all(avm: &mut Avm1, o: ObjRef) {
    for p in avm.heap.get_mut(o).props.values_mut() {
        p.flags |= DONT_ENUM;
    }
    let _ = DONT_DELETE;
}
