//! flash.text on the player's text fields.

use std::rc::Rc;

use flint_avm1::{Avm1Host, TextFormatData, TextProp};
use flint_avm2::builtins::array::items;
use flint_avm2::{Cx, Pack, Res, Value};

use super::{geom, me, node_of, pl, st};
use crate::avm::{apply_format_data, format_data, pack};
use crate::display::NodeId;
use crate::library::Character;
use crate::text::{AutoSize, Layout, TextField};

const U: Res<Value> = Ok(Value::Undefined);

type V1 = flint_avm1::Value;

fn get(cx: &mut Cx, t: &Value, p: TextProp) -> Res<V1> {
    let id = me(cx, t)?;
    Ok(Avm1Host::text_get(pl(cx), pack(id), p))
}

fn num(cx: &mut Cx, t: &Value, p: TextProp) -> Res<Value> {
    Ok(match get(cx, t, p)? {
        V1::Number(n) => n.into(),
        _ => 0.0.into(),
    })
}

fn int(cx: &mut Cx, t: &Value, p: TextProp) -> Res<Value> {
    Ok(match get(cx, t, p)? {
        V1::Number(n) => Value::Int(n as i32),
        _ => 0.into(),
    })
}

fn flag(cx: &mut Cx, t: &Value, p: TextProp) -> Res<Value> {
    Ok(matches!(get(cx, t, p)?, V1::Bool(true)).into())
}

fn string(cx: &mut Cx, t: &Value, p: TextProp) -> Res<Value> {
    Ok(match get(cx, t, p)? {
        V1::String(s) => s.to_string().into(),
        _ => Value::Null,
    })
}

/// A field that sizes itself does so at once, so its size and place read
/// right.
fn changed(cx: &mut Cx, id: NodeId) {
    let p = pl(cx);
    if p.field(id).is_some_and(|t| t.auto_size != AutoSize::None) {
        p.field_layout(id);
    }
    p.tree.mark_dirty(id);
}

fn set(cx: &mut Cx, t: &Value, p: TextProp, v: V1) -> Res<Value> {
    let id = me(cx, t)?;
    Avm1Host::text_set(pl(cx), pack(id), p, v);
    changed(cx, id);
    U
}

fn set_flag(cx: &mut Cx, t: &Value, a: &[Value], p: TextProp) -> Res<Value> {
    let v = cx.boolean(a, 0, false);
    set(cx, t, p, V1::Bool(v))
}

fn set_num(cx: &mut Cx, t: &Value, a: &[Value], p: TextProp) -> Res<Value> {
    let v = cx.num(a, 0, 0.0)?;
    set(cx, t, p, V1::Number(v))
}

fn set_color(cx: &mut Cx, t: &Value, a: &[Value], p: TextProp) -> Res<Value> {
    let v = cx.uint(a, 0, 0)? & 0xFF_FFFF;
    set(cx, t, p, V1::Number(v as f64))
}

fn edit<R>(cx: &mut Cx, t: &Value, f: impl FnOnce(&mut TextField) -> R) -> Res<Option<R>> {
    let id = me(cx, t)?;
    let r = pl(cx).field_mut(id).map(f);
    changed(cx, id);
    Ok(r)
}

fn layout(cx: &mut Cx, t: &Value) -> Res<Option<(Rc<Layout>, usize)>> {
    let id = me(cx, t)?;
    let p = pl(cx);
    let l = p.field_layout(id);
    Ok(l.map(|l| (l, p.field(id).map_or(0, |t| t.len()))))
}

