//! `flint-census actions --game <id>`: prints every AVM1 action block of a
//! game as a flat listing, for reading game scripts while debugging the
//! player. Blocks are headed by where they live (frame, sprite, clip event,
//! button condition, init action); function bodies are indented.

use flint_swf::avm1::CatchVar;
use flint_swf::{Action, PushValue, StreamDecoder, Tag, TagRecord, decode_actions, parse_tag, tag_records};
use std::fmt::Write;

pub fn dump(bytes: &[u8]) -> Result<String, String> {
    let mut d = StreamDecoder::new();
    d.push(bytes).map_err(|e| e.to_string())?;
    d.finish().map_err(|e| e.to_string())?;
    let v = d.header().ok_or("no header")?.version;
    let mut records = Vec::new();
    while let Some(t) = d.next_tag() {
        records.push(t);
    }
    let mut out = String::new();
    walk(&mut out, &records, v, "root");
    Ok(out)
}

fn walk(out: &mut String, records: &[TagRecord], v: u8, owner: &str) {
    let mut frame = 1;
    for rec in records {
        let Ok((tag, _)) = parse_tag(rec, v) else { continue };
        match tag {
            Tag::ShowFrame => frame += 1,
            Tag::FrameLabel { name, .. } => {
                let _ = writeln!(out, "## {owner} frame {frame} label {:?}", name.decode(v));
            }
            Tag::DoAction(a) => block(out, &format!("{owner} frame {frame} DoAction"), a, v),
            Tag::DoInitAction { sprite_id, actions } => {
                block(out, &format!("InitAction sprite {sprite_id}"), actions, v)
            }
            Tag::DefineSprite { id, tags, .. } => {
                let inner: Vec<_> = tag_records(tags, 0).filter_map(Result::ok).collect();
                walk(out, &inner, v, &format!("sprite {id}"));
            }
            Tag::ExportAssets(list) => {
                for (id, name) in list {
                    let _ = writeln!(out, "## export {id} as {:?}", name.decode(v));
                }
            }
            Tag::RemoveObject { depth, .. } => {
                let _ = writeln!(out, "## {owner} frame {frame} remove depth {depth}");
            }
            Tag::PlaceObject(p) => {
                let name = p.name.map(|n| n.decode(v).into_owned()).unwrap_or_default();
                let _ = writeln!(out, "## {owner} frame {frame} place depth {} {:?} name {name:?}", p.depth, p.action);
                if let Some(list) = &p.clip_actions {
                    let name = p.name.map(|n| n.decode(v).into_owned()).unwrap_or_default();
                    for c in list {
                        let what = format!(
                            "{owner} frame {frame} depth {} {:?} name {name:?} onClipEvent {:#x}",
                            p.depth, p.action, c.events
                        );
                        block(out, &what, c.actions, v);
                    }
                }
            }
            Tag::DefineButton(b) => {
                for a in &b.actions {
                    block(out, &format!("button {} cond {:#x}", b.id, a.conditions), a.actions, v);
                }
            }
            _ => {}
        }
    }
}

fn block(out: &mut String, what: &str, data: &[u8], v: u8) {
    let _ = writeln!(out, "## {what}");
    let mut pool = Vec::new();
    list(out, data, v, 1, &mut pool);
}

fn list(out: &mut String, data: &[u8], v: u8, indent: usize, pool: &mut Vec<String>) {
    let pad = "  ".repeat(indent);
    for item in decode_actions(data, v) {
        let (pos, a) = match item {
            Ok(x) => x,
            Err(e) => {
                let _ = writeln!(out, "{pad}!! {e}");
                return;
            }
        };
        let s = |x: &flint_swf::SwfStr| format!("{:?}", x.decode(v));
        let text = match &a {
            Action::ConstantPool(p) => {
                *pool = p.iter().map(|x| x.decode(v).into_owned()).collect();
                format!("ConstantPool ({} entries)", p.len())
            }
            Action::Push(vals) => {
                let parts: Vec<String> = vals
                    .iter()
                    .map(|p| match p {
                        PushValue::Str(x) => s(x),
                        PushValue::F32(f) => format!("{f}"),
                        PushValue::F64(f) => format!("{f}"),
                        PushValue::I32(i) => format!("{i}"),
                        PushValue::Null => "null".into(),
                        PushValue::Undefined => "undefined".into(),
                        PushValue::Bool(b) => format!("{b}"),
                        PushValue::Register(r) => format!("r{r}"),
                        PushValue::Constant(c) => {
                            format!("{:?}", pool.get(*c as usize).map(String::as_str).unwrap_or("?"))
                        }
                    })
                    .collect();
                format!("Push {}", parts.join(", "))
            }
            Action::DefineFunction { name, params, body } => {
                let ps: Vec<_> = params.iter().map(|p| p.decode(v).into_owned()).collect();
                let _ = writeln!(out, "{pad}{pos:5} function {}({})", s(name), ps.join(", "));
                let mut inner = pool.clone();
                list(out, body, v, indent + 1, &mut inner);
                continue;
            }
            Action::DefineFunction2 { name, params, register_count, flags, body } => {
                let ps: Vec<_> = params.iter().map(|(r, p)| format!("r{r}:{}", p.decode(v))).collect();
                let _ = writeln!(
                    out,
                    "{pad}{pos:5} function2 {}({}) regs {register_count} flags {flags:#x}",
                    s(name),
                    ps.join(", ")
                );
                let mut inner = pool.clone();
                list(out, body, v, indent + 1, &mut inner);
                continue;
            }
            Action::With { body } => {
                let _ = writeln!(out, "{pad}{pos:5} with");
                list(out, body, v, indent + 1, pool);
                continue;
            }
            Action::Try { catch_var, try_body, catch_body, finally_body } => {
                let _ = writeln!(out, "{pad}{pos:5} try");
                list(out, try_body, v, indent + 1, pool);
                if let Some(c) = catch_body {
                    let name = match catch_var {
                        CatchVar::Name(n) => s(n),
                        CatchVar::Register(r) => format!("r{r}"),
                    };
                    let _ = writeln!(out, "{pad}      catch {name}");
                    list(out, c, v, indent + 1, pool);
                }
                if let Some(f) = finally_body {
                    let _ = writeln!(out, "{pad}      finally");
                    list(out, f, v, indent + 1, pool);
                }
                continue;
            }
            Action::GetUrl { url, target } => format!("GetUrl {} {}", s(url), s(target)),
            Action::SetTarget(t) => format!("SetTarget {}", s(t)),
            Action::GotoLabel(l) => format!("GotoLabel {}", s(l)),
            Action::Jump(o) | Action::If(o) => {
                let len = 5usize; // code + u16 length + i16 offset
                format!("{} -> {}", flint_swf::action_name(&a), pos as isize + len as isize + *o as isize)
            }
            other => format!("{other:?}"),
        };
        let _ = writeln!(out, "{pad}{pos:5} {text}");
    }
}
