//! flash.display.BitmapData: pixels live in the host (by id).

use crate::builtins::{arg, num};
use crate::object::{Kind, Native};
use crate::value::Value;
use crate::{Avm1, Avm1Host, BitmapDrawable, DrawHow, Res};

type R = Res<Value>;

fn id_of(avm: &Avm1, this: &Value) -> Option<u32> {
    match avm.native(this) {
        Some(Native::BitmapData(id)) => Some(*id),
        _ => None,
    }
}

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let w = num(avm, h, args, 0)?;
    let hh = num(avm, h, args, 1)?;
    // Flash Player 10 raised the limit for movies made for it.
    let fits = if avm.version >= 10 { w <= 8191.0 && hh <= 8191.0 && w * hh <= 16_777_215.0 } else { w <= 2880.0 && hh <= 2880.0 };
    if !(w >= 1.0 && hh >= 1.0 && fits) {
        return Ok(Value::Undefined);
    }
    let transparent = args.get(2).map(|v| v.as_bool(avm.version)).unwrap_or(true);
    let fill = match args.get(3) {
        Some(v) => crate::value::to_u32(avm.to_number(h, v)?),
        None => 0xffff_ffff,
    };
    let Some(id) = h.bitmap_new(w as u32, hh as u32, transparent, fill) else {
        return Ok(Value::Undefined);
    };
    if let Value::Object(o) = this {
        avm.heap.get_mut(o).kind = Kind::Native(Box::new(Native::BitmapData(id)));
    }
    Ok(this)
}

fn width(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    Ok(match id_of(avm, &this) {
        Some(id) => Value::Number(h.bitmap_size(id).0 as f64),
        None => Value::Number(-1.0),
    })
}

fn height(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    Ok(match id_of(avm, &this) {
        Some(id) => Value::Number(h.bitmap_size(id).1 as f64),
        None => Value::Number(-1.0),
    })
}

fn transparent(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    Ok(Value::Bool(id_of(avm, &this).is_some_and(|id| h.bitmap_transparent(id))))
}

fn rect(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let (w, hh) = h.bitmap_size(id);
    rectangle(avm, h, (0, 0, w, hh))
}

fn rectangle(avm: &mut Avm1, h: &mut dyn Avm1Host, (x, y, w, hh): (u32, u32, u32, u32)) -> R {
    let p = avm.protos.rectangle;
    let o = avm.alloc(Some(p), Kind::Plain);
    for (k, v) in [("x", x), ("y", y), ("width", w), ("height", hh)] {
        avm.set_str(h, o, k, Value::Number(v as f64))?;
    }
    Ok(Value::Object(o))
}

/// `getColorBoundsRect(mask, color, findColor = true)`.
fn color_bounds(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let mask = crate::value::to_u32(num(avm, h, args, 0)?);
    let color = crate::value::to_u32(num(avm, h, args, 1)?);
    let find = args.get(2).map(|v| v.as_bool(avm.version)).unwrap_or(true);
    let r = h.bitmap_color_bounds(id, mask, color, find);
    rectangle(avm, h, r)
}

fn xy(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value]) -> Res<(i32, i32)> {
    let x = num(avm, h, args, 0)?;
    let y = num(avm, h, args, 1)?;
    Ok((if x.is_finite() { x as i32 } else { -1 }, if y.is_finite() { y as i32 } else { -1 }))
}

fn get_pixel(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Number(0.0));
    };
    let (x, y) = xy(avm, h, args)?;
    Ok(Value::Number((h.bitmap_get(id, x, y) & 0xff_ffff) as f64))
}

fn get_pixel32(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Number(0.0));
    };
    let (x, y) = xy(avm, h, args)?;
    Ok(Value::Number(h.bitmap_get(id, x, y) as i32 as f64))
}

fn set_pixel(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let (x, y) = xy(avm, h, args)?;
    let c = crate::value::to_u32(num(avm, h, args, 2)?);
    h.bitmap_set(id, x, y, c, true);
    Ok(Value::Undefined)
}

fn set_pixel32(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let (x, y) = xy(avm, h, args)?;
    let c = crate::value::to_u32(num(avm, h, args, 2)?);
    h.bitmap_set(id, x, y, c, false);
    Ok(Value::Undefined)
}

