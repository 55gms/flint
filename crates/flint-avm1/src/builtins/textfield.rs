//! TextField: dynamic and input text. The fields' properties (`text`,
//! `htmlText`, `scroll` …) are read and written through the host in
//! `ops.rs`; this file holds the prototype's methods.

use crate::builtins::{arg, global, num, this_clip, textformat};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res, TextProp};

type R = Res<Value>;

fn ctor(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    Ok(this)
}

/// (begin, end) from optional index arguments, as get/setTextFormat take
/// them: none is the whole text, one is that character.
fn range(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value]) -> Res<Option<(i32, i32)>> {
    let idx = |avm: &mut Avm1, h: &mut dyn Avm1Host, i: usize| -> Res<Option<i32>> {
        match args.get(i) {
            None | Some(Value::Undefined) | Some(Value::Null) => Ok(None),
            Some(_) => {
                let n = num(avm, h, args, i)?;
                Ok(Some(if n.is_nan() { 0 } else { crate::value::to_i32(n) }))
            }
        }
    };
    let b = idx(avm, h, 0)?;
    let e = idx(avm, h, 1)?;
    Ok(match (b, e) {
        (None, _) => None,
        (Some(b), None) => Some((b, b + 1)),
        (Some(b), Some(e)) => Some((b, e)),
    })
}

fn get_text_format(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let r = range(avm, h, args)?;
    let f = h.text_format(d, r, false);
    textformat::make(avm, h, &f)
}

fn set_text_format(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    // setTextFormat(fmt), (i, fmt) or (b, e, fmt): the format is last.
    let Some(last) = args.iter().rposition(|v| matches!(v, Value::Object(_))) else {
        return Ok(Value::Undefined);
    };
    let f = textformat::read(avm, h, &args[last])?;
    let r = range(avm, h, &args[..last])?;
    h.set_text_format(d, r, &f, false);
    Ok(Value::Undefined)
}

fn get_new_text_format(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let f = h.text_format(d, None, true);
    textformat::make(avm, h, &f)
}

fn set_new_text_format(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let f = textformat::read(avm, h, &arg(args, 0))?;
    h.set_text_format(d, None, &f, true);
    Ok(Value::Undefined)
}

fn replace_sel(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let s = avm.to_string(h, &arg(args, 0))?.to_string();
    h.replace_sel(d, &s);
    Ok(Value::Undefined)
}

fn replace_text(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let b = num(avm, h, args, 0)?;
    let e = num(avm, h, args, 1)?;
    let s = avm.to_string(h, &arg(args, 2))?.to_string();
    if b.is_nan() || e.is_nan() || b < 0.0 || e < b {
        return Ok(Value::Undefined);
    }
    let text = match h.text_get(d, TextProp::Text) {
        Value::String(t) => t.to_string(),
        _ => String::new(),
    };
    let chars: Vec<char> = text.chars().collect();
    let (b, e) = ((b as usize).min(chars.len()), (e as usize).min(chars.len()));
    let mut out: String = chars[..b].iter().collect();
    out.push_str(&s);
    out.extend(&chars[e..]);
    h.text_set(d, TextProp::Text, Value::from(out));
    Ok(Value::Undefined)
}

fn remove_text_field(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        if h.depth(d) >= 0 {
            h.remove_clip(d);
        }
    }
    Ok(Value::Undefined)
}

fn get_depth(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    match this_clip(avm, h, &this) {
        Some(d) => Ok(Value::Number(h.depth(d) as f64)),
        None => Ok(Value::Undefined),
    }
}

fn get_font_list(avm: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> R {
    let names = ["_sans", "_serif", "_typewriter", "Arial", "Courier New", "Times New Roman", "Verdana"];
    let a = avm.new_array(names.iter().map(|n| Value::str(n)).collect());
    Ok(Value::Object(a))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.textfield;
    let c = avm.new_class(ctor, None, p);
    for (name, f) in [
        ("getTextFormat", get_text_format as crate::NativeFn),
        ("setTextFormat", set_text_format),
        ("getNewTextFormat", get_new_text_format),
        ("setNewTextFormat", set_new_text_format),
        ("replaceSel", replace_sel),
        ("replaceText", replace_text),
        ("removeTextField", remove_text_field),
        ("getDepth", get_depth),
        ("addListener", crate::builtins::as_broadcaster::add_listener),
        ("removeListener", crate::builtins::as_broadcaster::remove_listener),
    ] {
        avm.define_fn(p, name, f);
    }
    avm.define_fn(c, "getFontList", get_font_list);
    global(avm, "TextField", Value::Object(c));
}
