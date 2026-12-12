//! LoadVars: load, send, sendAndLoad, decode, toString, onData/onLoad;
//! and what happens when the host finishes a fetch for a script
//! (LoadVars, XML, loadVariables, loadMovie and MovieClipLoader).

use flint_heap::ObjRef;

use crate::builtins::{arg, global, opt_str};
use crate::object::DONT_ENUM;
use crate::value::{Value, escape, unescape};
use crate::{Avm1, Avm1Host, DisplayId, LoadKind, LoadTarget, Res};

/// `a=1&b=two` into name/value pairs (`+` is a space).
pub fn parse_vars(s: &str) -> Vec<(String, String)> {
    s.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (unescape(&k.replace('+', " ")), unescape(&v.replace('+', " ")))
        })
        .collect()
}

/// The enumerable, non-function properties of `o` as `a=1&b=two`.
fn encode_vars(avm: &mut Avm1, h: &mut dyn Avm1Host, o: ObjRef) -> Res<String> {
    let mut out = Vec::new();
    for k in avm.keys(h, o) {
        let a = avm.intern(&k);
        let v = avm.get(h, o, a)?;
        if avm.is_function(&v) {
            continue;
        }
        let s = avm.to_string(h, &v)?;
        out.push(format!("{}={}", escape(&k), escape(&s)));
    }
    Ok(out.join("&"))
}

/// Starts fetching `url` for a LoadVars or XML object: `loaded` goes
/// false and the object is kept alive until the answer arrives.
pub fn start_load(avm: &mut Avm1, h: &mut dyn Avm1Host, target: &Value, url: &str, method: &str, body: Option<String>) -> Res<()> {
    let Value::Object(o) = target else {
        return Ok(());
    };
    avm.define(*o, "loaded", Value::Bool(false), DONT_ENUM);
    avm.loaders.push(*o);
    h.load_url(url, method, body, LoadKind::Data(*o));
    Ok(())
}

fn method_of(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize) -> Res<String> {
    Ok(match opt_str(avm, h, args, i)? {
        Some(m) if m.eq_ignore_ascii_case("GET") => "GET".into(),
        _ => "POST".into(),
    })
}

fn construct(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(this)
}

fn load(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(url) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Bool(false));
    };
    start_load(avm, h, &this, &url, "GET", None)?;
    Ok(Value::Bool(true))
}

fn send_and_load(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(url) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Bool(false));
    };
    let (Value::Object(me), target @ Value::Object(_)) = (this, arg(args, 1)) else {
        return Ok(Value::Bool(false));
    };
    let method = method_of(avm, h, args, 2)?;
    let body = encode_vars(avm, h, me)?;
    start_load(avm, h, &target, &url, &method, Some(body))?;
    Ok(Value::Bool(true))
}

fn send(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let (Some(url), Value::Object(me)) = (opt_str(avm, h, args, 0)?, this) else {
        return Ok(Value::Bool(false));
    };
    let target = opt_str(avm, h, args, 1)?.unwrap_or_else(|| "_self".into());
    let vars = encode_vars(avm, h, me)?;
    let sep = if url.contains('?') { '&' } else { '?' };
    let full = if vars.is_empty() { url } else { format!("{url}{sep}{vars}") };
    h.navigate(&full, &target);
    Ok(Value::Bool(true))
}

fn decode(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Undefined);
    };
    let s = avm.to_string(h, &arg(args, 0))?;
    for (k, v) in parse_vars(&s) {
        avm.set_str(h, o, &k, Value::from(v))?;
    }
    Ok(Value::Undefined)
}

fn to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Undefined);
    };
    Ok(Value::from(encode_vars(avm, h, o)?))
}

/// The default onData: decode, mark loaded, then onLoad(success).
fn on_data(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Undefined);
    };
    let ok = match arg(args, 0) {
        Value::Undefined => false,
        v => {
            avm.call_method(h, &this, "decode", &[v])?;
            true
        }
    };
    avm.define(o, "loaded", Value::Bool(ok), DONT_ENUM);
    avm.call_method(h, &this, "onLoad", &[Value::Bool(ok)])?;
    Ok(Value::Undefined)
}

