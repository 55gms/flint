//! ContextMenu and ContextMenuItem: kept as objects (no menu is shown).

use crate::builtins::{arg, global};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn menu_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(this);
    };
    avm.set_str(h, o, "onSelect", arg(args, 0))?;
    let items = avm.new_array(Vec::new());
    avm.set_str(h, o, "customItems", Value::Object(items))?;
    let b = avm.new_object();
    for n in ["save", "zoom", "quality", "play", "loop", "rewind", "forward_back", "print"] {
        avm.set_str(h, b, n, Value::Bool(true))?;
    }
    avm.set_str(h, o, "builtInItems", Value::Object(b))?;
    Ok(this)
}

fn hide_built_in_items(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    if let Value::Object(o) = this {
        if let Value::Object(b) = avm.get_str(h, o, "builtInItems")? {
            for n in ["save", "zoom", "quality", "play", "loop", "rewind", "forward_back", "print"] {
                avm.set_str(h, b, n, Value::Bool(false))?;
            }
        }
    }
    Ok(Value::Undefined)
}

fn copy(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let o = avm.new_object();
    let p = avm.protos.context_menu;
    avm.heap.get_mut(o).proto = Some(p);
    if let Value::Object(src) = this {
        for k in ["onSelect", "customItems", "builtInItems"] {
            let v = avm.get_str(h, src, k)?;
            avm.set_str(h, o, k, v)?;
        }
    }
    Ok(Value::Object(o))
}

fn item_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(this);
    };
    avm.set_str(h, o, "caption", arg(args, 0))?;
    avm.set_str(h, o, "onSelect", arg(args, 1))?;
    let v = avm.version;
    let flag = |i: usize, d: bool| args.get(i).map(|x| x.as_bool(v)).unwrap_or(d);
    avm.set_str(h, o, "separatorBefore", Value::Bool(flag(2, false)))?;
    avm.set_str(h, o, "enabled", Value::Bool(flag(3, true)))?;
    avm.set_str(h, o, "visible", Value::Bool(flag(4, true)))?;
    Ok(this)
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.context_menu;
    let c = avm.new_class(menu_construct, Some(menu_construct), p);
    avm.define_fn(p, "hideBuiltInItems", hide_built_in_items);
    avm.define_fn(p, "copy", copy);
    global(avm, "ContextMenu", Value::Object(c));
    let p = avm.protos.context_menu_item;
    let c = avm.new_class(item_construct, Some(item_construct), p);
    global(avm, "ContextMenuItem", Value::Object(c));
}
