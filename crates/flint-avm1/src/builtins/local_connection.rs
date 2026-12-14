//! LocalConnection: single-movie stub exposing domain() and connection methods.

use crate::builtins::{global, ret_true, undef};
use crate::object::{Kind, Native};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn construct(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    if let Value::Object(o) = this {
        avm.heap.get_mut(o).kind = Kind::Native(Box::new(Native::LocalConnection));
    }
    Ok(this)
}

fn domain(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    let url = h.movie_url(0);
    let d = if let Some((_, rest)) = url.split_once("://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.split(':').next().unwrap_or("");
        if host.is_empty() { "localhost" } else { host }
    } else {
        "localhost"
    };
    Ok(Value::str(d))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.local_connection;
    let c = avm.new_class(construct, Some(construct), p);
    avm.define_fn(p, "connect", ret_true);
    avm.define_fn(p, "send", ret_true);
    avm.define_fn(p, "close", undef);
    avm.define_fn(p, "domain", domain);
    avm.define_fn(p, "allowDomain", undef);
    avm.define_fn(p, "allowInsecureDomain", undef);
    global(avm, "LocalConnection", Value::Object(c));
}
