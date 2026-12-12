//! EventDispatcher, the event flow through the display list, broadcasts,
//! and the Event classes.

use flint_avm2::names::Atom;
use flint_avm2::object::Listener;
use flint_avm2::{ClassId, Cx, NativeData, ObjRef, Pack, Res, Value};

use super::{node_of, pl, report, rooted, st};
use crate::display::{NodeId, NodeKind};

// An Event's slots.
pub const TYPE: usize = 0;
pub const BUBBLES: usize = 1;
pub const CANCELABLE: usize = 2;
pub const CURRENT: usize = 3;
pub const PHASE: usize = 4;
pub const TARGET: usize = 5;
pub const FLAGS: usize = 6;
/// The first slot of a subclass.
pub const OWN: usize = 7;

const DISPATCHED: i32 = 1;
const STOPPED: i32 = 2;
const STOPPED_NOW: i32 = 4;
const PREVENTED: i32 = 8;

/// The broadcast events, in `State::broadcast`'s order.
const BROADCAST: [&str; 4] = ["enterFrame", "frameConstructed", "exitFrame", "render"];

fn flags(cx: &Cx, e: &Value) -> i32 {
    match cx.slot(e, FLAGS) {
        Value::Int(i) => i,
        _ => 0,
    }
}

fn flag(cx: &mut Cx, e: &Value, f: i32) {
    let v = flags(cx, e) | f;
    cx.set_slot(e, FLAGS, Value::Int(v));
}