fn fill_rect(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let r = arg(args, 0);
    let Value::Object(ro) = r else {
        return Ok(Value::Undefined);
    };
    let mut v = [0i32; 4];
    for (i, k) in ["x", "y", "width", "height"].iter().enumerate() {
        let x = avm.get_str(h, ro, k)?;
        v[i] = avm.to_i32(h, &x)?;
    }
    let c = crate::value::to_u32(num(avm, h, args, 1)?);
    h.bitmap_fill_rect(id, (v[0], v[1], v[2], v[3]), c);
    Ok(Value::Undefined)
}

fn draw(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let source = arg(args, 0);
    let src = match id_of(avm, &source) {
        Some(b) => Some(BitmapDrawable::Bitmap(b)),
        None => avm.target_value(h, &source)?.map(BitmapDrawable::Display),
    };
    if let Some(src) = src {
        let m = match args.get(1) {
            Some(Value::Object(mo)) => {
                let mo = *mo;
                let mut m = [0.0; 6];
                for (i, k) in ["a", "b", "c", "d", "tx", "ty"].iter().enumerate() {
                    let x = avm.get_str(h, mo, k)?;
                    m[i] = avm.to_number(h, &x)?;
                }
                Some(m)
            }
            _ => None,
        };
        let color = match arg(args, 2) {
            v @ Value::Object(_) => Some(crate::builtins::geom::ct_of(avm, h, &v)?).filter(|c| c.iter().all(|x| x.is_finite())),
            _ => None,
        };
        let blend = match arg(args, 3) {
            Value::Undefined | Value::Null => flint_swf::BlendMode::Normal,
            v => crate::builtins::movieclip::blend_of(avm, h, v)?,
        };
        let clip = match arg(args, 4) {
            Value::Object(r) => {
                let mut c = [0.0; 4];
                for (i, k) in ["x", "y", "width", "height"].iter().enumerate() {
                    let x = avm.get_str(h, r, k)?;
                    c[i] = avm.to_number(h, &x)?;
                }
                Some(c)
            }
            _ => None,
        };
        h.bitmap_draw(id, src, DrawHow { matrix: m, color, blend, clip });
    }
    Ok(Value::Undefined)
}

fn dispose(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    if let Some(id) = id_of(avm, &this) {
        h.bitmap_dispose(id);
    }
    Ok(Value::Undefined)
}

fn clone(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let Some(id) = id_of(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let (w, hh) = h.bitmap_size(id);
    let Some(copy) = h.bitmap_new(w, hh, h.bitmap_transparent(id), 0) else {
        return Ok(Value::Undefined);
    };
    h.bitmap_draw(copy, BitmapDrawable::Bitmap(id), DrawHow::default());
    let p = avm.protos.bitmap_data;
    Ok(Value::Object(avm.alloc(Some(p), Kind::Native(Box::new(Native::BitmapData(copy))))))
}

fn load_bitmap(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> R {
    let name = avm.to_string(h, &arg(args, 0))?;
    let Some(id) = h.library_bitmap(0, &name) else {
        return Ok(Value::Undefined);
    };
    let p = avm.protos.bitmap_data;
    let o = avm.alloc(Some(p), Kind::Native(Box::new(Native::BitmapData(id))));
    Ok(Value::Object(o))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.bitmap_data;
    let c = avm.new_class(construct, Some(construct), p);
    avm.define_accessor(p, "width", width, None);
    avm.define_accessor(p, "height", height, None);
    avm.define_accessor(p, "transparent", transparent, None);
    avm.define_accessor(p, "rectangle", rect, None);
    for (n, f) in [
        ("getPixel", get_pixel as crate::NativeFn),
        ("getPixel32", get_pixel32),
        ("setPixel", set_pixel),
        ("setPixel32", set_pixel32),
        ("fillRect", fill_rect),
        ("draw", draw),
        ("getColorBoundsRect", color_bounds),
        ("dispose", dispose),
        ("clone", clone),
    ] {
        avm.define_fn(p, n, f);
    }
    avm.define_fn(c, "loadBitmap", load_bitmap);
    let ns = crate::builtins::geom::package(avm, "display");
    avm.define(ns, "BitmapData", Value::Object(c), 0);
}