/// A TextFormat object's fields; null ones are left alone.
fn read_format(cx: &mut Cx, v: &Value) -> Res<TextFormatData> {
    let mut f = TextFormatData::default();
    if v.is_nullish() {
        return Ok(f);
    }
    let s = |cx: &mut Cx, i: usize| -> Res<Option<String>> {
        let x = cx.slot(v, i);
        Ok(if x.is_nullish() { None } else { Some(cx.to_str(&x)?.to_string()) })
    };
    let n = |cx: &mut Cx, i: usize| -> Res<Option<f64>> {
        let x = cx.slot(v, i);
        Ok(if x.is_nullish() { None } else { Some(cx.to_num(&x)?) })
    };
    let b = |cx: &mut Cx, i: usize| {
        let x = cx.slot(v, i);
        (!x.is_nullish()).then(|| x.truthy())
    };
    f.font = s(cx, 0)?;
    f.size = n(cx, 1)?;
    f.color = n(cx, 2)?.map(flint_avm2::value::to_u32);
    f.bold = b(cx, 3);
    f.italic = b(cx, 4);
    f.underline = b(cx, 5);
    f.url = s(cx, 6)?;
    f.target = s(cx, 7)?;
    f.align = s(cx, 8)?;
    f.left_margin = n(cx, 9)?;
    f.right_margin = n(cx, 10)?;
    f.indent = n(cx, 11)?;
    f.leading = n(cx, 12)?;
    f.block_indent = n(cx, 13)?;
    f.bullet = b(cx, 14);
    f.kerning = b(cx, 16);
    f.letter_spacing = n(cx, 17)?;
    let tabs = cx.slot(v, 18);
    if !tabs.is_nullish() {
        f.tab_stops = Some(items(cx, &tabs).iter().map(|v| v.prim_number()).collect());
    }
    Ok(f)
}

fn format_obj(cx: &mut Cx, f: TextFormatData) -> Res<Value> {
    let o = cx.make("TextFormat", &[])?;
    let s = |v: Option<String>| v.map_or(Value::Null, Value::from);
    let n = |v: Option<f64>| v.map_or(Value::Null, |v| if v.fract() == 0.0 { Value::Int(v as i32) } else { v.into() });
    let b = |v: Option<bool>| v.map_or(Value::Null, Value::Bool);
    let tabs = cx.avm.new_array(f.tab_stops.unwrap_or_default().into_iter().map(Value::Number).collect());
    let all = [
        s(f.font),
        n(f.size),
        f.color.map_or(Value::Null, Value::Uint),
        b(f.bold),
        b(f.italic),
        b(f.underline),
        s(f.url),
        s(f.target),
        s(f.align),
        n(f.left_margin),
        n(f.right_margin),
        n(f.indent),
        n(f.leading),
        n(f.block_indent),
        b(f.bullet),
        "block".into(),
        b(f.kerning),
        n(f.letter_spacing),
        tabs,
    ];
    for (i, v) in all.into_iter().enumerate() {
        cx.set_slot(&o, i, v);
    }
    Ok(o)
}

/// The characters a (begin, end) pair of arguments names.
fn range(cx: &mut Cx, a: &[Value], i: usize, len: usize) -> Res<(usize, usize)> {
    let (b, e) = (cx.int(a, i, -1)?, cx.int(a, i + 1, -1)?);
    if b < 0 && e < 0 {
        return Ok((0, len));
    }
    let b = b.max(0) as usize;
    let e = if e < 0 { b + 1 } else { e as usize };
    if b > len || e > len {
        return Err(cx.range_error(2006, "The supplied index is out of bounds."));
    }
    Ok((b.min(e), e))
}