pub const PACK: Pack = Pack {
    decls: "",
    fns: &[
        ("EventDispatcher", |cx, t, a| {
            if let Some(v) = a.first().filter(|v| !v.is_nullish()) {
                let i = cx.avm.class(cx.avm.native_class("EventDispatcher")).slots.len() - 1;
                cx.set_slot(t, i, v.clone());
            }
            Ok(Value::Undefined)
        }),
        ("EventDispatcher.addEventListener", add),
        ("EventDispatcher.removeEventListener", |cx, t, a| {
            let o = cx.this_obj(t)?;
            let ty = cx.string(a, 0, "")?;
            let ty = cx.avm.names.intern(&ty);
            let Some(Value::Obj(f)) = a.get(1) else {
                return Ok(Value::Undefined);
            };
            let capture = cx.boolean(a, 2, false);
            if let Some(e) = &mut cx.avm.heap.get_mut(o).ext {
                e.listeners.retain(|l| !(l.event == ty && l.func == *f && l.capture == capture));
            }
            Ok(Value::Undefined)
        }),
        ("EventDispatcher.hasEventListener", |cx, t, a| {
            let ty = cx.string(a, 0, "")?;
            let ty = cx.avm.names.intern(&ty);
            Ok(Value::Bool(t.obj().is_some_and(|o| listens(cx, o, ty))))
        }),
        ("EventDispatcher.willTrigger", |cx, t, a| {
            let ty = cx.string(a, 0, "")?;
            let ty = cx.avm.names.intern(&ty);
            let mut list = path(cx, t);
            list.extend(t.obj());
            Ok(Value::Bool(list.into_iter().any(|o| listens(cx, o, ty))))
        }),
        ("EventDispatcher.dispatchEvent", |cx, t, a| {
            let Some(e) = a.first().filter(|e| !e.is_nullish()) else {
                return Err(cx.null_param("event"));
            };
            let mut e = e.clone();
            if flags(cx, &e) & DISPATCHED != 0 {
                e = cx.call_public(&e, "clone", &[])?;
            }
            Ok(Value::Bool(dispatch(cx, t, &e)))
        }),
        ("EventDispatcher.toString", |cx, t, _| {
            let c = cx.avm.class_of(t);
            let n = cx.avm.names.str(cx.avm.class(c).name.name).to_string();
            Ok(format!("[object {n}]").into())
        }),
        ("Event", |cx, t, a| {
            let c = cx.avm.class_of(t);
            let native = native_class(cx, c);
            let n = cx.avm.class(native).slots.len();
            // Mouse, keyboard, focus and touch events bubble by default.
            if a.len() < 2 {
                let b = ["MouseEvent", "KeyboardEvent", "FocusEvent", "TouchEvent", "ContextMenuEvent", "IMEEvent"].iter().any(|k| cx.is(t, k));
                if b {
                    cx.set_slot(t, BUBBLES, true.into());
                }
            }
            let late = cx.is(t, "AsyncErrorEvent") || cx.is(t, "UncaughtErrorEvent");
            let full = cx.is(t, "FullScreenEvent");
            for (i, v) in a.iter().enumerate() {
                let mut s = if i < 3 { i } else { i - 3 + OWN };
                if i == 4 && late || i >= 3 && full {
                    s += 1;
                }
                if i == 3 && cx.is(t, "UncaughtErrorEvent") {
                    s = n - 1;
                }
                if s < n {
                    let v = cx.coerce_slot(c, s as u32, v.clone())?;
                    cx.set_slot(t, s, v);
                }
            }
            Ok(Value::Undefined)
        }),
        ("Event.clone", |cx, t, _| {
            let c = cx.avm.class_of(t);
            let c = native_class(cx, c);
            let o = cx.allocate(c)?;
            for i in 0..cx.avm.class(c).slots.len() {
                if !(CURRENT..=FLAGS).contains(&i) {
                    let v = cx.slot(t, i);
                    cx.set_slot(&o, i, v);
                }
            }
            Ok(o)
        }),
        ("Event.toString", |cx, t, _| {
            let c = cx.avm.class_of(t);
            let c = native_class(cx, c);
            let mut names = vec![TYPE, BUBBLES, CANCELABLE];
            names.extend(OWN..cx.avm.class(c).slots.len());
            if names.len() == 3 {
                names.push(PHASE);
            }
            let names: Vec<String> =
                names.iter().map(|i| cx.avm.names.str(cx.avm.class(c).slots[*i].name.name).to_string()).collect();
            let cn = cx.avm.names.str(cx.avm.class(c).name.name).to_string();
            format_event(cx, t, &cn, &names)
        }),
        ("Event.formatToString", |cx, t, a| {
            let cn = cx.string(a, 0, "")?.to_string();
            let mut names = Vec::new();
            for v in a.iter().skip(1) {
                names.push(cx.to_str(v)?.to_string());
            }
            format_event(cx, t, &cn, &names)
        }),
        ("Event.isDefaultPrevented", |cx, t, _| Ok(Value::Bool(flags(cx, t) & PREVENTED != 0))),
        ("Event.preventDefault", |cx, t, _| {
            if cx.slot(t, CANCELABLE).truthy() {
                flag(cx, t, PREVENTED);
            }
            Ok(Value::Undefined)
        }),
        ("Event.stopPropagation", |cx, t, _| {
            flag(cx, t, STOPPED);
            Ok(Value::Undefined)
        }),
        ("Event.stopImmediatePropagation", |cx, t, _| {
            flag(cx, t, STOPPED | STOPPED_NOW);
            Ok(Value::Undefined)
        }),
    ],
    allocs: &[],
};

fn format_event(cx: &mut Cx, t: &Value, class: &str, names: &[String]) -> Res<Value> {
    let mut s = format!("[{class}");
    for n in names {
        let v = cx.get_public(t, n)?;
        let q = matches!(v, Value::Str(_));
        let v = cx.to_str(&v)?;
        s.push_str(&if q { format!(" {n}=\"{v}\"") } else { format!(" {n}={v}") });
    }
    s.push(']');
    Ok(s.into())
}

/// The built-in class a class is or extends.
pub fn native_class(cx: &Cx, c: ClassId) -> ClassId {
    let d = cx.avm.class(c);
    d.supers.iter().rev().copied().find(|s| cx.avm.class(*s).abc.is_none()).unwrap_or(c)
}

