//! Timers, application domains and player capabilities.
use super::{events, report, st};
use flint_avm2::builtins::{byte_array, utils::caller_domain};
use flint_avm2::domain::{DomainId, MIN_DOMAIN_MEMORY_LENGTH, PLAYER};
use flint_avm2::{Cx, ObjRef, Pack, Res, Value};

const U: Res<Value> = Ok(Value::Undefined);
#[derive(Clone)]
enum Action {
    Event(ObjRef),
    Callback(Value, Vec<Value>, bool),
}
#[derive(Clone)]
pub struct Timer {
    id: u32,
    next: f64,
    delay: f64,
    action: Action,
}
impl Timer {
    pub fn trace(&self, out: &mut Vec<ObjRef>) {
        match &self.action {
            Action::Event(o) => out.push(*o),
            Action::Callback(f, args, _) => {
                out.extend(f.obj());
                out.extend(args.iter().filter_map(Value::obj));
            }
        }
    }
    fn matches(&self, t: &Value) -> bool {
        matches!(self.action,Action::Event(o) if Some(o)==t.obj())
    }
}

fn schedule(cx: &mut Cx, delay: f64, action: Action) -> u32 {
    let delay = delay.max(1.);
    let next = cx.host.now_ms() + delay;
    let s = st(cx);
    let id = s.next_timer;
    s.next_timer = id.wrapping_add(1).max(1);
    s.timers.push(Timer { id, next, delay, action });
    id
}

fn stop(cx: &mut Cx, t: &Value) {
    st(cx).timers.retain(|x| !x.matches(t));
}
fn start(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    if !st(cx).timers.iter().any(|x| x.matches(t)) {
        let o = cx.this_obj(t)?;
        schedule(cx, cx.slot_num(t, 1), Action::Event(o));
    }
    U
}
fn delay(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let d = cx.num(a, 0, 0.)?;
    if d < 0. || !d.is_finite() {
        return Err(cx.range_error(2066, "The Timer delay specified is out of range."));
    }
    cx.set_slot(t, 1, d.into());
    if st(cx).timers.iter().any(|x| x.matches(t)) {
        stop(cx, t);
        start(cx, t, &[])?;
    }
    U
}

