//! TextFormat: a bag of formatting fields (null when unset).

use crate::builtins::global;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res, TextFormatData};

pub const FIELDS: [&str; 18] = [
    "font",
    "size",
    "color",
    "bold",
    "italic",
    "underline",
    "url",
    "target",
    "align",
    "leftMargin",
    "rightMargin",
    "indent",
    "leading",
    "blockIndent",
    "bullet",
    "letterSpacing",
    "kerning",
    "tabStops",
];

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(this);
    };
    // Constructor order: font, size, color, bold, italic, underline, url,
    // target, align, leftMargin, rightMargin, indent, leading.
    for (i, k) in FIELDS.iter().enumerate() {
        let v = if i < 13 { args.get(i).cloned().unwrap_or(Value::Null) } else { Value::Null };
        let v = if matches!(v, Value::Undefined) { Value::Null } else { v };
        avm.set_str(h, o, k, v)?;
    }
    Ok(this)
}

fn get_text_extent(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let f = read(avm, h, &this)?;
    let s = match args.first() {
        Some(v) => avm.to_string(h, v)?.to_string(),
        None => String::new(),
    };
    let (w, hh) = h.text_extent(&f, &s);
    crate::builtins::object_with(
        avm,
        h,
        &[("width", w), ("height", hh), ("textFieldWidth", w + 4.0), ("textFieldHeight", hh + 4.0), ("ascent", hh * 0.8), ("descent", hh * 0.2)],
    )
}

/// A TextFormat object's fields.
pub fn read(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<TextFormatData> {
    let mut f = TextFormatData::default();
    let Value::Object(o) = v else {
        return Ok(f);
    };
    let o = *o;
    let get = |avm: &mut Avm1, h: &mut dyn Avm1Host, k: &str| -> Res<Option<Value>> {
        let v = avm.get_str(h, o, k)?;
        Ok(if v.is_nullish() { None } else { Some(v) })
    };
    let num = |avm: &mut Avm1, h: &mut dyn Avm1Host, k: &str| -> Res<Option<f64>> {
        Ok(match get(avm, h, k)? {
            Some(v) => Some(avm.to_number(h, &v)?).filter(|n| !n.is_nan()),
            None => None,
        })
    };
    let ver = avm.version;
    let boolean = |avm: &mut Avm1, h: &mut dyn Avm1Host, k: &str| -> Res<Option<bool>> { Ok(get(avm, h, k)?.map(|v| v.as_bool(ver))) };
    let string = |avm: &mut Avm1, h: &mut dyn Avm1Host, k: &str| -> Res<Option<String>> {
        Ok(match get(avm, h, k)? {
            Some(v) => Some(avm.to_string(h, &v)?.to_string()),
            None => None,
        })
    };
    f.font = string(avm, h, "font")?;
    f.size = num(avm, h, "size")?;
    f.color = num(avm, h, "color")?.map(crate::value::to_u32);
    f.bold = boolean(avm, h, "bold")?;
    f.italic = boolean(avm, h, "italic")?;
    f.underline = boolean(avm, h, "underline")?;
    f.url = string(avm, h, "url")?;
    f.target = string(avm, h, "target")?;
    f.align = string(avm, h, "align")?;
    f.left_margin = num(avm, h, "leftMargin")?;
    f.right_margin = num(avm, h, "rightMargin")?;
    f.indent = num(avm, h, "indent")?;
    f.leading = num(avm, h, "leading")?;
    f.block_indent = num(avm, h, "blockIndent")?;
    f.bullet = boolean(avm, h, "bullet")?;
    f.letter_spacing = num(avm, h, "letterSpacing")?;
    f.kerning = boolean(avm, h, "kerning")?;
    Ok(f)
}

/// A new TextFormat object from fields.
pub fn make(avm: &mut Avm1, h: &mut dyn Avm1Host, f: &TextFormatData) -> Res<Value> {
    let p = avm.protos.textformat;
    let o = avm.alloc(Some(p), crate::object::Kind::Plain);
    let s = |x: &Option<String>| x.as_ref().map(|s| Value::from(s.clone())).unwrap_or(Value::Null);
    let n = |x: Option<f64>| x.map(Value::Number).unwrap_or(Value::Null);
    let b = |x: Option<bool>| x.map(Value::Bool).unwrap_or(Value::Null);
    let vals = [
        ("font", s(&f.font)),
        ("size", n(f.size)),
        ("color", n(f.color.map(|c| c as f64))),
        ("bold", b(f.bold)),
        ("italic", b(f.italic)),
        ("underline", b(f.underline)),
        ("url", s(&f.url)),
        ("target", s(&f.target)),
        ("align", s(&f.align)),
        ("leftMargin", n(f.left_margin)),
        ("rightMargin", n(f.right_margin)),
        ("indent", n(f.indent)),
        ("leading", n(f.leading)),
        ("blockIndent", n(f.block_indent)),
        ("bullet", b(f.bullet)),
        ("letterSpacing", n(f.letter_spacing)),
        ("kerning", b(f.kerning)),
    ];
    for (k, v) in vals {
        avm.set_str(h, o, k, v)?;
    }
    let ts = match &f.tab_stops {
        Some(t) => Value::Object(avm.new_array(t.iter().map(|x| Value::Number(*x)).collect())),
        None => Value::Null,
    };
    avm.set_str(h, o, "tabStops", ts)?;
    Ok(Value::Object(o))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.textformat;
    let c = avm.new_class(construct, Some(construct), p);
    avm.define_fn(p, "getTextExtent", get_text_extent);
    global(avm, "TextFormat", Value::Object(c));
}