fn line_arg(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<(Rc<Layout>, usize)> {
    let i = cx.int(a, 0, 0)?;
    match layout(cx, t)? {
        Some((l, _)) if i >= 0 && (i as usize) < l.lines.len() => Ok((l, i as usize)),
        _ => Err(cx.range_error(2006, "The supplied index is out of bounds.")),
    }
}

fn px(v: f32) -> f64 {
    v as f64 / 20.0
}

/// The character at a point (pixels) of the field, if one is there.
fn char_at(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Option<(Rc<Layout>, usize)>> {
    let id = me(cx, t)?;
    let (x, y) = (cx.num(a, 0, 0.0)? as f32 * 20.0, cx.num(a, 1, 0.0)? as f32 * 20.0);
    let p = pl(cx);
    let Some(l) = p.field_layout(id) else {
        return Ok(None);
    };
    Ok(p.field(id).and_then(|f| {
        let b = f.bounds;
        let i = f.hit_char(&l, x, y);
        (x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1 && i < f.len()).then_some((l.clone(), i))
    }))
}

fn font_of(cx: &mut Cx, t: &Value) -> Option<Rc<crate::library::FontDef>> {
    let c = cx.avm.class_of(t);
    let supers = cx.avm.class(c).supers.clone();
    let ch = supers.iter().rev().find_map(|s| st(cx).symbols.get(s).copied())?;
    match pl(cx).library.get(ch) {
        Some(Character::Font(f)) => Some(f.clone()),
        _ => None,
    }
}

pub const PACK: Pack = Pack {
    decls: "",
    fns: &[
        ("TextFormat", geom::fill),
        ("TextField.text", |cx, t, _| string(cx, t, TextProp::Text)),
        ("TextField.text=", |cx, t, a| {
            let Some(s) = cx.opt_str(a, 0)? else {
                return Err(cx.null_param("text"));
            };
            let s = s.to_string();
            edit(cx, t, |f| {
                f.html = false;
                f.set_text(&s)
            })?;
            U
        }),
        ("TextField.htmlText", |cx, t, _| string(cx, t, TextProp::HtmlText)),
        ("TextField.htmlText=", |cx, t, a| {
            let Some(s) = cx.opt_str(a, 0)? else {
                return Err(cx.null_param("htmlText"));
            };
            let s = s.to_string();
            edit(cx, t, |f| {
                f.html = true;
                f.set_html(&s)
            })?;
            U
        }),
        ("TextField.appendText", |cx, t, a| {
            let s = cx.string(a, 0, "")?.to_string();
            edit(cx, t, |f| f.replace(f.len(), f.len(), &s))?;
            U
        }),
        ("TextField.replaceText", |cx, t, a| {
            let (b, e) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?);
            let s = cx.string(a, 2, "")?.to_string();
            edit(cx, t, |f| {
                let n = f.len() as i32;
                let (b, e) = (b.clamp(0, n), e.clamp(0, n));
                if b <= e {
                    f.replace(b as usize, e as usize, &s);
                }
            })?;
            U
        }),
        ("TextField.replaceSelectedText", |cx, t, a| {
            let s = cx.string(a, 0, "")?.to_string();
            edit(cx, t, |f| {
                let (b, e) = f.selection();
                f.replace(b, e, &s);
            })?;
            U
        }),
        ("TextField.length", |cx, t, _| int(cx, t, TextProp::Length)),
        ("TextField.textWidth", |cx, t, _| num(cx, t, TextProp::TextWidth)),
        ("TextField.textHeight", |cx, t, _| num(cx, t, TextProp::TextHeight)),
        ("TextField.textColor", |cx, t, _| {
            Ok(match get(cx, t, TextProp::TextColor)? {
                V1::Number(n) => Value::Uint(n as u32),
                _ => Value::Uint(0),
            })
        }),
        ("TextField.textColor=", |cx, t, a| set_color(cx, t, a, TextProp::TextColor)),
        ("TextField.autoSize", |cx, t, _| string(cx, t, TextProp::AutoSize)),
        ("TextField.autoSize=", |cx, t, a| {
            let s = cx.string(a, 0, "none")?.to_string();
            if !["none", "left", "center", "right"].contains(&s.as_str()) {
                return Err(cx.arg_error(2008, "Parameter autoSize must be one of the accepted values."));
            }
            set(cx, t, TextProp::AutoSize, V1::from(s))
        }),
        ("TextField.background", |cx, t, _| flag(cx, t, TextProp::Background)),
        ("TextField.background=", |cx, t, a| set_flag(cx, t, a, TextProp::Background)),
        ("TextField.backgroundColor", |cx, t, _| num(cx, t, TextProp::BackgroundColor)),
        ("TextField.backgroundColor=", |cx, t, a| set_color(cx, t, a, TextProp::BackgroundColor)),
        ("TextField.border", |cx, t, _| flag(cx, t, TextProp::Border)),
        ("TextField.border=", |cx, t, a| set_flag(cx, t, a, TextProp::Border)),
        ("TextField.borderColor", |cx, t, _| num(cx, t, TextProp::BorderColor)),
        ("TextField.borderColor=", |cx, t, a| set_color(cx, t, a, TextProp::BorderColor)),
        ("TextField.condenseWhite", |cx, t, _| flag(cx, t, TextProp::CondenseWhite)),
        ("TextField.condenseWhite=", |cx, t, a| set_flag(cx, t, a, TextProp::CondenseWhite)),
        ("TextField.displayAsPassword", |cx, t, _| flag(cx, t, TextProp::Password)),
        ("TextField.displayAsPassword=", |cx, t, a| set_flag(cx, t, a, TextProp::Password)),
        ("TextField.embedFonts", |cx, t, _| flag(cx, t, TextProp::EmbedFonts)),
        ("TextField.embedFonts=", |cx, t, a| set_flag(cx, t, a, TextProp::EmbedFonts)),
        ("TextField.multiline", |cx, t, _| flag(cx, t, TextProp::Multiline)),
        ("TextField.multiline=", |cx, t, a| set_flag(cx, t, a, TextProp::Multiline)),
        ("TextField.wordWrap", |cx, t, _| flag(cx, t, TextProp::WordWrap)),
        ("TextField.wordWrap=", |cx, t, a| set_flag(cx, t, a, TextProp::WordWrap)),
        ("TextField.selectable", |cx, t, _| flag(cx, t, TextProp::Selectable)),
        ("TextField.selectable=", |cx, t, a| set_flag(cx, t, a, TextProp::Selectable)),
        ("TextField.type", |cx, t, _| string(cx, t, TextProp::Type)),
        ("TextField.type=", |cx, t, a| {
            let s = cx.string(a, 0, "dynamic")?.to_string();
            set(cx, t, TextProp::Type, V1::from(s))
        }),
        ("TextField.maxChars", |cx, t, _| int(cx, t, TextProp::MaxChars)),
        ("TextField.maxChars=", |cx, t, a| set_num(cx, t, a, TextProp::MaxChars)),
        ("TextField.restrict", |cx, t, _| string(cx, t, TextProp::Restrict)),
        ("TextField.restrict=", |cx, t, a| {
            let s = cx.opt_str(a, 0)?.map(|s| s.to_string());
            edit(cx, t, |f| f.restrict = s)?;
            U
        }),
        ("TextField.scrollH", |cx, t, _| int(cx, t, TextProp::HScroll)),
        ("TextField.scrollH=", |cx, t, a| set_num(cx, t, a, TextProp::HScroll)),
        ("TextField.scrollV", |cx, t, _| int(cx, t, TextProp::Scroll)),
        ("TextField.scrollV=", |cx, t, a| {
            let max = match get(cx, t, TextProp::MaxScroll)? {
                V1::Number(n) => n,
                _ => 1.0,
            };
            let v = cx.num(a, 0, 1.0)?.clamp(1.0, max.max(1.0));
            set(cx, t, TextProp::Scroll, V1::Number(v))
        }),
        ("TextField.maxScrollH", |cx, t, _| int(cx, t, TextProp::MaxHScroll)),
        ("TextField.maxScrollV", |cx, t, _| int(cx, t, TextProp::MaxScroll)),
        ("TextField.bottomScrollV", |cx, t, _| int(cx, t, TextProp::BottomScroll)),
        ("TextField.numLines", |cx, t, _| Ok(layout(cx, t)?.map_or(1, |l| l.0.lines.len().max(1) as i32).into())),
        ("TextField.defaultTextFormat", |cx, t, _| {
            let id = me(cx, t)?;
            let f = pl(cx).field(id).map(|f| format_data(&[&f.new_format])).unwrap_or_default();
            format_obj(cx, f)
        }),
        ("TextField.defaultTextFormat=", |cx, t, a| {
            let f = match a.first() {
                Some(v @ Value::Obj(_)) => read_format(cx, v)?,
                _ => return Err(cx.null_param("format")),
            };
            edit(cx, t, |x| {
                apply_format_data(&mut x.new_format, &f);
                x.changed();
            })?;
            U
        }),
        ("TextField.getTextFormat", |cx, t, a| {
            let id = me(cx, t)?;
            let len = pl(cx).field(id).map_or(0, |f| f.len());
            let (b, e) = range(cx, a, 0, len)?;
            let f = pl(cx)
                .field(id)
                .map(|f| if len == 0 { format_data(&[&f.new_format]) } else { format_data(&f.formats_in(b, e)) })
                .unwrap_or_default();
            format_obj(cx, f)
        }),
        ("TextField.setTextFormat", |cx, t, a| {
            let id = me(cx, t)?;
            let f = match a.first() {
                Some(v @ Value::Obj(_)) => read_format(cx, v)?,
                _ => return Err(cx.null_param("format")),
            };
            let len = pl(cx).field(id).map_or(0, |f| f.len());
            let (b, e) = range(cx, a, 1, len)?;
            edit(cx, t, |x| x.apply_format(b, e, &|x| apply_format_data(x, &f)))?;
            U
        }),
        ("TextField.setSelection", |cx, t, a| {
            let (b, e) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?);
            edit(cx, t, |f| {
                let n = f.len() as i32;
                f.sel = (b.clamp(0, n) as usize, e.clamp(0, n) as usize);
            })?;
            U
        }),
        ("TextField.caretIndex", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(pl(cx).field(id).map_or(0, |f| f.sel.1 as i32).into())
        }),
        ("TextField.selectionBeginIndex", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(pl(cx).field(id).map_or(0, |f| f.selection().0 as i32).into())
        }),
        ("TextField.selectionEndIndex", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(pl(cx).field(id).map_or(0, |f| f.selection().1 as i32).into())
        }),
        ("TextField.selectedText", |cx, t, _| {
            let id = me(cx, t)?;
            let s = pl(cx).field(id).map(|f| {
                let (b, e) = f.selection();
                f.text().chars().skip(b).take(e - b).collect::<String>()
            });
            Ok(s.unwrap_or_default().into())
        }),
        ("TextField.textInteractionMode", |_, _, _| Ok("normal".into())),
        ("TextField.getLineMetrics", |cx, t, a| {
            let (l, i) = line_arg(cx, t, a)?;
            let n = l.lines[i];
            let c = cx.avm.native_class("TextLineMetrics");
            let o = cx.allocate(c)?;
            let x = l.char_x.get(n.start).copied().unwrap_or(0.0);
            let v = [px(x), px(n.width), px(n.ascent + n.descent + n.leading), px(n.ascent), px(n.descent), px(n.leading)];
            for (i, v) in v.into_iter().enumerate() {
                cx.set_slot(&o, i, v.into());
            }
            Ok(o)
        }),
        ("TextField.getLineText", |cx, t, a| {
            let (l, i) = line_arg(cx, t, a)?;
            let id = me(cx, t)?;
            let n = l.lines[i];
            let s: String = pl(cx).field(id).map(|f| f.text().chars().skip(n.start).take(n.end - n.start).collect()).unwrap_or_default();
            Ok(s.into())
        }),
        ("TextField.getLineOffset", |cx, t, a| {
            let (l, i) = line_arg(cx, t, a)?;
            Ok((l.lines[i].start as i32).into())
        }),
        ("TextField.getLineLength", |cx, t, a| {
            let (l, i) = line_arg(cx, t, a)?;
            Ok(((l.lines[i].end - l.lines[i].start) as i32).into())
        }),
        ("TextField.getLineIndexOfChar", |cx, t, a| {
            let i = cx.int(a, 0, 0)?;
            let l = layout(cx, t)?;
            Ok(l.filter(|l| i >= 0 && (i as usize) < l.1).and_then(|l| l.0.char_line.get(i as usize).copied()).map_or(-1, |n| n as i32).into())
        }),
        ("TextField.getCharIndexAtPoint", |cx, t, a| Ok(char_at(cx, t, a)?.map_or(-1, |c| c.1 as i32).into())),
        ("TextField.getLineIndexAtPoint", |cx, t, a| {
            Ok(char_at(cx, t, a)?.and_then(|(l, i)| l.char_line.get(i).copied()).map_or(-1, |n| n as i32).into())
        }),
        ("TextField.getCharBoundaries", |cx, t, a| {
            let i = cx.int(a, 0, 0)?;
            let Some((l, len)) = layout(cx, t)? else {
                return Ok(Value::Null);
            };
            if i < 0 || i as usize >= len {
                return Ok(Value::Null);
            }
            let i = i as usize;
            let Some(n) = l.char_line.get(i).and_then(|n| l.lines.get(*n as usize)).copied() else {
                return Ok(Value::Null);
            };
            let x = l.char_x.get(i).copied().unwrap_or(0.0);
            let same = l.char_line.get(i + 1) == l.char_line.get(i);
            let e = if same { l.char_x.get(i + 1).copied().unwrap_or(x) } else { x.max(l.char_x.get(n.start).copied().unwrap_or(0.0) + n.width) };
            geom::rect(cx, px(x), px(n.top), px(e - x), px(n.height()))
        }),
        // Fonts.
        ("Font.fontName", |cx, t, _| Ok(font_of(cx, t).map_or(Value::Null, |f| f.name.trim_end_matches('\0').into()))),
        ("Font.fontType", |cx, t, _| Ok(if font_of(cx, t).is_some() { "embedded" } else { "device" }.into())),
        ("Font.fontStyle", |cx, t, _| {
            Ok(match font_of(cx, t).map(|f| (f.flags & 1 != 0, f.flags & 2 != 0)) {
                Some((true, true)) => "boldItalic",
                Some((true, false)) => "bold",
                Some((false, true)) => "italic",
                _ => "regular",
            }
            .into())
        }),
        ("Font.hasGlyphs", |cx, t, _| Ok(font_of(cx, t).is_some().into())),
        ("Font.enumerateFonts", |cx, _, _| {
            let font = cx.avm.native_class("Font");
            let mut l: Vec<_> = st(cx).symbols.iter().map(|(c, i)| (*i, *c)).collect();
            l.sort_by_key(|x| x.0);
            let mut out = Vec::new();
            for (_, c) in l {
                if cx.avm.is_subclass(c, font) {
                    out.push(cx.allocate(c)?);
                }
            }
            Ok(cx.avm.new_array(out))
        }),
        ("TextField.getImageReference", |_, _, _| Ok(Value::Null)),
        ("TextField.getFirstCharInParagraph", |cx, t, a| {
            let id = me(cx, t)?;
            let i = cx.int(a, 0, 0)?;
            let s: Vec<char> = pl(cx).field(id).map(|f| f.text().chars().collect()).unwrap_or_default();
            if i < 0 || i as usize > s.len() {
                return Ok((-1).into());
            }
            Ok((s[..i as usize].iter().rposition(|c| matches!(c, '\r' | '\n')).map_or(0, |p| p + 1) as i32).into())
        }),
        ("TextField.getParagraphLength", |cx, t, a| {
            let id = me(cx, t)?;
            let i = cx.int(a, 0, 0)?;
            let s: Vec<char> = pl(cx).field(id).map(|f| f.text().chars().collect()).unwrap_or_default();
            if i < 0 || i as usize > s.len() {
                return Ok((-1).into());
            }
            let nl = |c: &char| matches!(c, '\r' | '\n');
            let b = s[..i as usize].iter().rposition(nl).map_or(0, |p| p + 1);
            let e = s[i as usize..].iter().position(nl).map_or(s.len(), |p| p + i as usize + 1);
            Ok(((e - b) as i32).into())
        }),
        ("TextLine", |cx, t, _| {
            let _ = node_of(cx, t);
            U
        }),
    ],
    allocs: &[],
};