pub fn run_timers(cx: &mut Cx) {
    let now = cx.host.now_ms();
    // Bound catch-up work after a tab was suspended. A callback may
    // cancel or restart any timer, including itself.
    for _ in 0..100 {
        let timers = &mut st(cx).timers;
        let Some((i, entry)) = timers
            .iter_mut()
            .enumerate()
            .filter(|(_, t)| t.next <= now)
            .min_by(|(_, a), (_, b)| a.next.total_cmp(&b.next))
        else {
            break;
        };
        let id = entry.id;
        entry.next += entry.delay;
        match entry.action.clone() {
            Action::Callback(f, args, repeat) => {
                if !repeat {
                    timers.swap_remove(i);
                }
                if let Err(e) = cx.call_value(&f, &Value::Null, &args) {
                    report(cx, &e);
                }
            }
            Action::Event(o) => {
                let t = Value::Obj(o);
                let count = cx.slot_num(&t, 3) as i32 + 1;
                cx.set_slot(&t, 3, count.into());
                events::fire(cx, &t, "TimerEvent", "timer", &[]);
                let repeat = cx.slot_num(&t, 2) as i32;
                if repeat > 0 && cx.slot_num(&t, 3) >= repeat as f64 {
                    st(cx).timers.retain(|x| x.id != id);
                    events::fire(cx, &t, "TimerEvent", "timerComplete", &[]);
                }
            }
        }
    }
}
fn callback(cx: &mut Cx, a: &[Value], repeat: bool) -> Res<Value> {
    let Some(f) = a.first().filter(|v| v.obj().is_some()) else {
        return Err(cx.null_param("closure"));
    };
    let d = cx.num(a, 1, 0.)?;
    Ok(schedule(
        cx,
        d,
        Action::Callback(f.clone(), a.get(2..).unwrap_or_default().to_vec(), repeat),
    )
    .into())
}
fn cancel(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let id = cx.uint(a, 0, 0)?;
    st(cx).timers.retain(|x| x.id != id || matches!(x.action, Action::Event(_)));
    U
}
pub fn domain_id(cx: &Cx, t: &Value) -> DomainId {
    let id = cx.slot_num(t, 0) as u32;
    if (id as usize) < cx.avm.domains.len() { DomainId(id) } else { PLAYER }
}
pub fn domain(cx: &mut Cx, d: DomainId) -> Res<Value> {
    let o = cx.allocate(cx.avm.native_class("ApplicationDomain"))?;
    cx.set_slot(&o, 0, d.0.into());
    Ok(o)
}
pub const PACK: Pack = Pack {
    decls: "",
    allocs: &[],
    fns: &[
        ("setInterval", |cx, _, a| callback(cx, a, true)),
        ("setTimeout", |cx, _, a| callback(cx, a, false)),
        ("clearInterval", cancel),
        ("clearTimeout", cancel),
        ("Timer", |cx, t, a| {
            delay(cx, t, a)?;
            let n = cx.int(a, 1, 0)?;
            cx.set_slot(t, 2, n.into());
            U
        }),
        ("Timer.start", start),
        ("Timer.stop", |cx, t, _| {
            stop(cx, t);
            U
        }),
        ("Timer.reset", |cx, t, _| {
            stop(cx, t);
            cx.set_slot(t, 3, 0.into());
            U
        }),
        ("Timer.running", |cx, t, _| {
            Ok(st(cx).timers.iter().any(|x| x.matches(t)).into())
        }),
        ("Timer.delay", |cx, t, _| Ok(cx.slot(t, 1))),
        ("Timer.delay=", delay),
        ("Timer.currentCount", |cx, t, _| Ok(cx.slot(t, 3))),
        ("Timer.repeatCount", |cx, t, _| Ok(cx.slot(t, 2))),
        ("Timer.repeatCount=", |cx, t, a| {
            let n = cx.int(a, 0, 0)?;
            cx.set_slot(t, 2, n.into());
            if n > 0 && cx.slot_num(t, 3) >= n as f64 {
                stop(cx, t)
            }
            U
        }),
        ("ApplicationDomain", |cx, t, a| {
            let parent = a.first().filter(|v| !v.is_nullish()).map_or(PLAYER, |v| domain_id(cx, v));
            let d = cx.avm.new_domain(Some(parent));
            cx.set_slot(t, 0, d.0.into());
            U
        }),
        ("ApplicationDomain.currentDomain", |cx, _, _| domain(cx, caller_domain(cx))),
        ("ApplicationDomain.parentDomain", |cx, t, _| {
            match cx.avm.domains[domain_id(cx, t).0 as usize].parent {
                Some(d) => domain(cx, d),
                None => Ok(Value::Null),
            }
        }),
        ("ApplicationDomain.getDefinition", |cx, t, a| {
            let name = cx.string(a, 0, "")?.to_string();
            cx.definition(domain_id(cx, t), &name)?
                .ok_or_else(|| cx.ref_error(1065, &format!("Variable {name} is not defined.")))
        }),
        ("ApplicationDomain.hasDefinition", |cx, t, a| {
            let name = cx.string(a, 0, "")?.to_string();
            Ok(cx.definition(domain_id(cx, t), &name)?.is_some().into())
        }),
        ("ApplicationDomain.MIN_DOMAIN_MEMORY_LENGTH", |_, _, _| Ok((MIN_DOMAIN_MEMORY_LENGTH as u32).into())),
        ("ApplicationDomain.domainMemory", |cx, t, _| {
            Ok(cx.avm.domains[domain_id(cx, t).0 as usize].memory.into())
        }),
        ("ApplicationDomain.domainMemory=", |cx, t, a| {
            let o = a.first().and_then(Value::obj);
            if o.is_some_and(|v| byte_array::data_of(cx, v).is_none_or(|b| b.len() < MIN_DOMAIN_MEMORY_LENGTH)) {
                return Err(cx.range_error(1506, "The specified range is invalid."));
            }
            let i = domain_id(cx, t).0 as usize;
            cx.avm.domains[i].memory = o;
            U
        }),
        ("LoaderContext", |cx, t, a| {
            for (i, v) in a.iter().take(3).enumerate() {
                cx.set_slot(t, i, v.clone());
            }
            U
        }),
        ("Security.sandboxType", |_, _, _| Ok("remote".into())),
        ("Capabilities.version", |_, _, _| Ok("WIN 32,0,0,465".into())),
        ("Capabilities.language", |_, _, _| Ok("en".into())),
        ("Capabilities.os", |_, _, _| Ok("Windows 10".into())),
        ("Capabilities.playerType", |_, _, _| Ok("PlugIn".into())),
        ("Capabilities.manufacturer", |_, _, _| Ok("Adobe Windows".into())),
        ("Capabilities.screenResolutionX", |cx, _, _| Ok(st(cx).swfs[0].size.0.into())),
        ("Capabilities.screenResolutionY", |cx, _, _| Ok(st(cx).swfs[0].size.1.into())),
        ("Capabilities.screenDPI", |_, _, _| Ok(96.0.into())),
        ("Capabilities.pixelAspectRatio", |_, _, _| Ok(1.0.into())),
        ("Capabilities.hasAudio", |_, _, _| Ok(true.into())),
        ("Capabilities.hasMP3", |_, _, _| Ok(true.into())),
        ("Capabilities.hasStreamingAudio", |_, _, _| Ok(true.into())),
        ("Mouse.hide", |cx, _, _| {
            st(cx).input.hidden = true;
            U
        }),
        ("Mouse.show", |cx, _, _| {
            st(cx).input.hidden = false;
            U
        }),
        ("Mouse.cursor", |cx, _, _| {
            let s = &st(cx).input.cursor;
            Ok(if s.is_empty() { "auto".into() } else { s.clone().into() })
        }),
        ("Mouse.cursor=", |cx, _, a| {
            let s = cx.string(a, 0, "auto")?.to_string();
            st(cx).input.cursor = s;
            U
        }),
        ("Mouse.supportsCursor", |_, _, _| Ok(true.into())),
        ("ContextMenu", |cx, t, _| {
            let items = cx.avm.new_array(vec![]);
            cx.set_public(t, "customItems", items)?;
            let built = cx.make("ContextMenuBuiltInItems", &[])?;
            cx.set_public(t, "builtInItems", built)?;
            let clipboard = cx.make("ContextMenuClipboardItems", &[])?;
            cx.set_public(t, "clipboardItems", clipboard)?;
            U
        }),
        ("ContextMenuItem", |cx, t, a| {
            let caption = cx.string(a, 0, "")?;
            cx.set_public(t, "caption", caption.into())?;
            for (i, name, default) in [(1, "separatorBefore", false), (2, "enabled", true), (3, "visible", true)] {
                cx.set_public(t, name, cx.boolean(a, i, default).into())?;
            }
            U
        }),
    ],
};