fn add(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(t)?;
    let ty = cx.string(a, 0, "")?;
    let name = ty.to_string();
    let event = cx.avm.names.intern(&ty);
    let f = match a.get(1) {
        Some(v @ Value::Obj(f)) if cx.is_callable(v) => *f,
        Some(v) if !v.is_nullish() => {
            let s = cx.to_str(v)?;
            return Err(cx.type_error(1034, &format!("Type Coercion failed: cannot convert {s} to Function.")));
        }
        _ => return Err(cx.null_param("listener")),
    };
    let capture = cx.boolean(a, 2, false);
    let priority = cx.int(a, 3, 0)?;
    let weak = cx.boolean(a, 4, false);
    let l = &mut cx.avm.heap.get_mut(o).ext.get_or_insert_with(Default::default).listeners;
    if l.iter().any(|x| x.event == event && x.func == f && x.capture == capture) {
        return Ok(Value::Undefined);
    }
    let at = l.iter().position(|x| x.event == event && x.priority < priority).unwrap_or(l.len());
    // Weak listeners are kept: telling a live closure from a dead one
    // needs more than its own reference count.
    let _ = weak;
    l.insert(at, Listener { event, func: f, capture, priority, weak: false });
    if let Some(i) = BROADCAST.iter().position(|b| *b == name) {
        let list = &mut st(cx).broadcast[i];
        if !list.contains(&o) {
            list.push(o);
        }
    }
    Ok(Value::Undefined)
}

pub fn listens(cx: &Cx, o: ObjRef, ty: Atom) -> bool {
    cx.avm.heap.get(o).ext.as_ref().is_some_and(|e| e.listeners.iter().any(|l| l.event == ty))
}

/// The objects above a display object, nearest first.
fn path(cx: &mut Cx, t: &Value) -> Vec<ObjRef> {
    let mut out = Vec::new();
    let Some(n) = node_of(cx, t) else {
        return out;
    };
    let p = pl(cx);
    let mut cur = p.tree.get(n).and_then(|n| n.parent);
    while let Some(c) = cur {
        out.extend(p.obj(c));
        cur = p.tree.get(c).and_then(|n| n.parent);
    }
    out
}

/// Calls one object's listeners. `capture`: only those for that phase.
fn call(cx: &mut Cx, on: ObjRef, e: &Value, ty: Atom, capture: bool) {
    let fs: Vec<ObjRef> = match &cx.avm.heap.get(on).ext {
        Some(x) => x.listeners.iter().filter(|l| l.event == ty && l.capture == capture).map(|l| l.func).collect(),
        None => return,
    };
    if fs.is_empty() {
        return;
    }
    cx.set_slot(e, CURRENT, Value::Obj(on));
    let mark = cx.avm.roots.len();
    cx.avm.roots.extend(fs.iter().copied());
    cx.avm.roots.push(on);
    for f in fs {
        cx.arm();
        if let Err(x) = cx.call_value(&Value::Obj(f), &Value::Undefined, &[e.clone()]) {
            report(cx, &x);
        }
        if flags(cx, e) & STOPPED_NOW != 0 {
            break;
        }
    }
    cx.avm.roots.truncate(mark);
}

/// Sends an event through the capture, target and bubbling phases. False
/// when a listener prevented its default action.
pub fn dispatch(cx: &mut Cx, target: &Value, e: &Value) -> bool {
    let Some(t) = target.obj() else {
        return true;
    };
    let ty = match cx.slot(e, TYPE) {
        Value::Str(s) => cx.avm.names.intern(&s),
        _ => return true,
    };
    flag(cx, e, DISPATCHED);
    let above = path(cx, target);
    if !listens(cx, t, ty) && !above.iter().any(|o| listens(cx, *o, ty)) {
        return true;
    }
    // `new EventDispatcher(target)` names another object as the target.
    let shown = if matches!(cx.avm.heap.get(t).native, NativeData::None) {
        let i = cx.avm.class(cx.avm.native_class("EventDispatcher")).slots.len() - 1;
        match cx.slot(target, i) {
            v @ Value::Obj(_) => v,
            _ => target.clone(),
        }
    } else {
        target.clone()
    };
    cx.set_slot(e, TARGET, shown);
    let mark = cx.avm.roots.len();
    cx.avm.roots.extend(e.obj());
    cx.avm.roots.push(t);
    cx.avm.roots.extend(above.iter().copied());
    let mut on = true;
    cx.set_slot(e, PHASE, Value::Uint(1));
    for o in above.iter().rev() {
        call(cx, *o, e, ty, true);
        if flags(cx, e) & STOPPED != 0 {
            on = false;
            break;
        }
    }
    if on {
        cx.set_slot(e, PHASE, Value::Uint(2));
        call(cx, t, e, ty, false);
        if cx.slot(e, BUBBLES).truthy() {
            cx.set_slot(e, PHASE, Value::Uint(3));
            for o in above.iter() {
                if flags(cx, e) & STOPPED != 0 {
                    break;
                }
                call(cx, *o, e, ty, false);
            }
        }
    }
    cx.avm.roots.truncate(mark);
    flags(cx, e) & PREVENTED == 0
}