/// Bytes of the last answer: the object's `_bytes` (hidden), or
/// undefined before one arrived.
pub fn get_bytes_loaded(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    match this {
        Value::Object(o) => avm.get_str(h, o, "_bytesLoaded"),
        _ => Ok(Value::Undefined),
    }
}

pub fn get_bytes_total(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    match this {
        Value::Object(o) => avm.get_str(h, o, "_bytesTotal"),
        _ => Ok(Value::Undefined),
    }
}

impl Avm1 {
    fn drop_loader(&mut self, o: ObjRef) {
        if let Some(i) = self.loaders.iter().position(|l| *l == o) {
            self.loaders.swap_remove(i);
        }
    }

    /// A LoadVars or XML fetch finished: `onData(text)`, or
    /// `onData(undefined)` when it failed.
    pub fn data_loaded(&mut self, h: &mut dyn Avm1Host, o: ObjRef, text: Option<String>) {
        self.drop_loader(o);
        let n = text.as_ref().map(|t| t.len() as f64);
        if let Some(n) = n {
            self.define(o, "_bytesLoaded", Value::Number(n), DONT_ENUM);
            self.define(o, "_bytesTotal", Value::Number(n), DONT_ENUM);
        }
        let name = self.intern("onData");
        let arg = text.map(Value::from).unwrap_or(Value::Undefined);
        self.call_handler(h, o, name, &[arg]);
        self.run_queue(h);
    }

    /// loadVariables finished: the variables land on the clip, then its
    /// data event runs.
    pub fn variables_loaded(&mut self, h: &mut dyn Avm1Host, d: DisplayId, text: &str) {
        if !h.alive(d) {
            return;
        }
        let o = self.clip_object(h, d);
        for (k, v) in parse_vars(text) {
            let _ = self.set_str(h, o, &k, Value::from(v));
        }
        let name = self.intern("onData");
        self.call_handler(h, o, name, &[]);
        self.run_queue(h);
    }

    /// loadMovie / loadClip finished. `len` is the file's size, or None
    /// when it failed. MovieClipLoader listeners hear onLoadStart,
    /// onLoadProgress, onLoadComplete and onLoadInit, or onLoadError.
    pub fn movie_loaded(&mut self, h: &mut dyn Avm1Host, target: LoadTarget, loader: Option<ObjRef>, len: Option<f64>) {
        let Some(l) = loader else {
            return;
        };
        self.drop_loader(l);
        let clip = match target {
            LoadTarget::Clip(d) => h.alive(d).then_some(d),
            LoadTarget::Level(n) => h.level(n),
        };
        let t = self.clip_value(h, clip);
        let lv = Value::Object(l);
        let calls: Vec<Vec<Value>> = match len {
            Some(n) => vec![
                vec![Value::str("onLoadStart"), t.clone()],
                vec![Value::str("onLoadProgress"), t.clone(), Value::Number(n), Value::Number(n)],
                vec![Value::str("onLoadComplete"), t.clone(), Value::Number(200.0)],
                vec![Value::str("onLoadInit"), t.clone()],
            ],
            None => vec![vec![Value::str("onLoadError"), t.clone(), Value::str("URLNotFound"), Value::Number(0.0)]],
        };
        for args in calls {
            if let Ok(f) = self.get_str(h, l, "broadcastMessage") {
                if self.is_function(&f) {
                    self.call_top(h, f, lv.clone(), &args);
                }
            }
            self.run_queue(h);
        }
    }
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.load_vars;
    let c = avm.new_class(construct, Some(construct), p);
    avm.define_fn(p, "load", load);
    avm.define_fn(p, "send", send);
    avm.define_fn(p, "sendAndLoad", send_and_load);
    avm.define_fn(p, "decode", decode);
    avm.define_fn(p, "toString", to_string);
    avm.define_fn(p, "onData", on_data);
    avm.define_fn(p, "onLoad", crate::builtins::undef);
    avm.define_fn(p, "addRequestHeader", crate::builtins::undef);
    avm.define_fn(p, "getBytesLoaded", get_bytes_loaded);
    avm.define_fn(p, "getBytesTotal", get_bytes_total);
    avm.define(p, "contentType", Value::str("application/x-www-form-urlencoded"), DONT_ENUM);
    avm.define(p, "loaded", Value::Undefined, DONT_ENUM);
    global(avm, "LoadVars", Value::Object(c));
}
