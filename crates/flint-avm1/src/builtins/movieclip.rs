//! MovieClip: timeline control, attaching and removing clips, depths, hit
//! tests, coordinates, dragging, masks, loading, and the drawing API.

use crate::builtins::{arg, global, num, object_with, opt_str, this_clip};
use crate::object::{DONT_ENUM, Kind};
use crate::value::Value;
use crate::{Avm1, Avm1Host, DisplayId, DrawCmd, FrameRef, LoadKind, LoadTarget, NativeFn, Res};

type R = Res<Value>;

fn frame_arg(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<FrameRef> {
    Ok(match v {
        Value::Number(n) => FrameRef::Number(if n.is_finite() && *n >= 1.0 { *n as u32 } else { 1 }),
        Value::String(s) => match s.trim().parse::<f64>() {
            Ok(n) if s.trim().chars().all(|c| c.is_ascii_digit()) => FrameRef::Number(n.max(1.0) as u32),
            _ => FrameRef::Label(s.to_string()),
        },
        _ => {
            let n = avm.to_number(h, v)?;
            FrameRef::Number(if n.is_finite() && n >= 1.0 { n as u32 } else { 1 })
        }
    })
}

fn play(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        h.set_playing(d, true);
    }
    Ok(Value::Undefined)
}

fn stop(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        h.set_playing(d, false);
    }
    Ok(Value::Undefined)
}

fn goto_and_play(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        if let Some(v) = args.first() {
            let f = frame_arg(avm, h, v)?;
            h.goto(d, f, true);
        }
    }
    Ok(Value::Undefined)
}

fn goto_and_stop(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        if let Some(v) = args.first() {
            let f = frame_arg(avm, h, v)?;
            h.goto(d, f, false);
        }
    }
    Ok(Value::Undefined)
}

fn next_frame(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        h.step_frame(d, 1);
    }
    Ok(Value::Undefined)
}

fn prev_frame(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        h.step_frame(d, -1);
    }
    Ok(Value::Undefined)
}

/// Copies an init object's properties onto a new clip, then runs its
/// registered class's constructor on it at once (script-made clips).
pub fn init_clip(avm: &mut Avm1, h: &mut dyn Avm1Host, d: DisplayId, init: Option<&Value>) -> Res<Value> {
    let o = avm.clip_object(h, d);
    if let Some(Value::Object(src)) = init {
        let src = *src;
        let keys = avm.keys(h, src);
        for k in keys.iter().rev() {
            let v = avm.get_str(h, src, k)?;
            avm.set_str(h, o, k, v)?;
        }
    }
    if let Some(name) = h.symbol_name(d) {
        if let Some(c) = avm.registered_class(&name, h.version_of(d)) {
            let ca = avm.names.constructor_;
            avm.define_atom(o, ca, Value::Object(c), DONT_ENUM);
            if h.version_of(d) <= 5 {
                let cn = avm.names.constructor;
                avm.define_atom(o, cn, Value::Object(c), DONT_ENUM);
            }
            avm.call(h, Value::Object(c), Value::Object(o), &[])?;
        }
    }
    Ok(Value::Object(o))
}

fn depth_arg(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize) -> Res<Option<i32>> {
    // A missing depth skips the call; NaN and fractions convert like
    // ToInt32 (NaN is depth 0), as Flash does.
    if args.get(i).is_none() {
        return Ok(None);
    }
    let n = num(avm, h, args, i)?;
    Ok(Some(crate::value::to_i32(n)))
}

fn attach_movie(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let (Some(sym), Some(name)) = (opt_str(avm, h, args, 0)?, opt_str(avm, h, args, 1)?) else {
        return Ok(Value::Undefined);
    };
    let Some(depth) = depth_arg(avm, h, args, 2)? else {
        return Ok(Value::Undefined);
    };
    match h.attach_movie(d, &sym, &name, depth) {
        Some(c) => init_clip(avm, h, c, args.get(3)),
        None => Ok(Value::Undefined),
    }
}

