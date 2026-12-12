//! Error and its subclasses. Slots: message, name, id, stack trace.

use crate::natives::Pack;
use crate::value::Value;
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class Error dynamic
 v message:* name:* $id:int $stack:String
 g errorID:int
 m getStackTrace:String toString:String
 sm throwError:* getErrorMessage:String
 sg length:int
class ArgumentError < Error dynamic
class DefinitionError < Error dynamic
class EvalError < Error dynamic
class RangeError < Error dynamic
class ReferenceError < Error dynamic
class SecurityError < Error dynamic
class SyntaxError < Error dynamic
class TypeError < Error dynamic
class URIError < Error dynamic
class VerifyError < Error dynamic
class UninitializedError < Error dynamic
class flash.errors::StackOverflowError < Error dynamic
class flash.errors::ScriptTimeoutError < Error dynamic
class flash.errors::IllegalOperationError < Error dynamic
class flash.errors::IOError < Error dynamic
class flash.errors::EOFError < IOError dynamic
class flash.errors::MemoryError < Error dynamic
class flash.errors::InvalidSWFError < Error dynamic
",
    fns: &[
        ("Error", init),
        ("Error()", call),
        ("Error.errorID", id),
        ("Error.getStackTrace", stack),
        ("Error.toString", to_string),
        ("Error.throwError", throw_error),
        ("Error.getErrorMessage", get_message),
        ("Error.length", length),
    ],
    allocs: &[],
};

fn init(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let m = match a.first() {
        None => Value::from(""),
        Some(v) => Value::Str(cx.to_str(v)?),
    };
    let id = cx.int(a, 1, 0)?;
    // The nearest built-in ancestor names it.
    let c = cx.avm.class_of(this);
    let n = cx.avm.class(c).supers.iter().rev().find(|c| cx.avm.class(**c).abc.is_none()).copied();
    let name = n.map(|c| cx.avm.names.str(cx.avm.class(c).name.name).clone()).unwrap_or_else(|| "Error".into());
    let st = cx.stack_trace();
    cx.set_slot(this, 0, m);
    cx.set_slot(this, 1, Value::Str(name));
    cx.set_slot(this, 2, Value::Int(id));
    cx.set_slot(this, 3, st.into());
    Ok(Value::Undefined)
}

fn call(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    cx.make("Error", a)
}

fn id(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    Ok(cx.slot(this, 2))
}

fn length(_: &mut Cx, _: &Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Int(1))
}

fn to_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let n = cx.slot(this, 1);
    let m = cx.slot(this, 0);
    let n = cx.to_str(&n)?;
    let m = if m.is_nullish() { "".into() } else { cx.to_str(&m)? };
    Ok(if m.is_empty() { Value::Str(n) } else { format!("{n}: {m}").into() })
}

fn stack(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let t = to_string(cx, this, &[])?;
    let t = cx.to_str(&t)?;
    let s = cx.slot(this, 3);
    let s = if s.is_nullish() { "".into() } else { cx.to_str(&s)? };
    Ok(format!("{t}{s}").into())
}

fn throw_error(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let id = cx.int(a, 1, 0)?;
    let class = a.first().cloned().unwrap_or_default();
    let e = cx.construct(&class, &[format!("Error #{id}").into(), Value::Int(id)])?;
    Err(crate::Avm2Error::Thrown(e))
}

fn get_message(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let id = cx.int(a, 0, 0)?;
    Ok(format!("Error #{id}").into())
}