/// Dispatches a new event, made only when something listens. `args` are
/// the constructor's after the type.
pub fn fire(cx: &mut Cx, target: &Value, class: &str, ty: &str, args: &[Value]) -> bool {
    let Some(t) = target.obj() else {
        return true;
    };
    let a = cx.avm.names.atom(ty);
    if !listens(cx, t, a) && !path(cx, target).iter().any(|o| listens(cx, *o, a)) {
        return true;
    }
    let mut all = vec![Value::from(ty)];
    all.extend(args.iter().cloned());
    match rooted(cx, &[target], |cx| cx.make(class, &all)) {
        Ok(e) => dispatch(cx, target, &e),
        Err(x) => {
            report(cx, &x);
            true
        }
    }
}

/// Sends a broadcast event to every display object listening for it.
pub fn broadcast(cx: &mut Cx, which: usize) {
    let list = st(cx).broadcast[which].clone();
    if list.is_empty() {
        return;
    }
    let ty = cx.avm.names.atom(BROADCAST[which]);
    let mut event: Option<Value> = None;
    let mut gone = Vec::new();
    for o in list {
        if cx.avm.heap.try_get(o).is_none() {
            gone.push(o);
            continue;
        }
        if !listens(cx, o, ty) {
            gone.push(o);
            continue;
        }
        if !matches!(cx.avm.heap.get(o).native, NativeData::Display(_)) {
            continue;
        }
        let e = match &event {
            Some(e) => e.clone(),
            None => match cx.make("Event", &[BROADCAST[which].into()]) {
                Ok(e) => e,
                Err(_) => return,
            },
        };
        cx.set_slot(&e, TARGET, Value::Obj(o));
        cx.set_slot(&e, PHASE, Value::Uint(2));
        cx.set_slot(&e, FLAGS, Value::Int(DISPATCHED));
        rooted(cx, &[&e], |cx| call(cx, o, &e, ty, false));
        event = Some(e);
    }
    if !gone.is_empty() {
        // Some may have been added again meanwhile.
        gone.retain(|o| cx.avm.heap.try_get(*o).is_none_or(|_| !listens(cx, *o, ty)));
        st(cx).broadcast[which].retain(|o| !gone.contains(o));
    }
}

/// `added`, and `addedToStage` for the child alone.
pub fn added(cx: &mut Cx, id: NodeId, v: &Value) {
    fire(cx, v, "Event", "added", &[true.into()]);
    if pl(cx).on_stage(id) {
        fire(cx, v, "Event", "addedToStage", &[]);
    }
}

/// An event for a node and everything under it.
pub fn tree_event(cx: &mut Cx, id: NodeId, ty: &str) {
    let p = pl(cx);
    if let Some(o) = p.obj(id) {
        fire(cx, &Value::Obj(o), "Event", ty, &[]);
    }
    let p = pl(cx);
    if p.tree.get(id).is_some_and(|n| matches!(n.kind, NodeKind::Clip(_) | NodeKind::Button(_))) {
        let kids: Vec<NodeId> = p.tree.children(id).collect();
        for k in kids {
            tree_event(cx, k, ty);
        }
    }
}

/// `removed` and `removedFromStage`, before the child goes.
pub fn removed(cx: &mut Cx, id: NodeId) {
    let Some(o) = pl(cx).obj(id) else {
        return;
    };
    fire(cx, &Value::Obj(o), "Event", "removed", &[true.into()]);
    if pl(cx).on_stage(id) {
        tree_event(cx, id, "removedFromStage");
    }
}