fn duplicate_movie_clip(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let Some(name) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Undefined);
    };
    let Some(depth) = depth_arg(avm, h, args, 1)? else {
        return Ok(Value::Undefined);
    };
    match h.duplicate(d, &name, depth) {
        Some(c) => {
            let o = avm.clip_object(h, c);
            if let Some(Value::Object(src)) = args.get(2) {
                let src = *src;
                let keys = avm.keys(h, src);
                for k in keys.iter().rev() {
                    let v = avm.get_str(h, src, k)?;
                    avm.set_str(h, o, k, v)?;
                }
            }
            Ok(Value::Object(o))
        }
        None => Ok(Value::Undefined),
    }
}

fn create_empty_movie_clip(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let Some(name) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Undefined);
    };
    let Some(depth) = depth_arg(avm, h, args, 1)? else {
        return Ok(Value::Undefined);
    };
    match h.create_empty(d, &name, depth) {
        Some(c) => Ok(Value::Object(avm.clip_object(h, c))),
        None => Ok(Value::Undefined),
    }
}

fn create_text_field(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let Some(name) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Undefined);
    };
    let Some(depth) = depth_arg(avm, h, args, 1)? else {
        return Ok(Value::Undefined);
    };
    let mut r = [0.0; 4];
    for (i, v) in r.iter_mut().enumerate() {
        let n = num(avm, h, args, 2 + i)?;
        *v = if n.is_nan() { 0.0 } else { n };
    }
    match h.create_text_field(d, &name, depth, (r[0], r[1], r[2], r[3])) {
        Some(c) => {
            let o = avm.clip_object(h, c);
            Ok(if h.version_of(d) >= 8 { Value::Object(o) } else { Value::Undefined })
        }
        None => Ok(Value::Undefined),
    }
}

fn remove_movie_clip(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        h.remove_clip(d);
    }
    Ok(Value::Undefined)
}

fn swap_depths(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let t = arg(args, 0);
    match &t {
        Value::Number(_) => {
            if let Some(depth) = depth_arg(avm, h, args, 0)? {
                h.swap_depths(d, Some(depth), None);
            }
        }
        Value::Object(_) | Value::String(_) => {
            if let Some(o) = avm.target_value(h, &t)? {
                h.swap_depths(d, None, Some(o));
            }
        }
        _ => {}
    }
    Ok(Value::Undefined)
}

fn get_depth(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    match this_clip(avm, h, &this) {
        Some(d) => Ok(Value::Number(h.depth(d) as f64)),
        None => Ok(Value::Undefined),
    }
}

fn get_next_highest_depth(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    match this_clip(avm, h, &this) {
        Some(d) => Ok(Value::Number(h.next_highest_depth(d) as f64)),
        None => Ok(Value::Undefined),
    }
}

fn get_instance_at_depth(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let Some(depth) = depth_arg(avm, h, args, 0)? else {
        return Ok(Value::Undefined);
    };
    let c = h.instance_at_depth(d, depth);
    Ok(avm.clip_value(h, c))
}

fn hit_test(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Bool(false));
    };
    if args.len() >= 2 {
        let x = num(avm, h, args, 0)?;
        let y = num(avm, h, args, 1)?;
        if x.is_nan() || y.is_nan() {
            return Ok(Value::Bool(false));
        }
        let shape = arg(args, 2).as_bool(avm.version);
        return Ok(Value::Bool(h.hit_test_point(d, x, y, shape)));
    }
    if let Some(v) = args.first() {
        if let Some(o) = avm.target_value(h, v)? {
            return Ok(Value::Bool(h.hit_test_clip(d, o)));
        }
    }
    Ok(Value::Bool(false))
}

fn get_bounds(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let space = match args.first() {
        Some(v) => match avm.target_value(h, v)? {
            Some(s) => Some(s),
            None => return Ok(Value::Undefined),
        },
        None => Some(d),
    };
    let (x0, y0, x1, y1) = h.bounds(d, space);
    object_with(avm, h, &[("xMin", x0), ("xMax", x1), ("yMin", y0), ("yMax", y1)])
}

fn point_args(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value]) -> Res<Option<(flint_heap::ObjRef, f64, f64)>> {
    let Some(Value::Object(p)) = args.first() else {
        return Ok(None);
    };
    let p = *p;
    let x = avm.get_str(h, p, "x")?;
    let y = avm.get_str(h, p, "y")?;
    let x = avm.to_number(h, &x)?;
    let y = avm.to_number(h, &y)?;
    Ok(Some((p, x, y)))
}

fn local_to_global(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    if let Some((p, x, y)) = point_args(avm, h, args)? {
        let (gx, gy) = h.local_to_global(d, x, y);
        avm.set_str(h, p, "x", Value::Number(gx))?;
        avm.set_str(h, p, "y", Value::Number(gy))?;
    }
    Ok(Value::Undefined)
}

fn global_to_local(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    if let Some((p, x, y)) = point_args(avm, h, args)? {
        let (lx, ly) = h.global_to_local(d, x, y);
        avm.set_str(h, p, "x", Value::Number(lx))?;
        avm.set_str(h, p, "y", Value::Number(ly))?;
    }
    Ok(Value::Undefined)
}

fn start_drag(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let lock = arg(args, 0).as_bool(avm.version);
    let rect = if args.len() >= 5 {
        Some((num(avm, h, args, 1)?, num(avm, h, args, 2)?, num(avm, h, args, 3)?, num(avm, h, args, 4)?))
    } else {
        None
    };
    h.start_drag(d, lock, rect);
    Ok(Value::Undefined)
}

fn stop_drag(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> R {
    h.stop_drag();
    Ok(Value::Undefined)
}

fn set_mask(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let m = match args.first() {
        Some(Value::Null) | Some(Value::Undefined) | None => None,
        Some(v) => avm.target_value(h, v)?,
    };
    h.set_mask(d, m);
    Ok(Value::Bool(true))
}

fn method_arg(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize) -> Res<String> {
    Ok(opt_str(avm, h, args, i)?.map(|s| s.to_ascii_uppercase()).filter(|s| s == "GET" || s == "POST").unwrap_or_default())
}

fn load_movie(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let url = opt_str(avm, h, args, 0)?.unwrap_or_default();
    let method = method_arg(avm, h, args, 1)?;
    h.load_url(&url, &method, None, LoadKind::Movie { target: LoadTarget::Clip(d), loader: None });
    Ok(Value::Undefined)
}

fn unload_movie(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    if let Some(d) = this_clip(avm, h, &this) {
        h.unload_movie(LoadTarget::Clip(d));
    }
    Ok(Value::Undefined)
}

fn load_variables(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let url = opt_str(avm, h, args, 0)?.unwrap_or_default();
    let method = method_arg(avm, h, args, 1)?;
    h.load_url(&url, &method, None, LoadKind::Variables(d));
    Ok(Value::Undefined)
}

fn get_bytes_loaded(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    match this_clip(avm, h, &this) {
        Some(d) => Ok(Value::Number(h.bytes_loaded(d).0)),
        None => Ok(Value::Undefined),
    }
}

fn get_bytes_total(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    match this_clip(avm, h, &this) {
        Some(d) => Ok(Value::Number(h.bytes_loaded(d).1)),
        None => Ok(Value::Undefined),
    }
}

fn get_url(avm: &mut Avm1, h: &mut dyn Avm1Host, _this: Value, args: &[Value]) -> R {
    let url = opt_str(avm, h, args, 0)?.unwrap_or_default();
    let target = opt_str(avm, h, args, 1)?.unwrap_or_default();
    if let Some(cmd) = url.strip_prefix("FSCommand:").or_else(|| url.strip_prefix("fscommand:")) {
        h.fscommand(cmd, &target);
    } else {
        h.navigate(&url, &target);
    }
    Ok(Value::Undefined)
}

fn get_swf_version(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    match this_clip(avm, h, &this) {
        Some(d) => Ok(Value::Number(h.version_of(d) as f64)),
        None => Ok(Value::Number(-1.0)),
    }
}

fn attach_bitmap(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let id = match avm.native(&arg(args, 0)) {
        Some(crate::Native::BitmapData(id)) => *id,
        _ => return Ok(Value::Undefined),
    };
    let Some(depth) = depth_arg(avm, h, args, 1)? else {
        return Ok(Value::Undefined);
    };
    let smooth = arg(args, 3).as_bool(avm.version);
    h.attach_bitmap(d, id, depth, smooth);
    Ok(Value::Undefined)
}

// ---- drawing API ----

fn draw(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value, cmd: DrawCmd) {
    if let Some(d) = this_clip(avm, h, this) {
        h.draw(d, cmd);
    }
}

fn color_arg(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize, default: u32) -> Res<u32> {
    match args.get(i) {
        None | Some(Value::Undefined) => Ok(default),
        Some(v) => {
            let n = avm.to_number(h, v)?;
            Ok(if n.is_finite() { crate::value::to_u32(n) & 0xff_ffff } else { default })
        }
    }
}

fn alpha_arg(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize) -> Res<f64> {
    match args.get(i) {
        None | Some(Value::Undefined) => Ok(100.0),
        Some(v) => {
            let n = avm.to_number(h, v)?;
            Ok(if n.is_nan() { 0.0 } else { n.clamp(0.0, 100.0) })
        }
    }
}

fn begin_fill(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let cmd = match args.first() {
        None | Some(Value::Undefined) => DrawCmd::EndFill,
        Some(_) => DrawCmd::BeginFill { color: color_arg(avm, h, args, 0, 0)?, alpha: alpha_arg(avm, h, args, 1)? },
    };
    draw(avm, h, &this, cmd);
    Ok(Value::Undefined)
}

fn numbers(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<Vec<f64>> {
    let items = avm.array_items(v).unwrap_or_default();
    let mut out = Vec::with_capacity(items.len());
    for i in items {
        out.push(avm.to_number(h, &i)?);
    }
    Ok(out)
}

/// A gradient matrix from a flash.geom.Matrix-like object or a
/// `{matrixType: "box", x, y, w, h, r}` object.
fn gradient_matrix(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<[f64; 6]> {
    let Value::Object(o) = v else {
        return Ok([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    };
    let o = *o;
    let mt = avm.get_str(h, o, "matrixType")?;
    let f = |avm: &mut Avm1, h: &mut dyn Avm1Host, k: &str| -> Res<f64> {
        let x = avm.get_str(h, o, k)?;
        let n = avm.to_number(h, &x)?;
        Ok(if n.is_nan() { 0.0 } else { n })
    };
    if let Value::String(s) = &mt {
        if &**s == "box" {
            let (x, y, w, hh, r) = (f(avm, h, "x")?, f(avm, h, "y")?, f(avm, h, "w")?, f(avm, h, "h")?, f(avm, h, "r")?);
            return Ok(gradient_box(w, hh, r, x + w / 2.0, y + hh / 2.0));
        }
    }
    Ok([f(avm, h, "a")?, f(avm, h, "b")?, f(avm, h, "c")?, f(avm, h, "d")?, f(avm, h, "tx")?, f(avm, h, "ty")?])
}

/// Matrix.createGradientBox.
pub fn gradient_box(w: f64, h: f64, r: f64, tx: f64, ty: f64) -> [f64; 6] {
    let (s, c) = r.sin_cos();
    [w / 1638.4 * c, w / 1638.4 * s, -h / 1638.4 * s, h / 1638.4 * c, tx, ty]
}

fn begin_gradient_fill(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let kind = opt_str(avm, h, args, 0)?.unwrap_or_default();
    let radial = match kind.as_str() {
        "linear" => false,
        "radial" => true,
        _ => return Ok(Value::Undefined),
    };
    let colors: Vec<u32> = numbers(avm, h, &arg(args, 1))?.into_iter().map(|n| crate::value::to_u32(n) & 0xff_ffff).collect();
    let alphas = numbers(avm, h, &arg(args, 2))?;
    let ratios = numbers(avm, h, &arg(args, 3))?;
    if colors.is_empty() || colors.len() != alphas.len() || colors.len() != ratios.len() {
        return Ok(Value::Undefined);
    }
    let matrix = gradient_matrix(avm, h, &arg(args, 4))?;
    let spread = opt_str(avm, h, args, 5)?.unwrap_or_else(|| "pad".into());
    let interpolation = opt_str(avm, h, args, 6)?.unwrap_or_else(|| "rgb".into());
    let focal = num(avm, h, args, 7)?;
    let focal = if focal.is_nan() { 0.0 } else { focal };
    draw(avm, h, &this, DrawCmd::BeginGradientFill { radial, colors, alphas, ratios, matrix, spread, interpolation, focal });
    Ok(Value::Undefined)
}

fn begin_bitmap_fill(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let id = match avm.native(&arg(args, 0)) {
        Some(crate::Native::BitmapData(id)) => *id,
        _ => return Ok(Value::Undefined),
    };
    let matrix = match args.get(1) {
        Some(v @ Value::Object(_)) => Some(gradient_matrix(avm, h, v)?),
        _ => None,
    };
    let repeat = match args.get(2) {
        Some(v) => v.as_bool(avm.version),
        None => true,
    };
    let smooth = arg(args, 3).as_bool(avm.version);
    draw(avm, h, &this, DrawCmd::BeginBitmapFill { bitmap: id, matrix, repeat, smooth });
    Ok(Value::Undefined)
}

fn line_style(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let width = match args.first() {
        None | Some(Value::Undefined) | Some(Value::Null) => None,
        Some(v) => Some(avm.to_number(h, v)?),
    };
    let color = color_arg(avm, h, args, 1, 0)?;
    let alpha = alpha_arg(avm, h, args, 2)?;
    let pixel_hinting = arg(args, 3).as_bool(avm.version);
    let no_scale = opt_str(avm, h, args, 4)?;
    let caps = opt_str(avm, h, args, 5)?;
    let joints = opt_str(avm, h, args, 6)?;
    let miter = num(avm, h, args, 7)?;
    let miter = if miter.is_nan() { 3.0 } else { miter };
    draw(avm, h, &this, DrawCmd::LineStyle { width, color, alpha, pixel_hinting, no_scale, caps, joints, miter });
    Ok(Value::Undefined)
}

fn two(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value]) -> Res<Option<(f64, f64)>> {
    if args.len() < 2 {
        return Ok(None);
    }
    let x = num(avm, h, args, 0)?;
    let y = num(avm, h, args, 1)?;
    Ok(Some((if x.is_nan() { 0.0 } else { x }, if y.is_nan() { 0.0 } else { y })))
}

fn move_to(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    if let Some((x, y)) = two(avm, h, args)? {
        draw(avm, h, &this, DrawCmd::MoveTo(x, y));
    }
    Ok(Value::Undefined)
}

fn line_to(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    if let Some((x, y)) = two(avm, h, args)? {
        draw(avm, h, &this, DrawCmd::LineTo(x, y));
    }
    Ok(Value::Undefined)
}

fn curve_to(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    if args.len() < 4 {
        return Ok(Value::Undefined);
    }
    let mut v = [0.0; 4];
    for (i, x) in v.iter_mut().enumerate() {
        let n = num(avm, h, args, i)?;
        *x = if n.is_nan() { 0.0 } else { n };
    }
    draw(avm, h, &this, DrawCmd::CurveTo(v[0], v[1], v[2], v[3]));
    Ok(Value::Undefined)
}

fn clear(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    draw(avm, h, &this, DrawCmd::Clear);
    Ok(Value::Undefined)
}

fn end_fill(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    draw(avm, h, &this, DrawCmd::EndFill);
    Ok(Value::Undefined)
}

fn noop(_: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> R {
    Ok(Value::Undefined)
}

// ---- filters ----

fn get_transform(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    Ok(crate::builtins::geom::transform_new(avm, Some(d)))
}

/// `clip.transform = other.transform` copies the matrix and colours.
fn set_transform(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let from = crate::builtins::geom::transform_target(avm, h, &arg(args, 0));
    if let (Some(d), Some(s)) = (this_clip(avm, h, &this), from) {
        let m = h.matrix(s, false);
        h.set_matrix(d, m);
        let ct = h.color_transform(s);
        h.set_color_transform(d, ct);
    }
    Ok(Value::Undefined)
}

const BLEND: [(&str, flint_swf::BlendMode); 14] = {
    use flint_swf::BlendMode as B;
    [
        ("normal", B::Normal),
        ("layer", B::Layer),
        ("multiply", B::Multiply),
        ("screen", B::Screen),
        ("lighten", B::Lighten),
        ("darken", B::Darken),
        ("difference", B::Difference),
        ("add", B::Add),
        ("subtract", B::Subtract),
        ("invert", B::Invert),
        ("alpha", B::Alpha),
        ("erase", B::Erase),
        ("overlay", B::Overlay),
        ("hardlight", B::HardLight),
    ]
};

fn get_blend_mode(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let m = h.blend_mode(d);
    Ok(BLEND.iter().find(|b| b.1 == m).map(|b| Value::from(b.0)).unwrap_or(Value::Undefined))
}

/// A name, or the number the file format uses (1 to 14).
pub fn blend_of(avm: &mut Avm1, h: &mut dyn Avm1Host, v: Value) -> Res<flint_swf::BlendMode> {
    Ok(match v {
        Value::Number(n) => flint_swf::BlendMode::from_u8(n as u8).unwrap_or_default(),
        v => {
            let s = avm.to_string(h, &v)?.to_string();
            BLEND.iter().find(|b| b.0 == s).map(|b| b.1).unwrap_or_default()
        }
    })
}

fn set_blend_mode(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let mode = blend_of(avm, h, arg(args, 0))?;
    h.set_blend_mode(d, mode);
    Ok(Value::Undefined)
}

fn get_filters(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let Value::Object(o) = this else {
        return Ok(Value::Undefined);
    };
    let stored = avm.get_str(h, o, "__filters")?;
    let items = avm.array_items(&stored).unwrap_or_default();
    let mut out = Vec::new();
    for f in items {
        out.push(crate::builtins::filters::clone_filter(avm, h, &f)?);
    }
    Ok(Value::Object(avm.new_array(out)))
}

fn set_filters(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let Some(d) = this_clip(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let Value::Object(o) = this else {
        return Ok(Value::Undefined);
    };
    let items = avm.array_items(&arg(args, 0)).unwrap_or_default();
    let mut kept = Vec::new();
    let mut filters = Vec::new();
    for f in items {
        if let Some(sf) = crate::builtins::filters::to_swf(avm, h, &f)? {
            filters.push(sf);
            kept.push(crate::builtins::filters::clone_filter(avm, h, &f)?);
        }
    }
    let arr = avm.new_array(kept);
    avm.define(o, "__filters", Value::Object(arr), DONT_ENUM);
    h.set_filters(d, filters);
    Ok(Value::Undefined)
}

fn movieclip_ctor(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let _ = avm;
    Ok(this)
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.movieclip;
    let ctor = avm.new_class(movieclip_ctor, None, p);
    let methods: &[(&str, NativeFn)] = &[
        ("play", play),
        ("stop", stop),
        ("gotoAndPlay", goto_and_play),
        ("gotoAndStop", goto_and_stop),
        ("nextFrame", next_frame),
        ("prevFrame", prev_frame),
        ("attachMovie", attach_movie),
        ("duplicateMovieClip", duplicate_movie_clip),
        ("createEmptyMovieClip", create_empty_movie_clip),
        ("createTextField", create_text_field),
        ("removeMovieClip", remove_movie_clip),
        ("swapDepths", swap_depths),
        ("getDepth", get_depth),
        ("getNextHighestDepth", get_next_highest_depth),
        ("getInstanceAtDepth", get_instance_at_depth),
        ("hitTest", hit_test),
        ("getBounds", get_bounds),
        ("getRect", get_bounds),
        ("localToGlobal", local_to_global),
        ("globalToLocal", global_to_local),
        ("startDrag", start_drag),
        ("stopDrag", stop_drag),
        ("setMask", set_mask),
        ("loadMovie", load_movie),
        ("unloadMovie", unload_movie),
        ("loadVariables", load_variables),
        ("getBytesLoaded", get_bytes_loaded),
        ("getBytesTotal", get_bytes_total),
        ("getURL", get_url),
        ("getSWFVersion", get_swf_version),
        ("attachBitmap", attach_bitmap),
        ("beginFill", begin_fill),
        ("beginGradientFill", begin_gradient_fill),
        ("beginBitmapFill", begin_bitmap_fill),
        ("lineStyle", line_style),
        ("lineGradientStyle", noop),
        ("moveTo", move_to),
        ("lineTo", line_to),
        ("curveTo", curve_to),
        ("clear", clear),
        ("endFill", end_fill),
        ("getTextSnapshot", noop),
    ];
    for (n, f) in methods {
        avm.define_fn(p, n, *f);
    }
    avm.define_accessor(p, "filters", get_filters, Some(set_filters));
    avm.define_accessor(p, "transform", get_transform, Some(set_transform));
    avm.define_accessor(p, "blendMode", get_blend_mode, Some(set_blend_mode));
    avm.define(p, "enabled", Value::Bool(true), DONT_ENUM);
    avm.define(p, "useHandCursor", Value::Bool(true), DONT_ENUM);
    global(avm, "MovieClip", Value::Object(ctor));
    let _ = Kind::Plain;
}
