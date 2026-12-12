//! `flint-census abc --game <id> [--method <text>]`: disassembles a game's
//! DoABC tags (classes, traits and method bodies), for reading AS3 code
//! while debugging the player. `--method` keeps only methods and classes
//! whose name contains the text. `--file` reads any SWF instead.

use std::fmt::Write;

use flint_swf::abc::{AbcFile, Multiname, Op, Trait, TraitKind, decode_ops, op_name, parse_abc};
use flint_swf::{StreamDecoder, Tag, parse_tag};

struct Names<'a> {
    a: &'a AbcFile<'a>,
}

impl Names<'_> {
    fn s(&self, i: u32) -> String {
        self.a.pool.strings.get(i as usize).map(|s| String::from_utf8_lossy(s.0).into_owned()).unwrap_or_else(|| "?".into())
    }
    fn ns(&self, i: u32) -> String {
        match self.a.pool.namespaces.get(i as usize) {
            Some(n) => {
                let s = self.s(n.name);
                match n.kind {
                    0x05 => format!("private({i})"),
                    0x18 | 0x1A => format!("protected({i})"),
                    0x17 => format!("internal({s})"),
                    _ => s,
                }
            }
            None => "?".into(),
        }
    }
    fn mn(&self, i: u32) -> String {
        if i == 0 {
            return "*".into();
        }
        match self.a.pool.multinames.get(i as usize) {
            None => "?".into(),
            Some(Multiname::Any) => "*".into(),
            Some(Multiname::QName { ns, name, attr }) => {
                let n = self.ns(*ns);
                let at = if *attr { "@" } else { "" };
                if n.is_empty() { format!("{at}{}", self.s(*name)) } else { format!("{n}::{at}{}", self.s(*name)) }
            }
            Some(Multiname::RtQName { name, .. }) => format!("<ns>::{}", self.s(*name)),
            Some(Multiname::RtQNameL { .. }) => "<ns>::<name>".into(),
            Some(Multiname::Multiname { name, ns_set, attr }) => {
                let n = self.a.pool.ns_sets.get(*ns_set as usize).map(|v| v.len()).unwrap_or(0);
                format!("{}{}{{{n}}}", if *attr { "@" } else { "" }, self.s(*name))
            }
            Some(Multiname::MultinameL { .. }) => "[name]".into(),
            Some(Multiname::TypeName { base, params }) => {
                format!("{}.<{}>", self.mn(*base), params.iter().map(|p| self.mn(*p)).collect::<Vec<_>>().join(","))
            }
        }
    }
    fn sig(&self, m: u32) -> String {
        let Some(i) = self.a.methods.get(m as usize) else { return "?".into() };
        let opt = i.params.len() - i.options.len().min(i.params.len());
        let ps: Vec<String> =
            i.params.iter().enumerate().map(|(k, p)| format!("{}{}", self.mn(*p), if k >= opt { "=?" } else { "" })).collect();
        format!("({}){}:{} #{m}", ps.join(", "), if i.flags & 4 != 0 { "..." } else { "" }, self.mn(i.return_type))
    }
}

fn traits(out: &mut String, n: &Names, owner: &str, list: &[Trait], filter: &str) {
    for t in list {
        let name = n.mn(t.name);
        match &t.kind {
            TraitKind::Slot { slot_id, type_name, value } | TraitKind::Const { slot_id, type_name, value } => {
                if filter.is_empty() || owner.contains(filter) {
                    let _ = writeln!(out, "  var {name}: {} slot {slot_id} {value:?}", n.mn(*type_name));
                }
            }
            TraitKind::Method { method, .. } => body(out, n, &format!("{owner}/{name}"), *method, filter),
            TraitKind::Getter { method, .. } => body(out, n, &format!("{owner}/get {name}"), *method, filter),
            TraitKind::Setter { method, .. } => body(out, n, &format!("{owner}/set {name}"), *method, filter),
            TraitKind::Class { class, .. } => {
                if filter.is_empty() || owner.contains(filter) {
                    let _ = writeln!(out, "  class {name} = class #{class}");
                }
            }
            TraitKind::Function { function, .. } => body(out, n, &format!("{owner}/fn {name}"), *function, filter),
        }
    }
}

fn body(out: &mut String, n: &Names, name: &str, m: u32, filter: &str) {
    if !filter.is_empty() && !name.contains(filter) {
        return;
    }
    let _ = writeln!(out, "method {name}{}", n.sig(m));
    let Some(b) = n.a.bodies.iter().find(|b| b.method == m) else {
        let _ = writeln!(out, "  (no body)");
        return;
    };
    let _ = writeln!(out, "  stack {} locals {} scope {}..{}", b.max_stack, b.locals, b.init_scope, b.max_scope);
    for e in &b.exceptions {
        let _ = writeln!(out, "  try {}..{} -> {} {} {}", e.from, e.to, e.target, n.mn(e.exc_type), n.mn(e.var_name));
    }
    let mut ops = decode_ops(b.code).peekable();
    while let Some(op) = ops.next() {
        let Ok((pos, op)) = op else {
            let _ = writeln!(out, "  bad op");
            break;
        };
        let next = match ops.peek() {
            Some(Ok((p, _))) => *p as i64,
            _ => b.code.len() as i64,
        };
        let arg = match &op {
            Op::PushString(i) | Op::DebugFile(i) | Op::Dxns(i) => format!("{:?}", n.s(*i)),
            Op::PushInt(i) => format!("{:?}", n.a.pool.ints.get(*i as usize)),
            Op::PushUint(i) => format!("{:?}", n.a.pool.uints.get(*i as usize)),
            Op::PushDouble(i) => format!("{:?}", n.a.pool.doubles.get(*i as usize)),
            Op::GetProperty(i)
            | Op::SetProperty(i)
            | Op::InitProperty(i)
            | Op::GetLex(i)
            | Op::FindPropStrict(i)
            | Op::FindProperty(i)
            | Op::Coerce(i)
            | Op::AsType(i)
            | Op::IsType(i)
            | Op::GetSuper(i)
            | Op::SetSuper(i)
            | Op::DeleteProperty(i)
            | Op::GetDescendants(i) => n.mn(*i),
            Op::CallProperty(i, c)
            | Op::CallPropVoid(i, c)
            | Op::CallPropLex(i, c)
            | Op::ConstructProp(i, c)
            | Op::CallSuper(i, c)
            | Op::CallSuperVoid(i, c) => format!("{} ({c})", n.mn(*i)),
            Op::Jump(o)
            | Op::IfTrue(o)
            | Op::IfFalse(o)
            | Op::IfEq(o)
            | Op::IfNe(o)
            | Op::IfLt(o)
            | Op::IfLe(o)
            | Op::IfGt(o)
            | Op::IfGe(o)
            | Op::IfNLt(o)
            | Op::IfNLe(o)
            | Op::IfNGt(o)
            | Op::IfNGe(o)
            | Op::IfStrictEq(o)
            | Op::IfStrictNe(o) => format!("-> {}", next + *o as i64),
            Op::LookupSwitch { default, cases } => format!(
                "default {} cases {:?}",
                pos as i64 + *default as i64,
                cases.iter().map(|c| pos as i64 + *c as i64).collect::<Vec<_>>()
            ),
            Op::Debug { .. } | Op::DebugLine(_) => continue,
            other => {
                let s = format!("{other:?}");
                s.split_once('(').map(|(_, a)| a.trim_end_matches(')').to_string()).unwrap_or_default()
            }
        };
        let _ = writeln!(out, "  {pos:5} {} {arg}", op_name(&op));
    }
    traits(out, n, &format!("{name}/activation"), &b.traits, "");
}

pub fn dump(bytes: &[u8], filter: &str) -> Result<String, String> {
    let mut d = StreamDecoder::new();
    d.push(bytes).map_err(|e| e.to_string())?;
    d.finish().map_err(|e| e.to_string())?;
    let v = d.header().ok_or("no header")?.version;
    let mut out = String::new();
    let mut frame = 1;
    while let Some(rec) = d.next_tag() {
        let Ok((tag, _)) = parse_tag(&rec, v) else { continue };
        match tag {
            Tag::ShowFrame => frame += 1,
            Tag::SymbolClass(list) if filter.is_empty() => {
                for (id, name) in list {
                    let _ = writeln!(out, "symbol {id} = {}", name.decode(v));
                }
            }
            Tag::DefineBinaryData { id, data } if filter.is_empty() => {
                let _ = writeln!(out, "binary {id}: {} bytes, starts {:02x?}", data.len(), &data[..data.len().min(16)]);
            }
            Tag::DoAbc { name, data, .. } => {
                let _ = writeln!(out, "## DoABC frame {frame} {:?}", name.decode(v));
                match parse_abc(data) {
                    Ok(a) => abc(&mut out, &a, filter),
                    Err(e) => {
                        let _ = writeln!(out, "bad ABC: {e}");
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn abc(out: &mut String, a: &AbcFile, filter: &str) {
    let n = Names { a };
    for (i, inst) in a.instances.iter().enumerate() {
        let name = n.mn(inst.name);
        if filter.is_empty() || name.contains(filter) {
            let ifs: Vec<String> = inst.interfaces.iter().map(|i| n.mn(*i)).collect();
            let _ = writeln!(out, "class #{i} {name} extends {} implements {ifs:?} flags {:#x}", n.mn(inst.super_name), inst.flags);
        }
        body(out, &n, &format!("{name}/constructor"), inst.init, filter);
        traits(out, &n, &name, &inst.traits, filter);
        body(out, &n, &format!("{name}/static init"), a.classes[i].init, filter);
        traits(out, &n, &format!("{name}/static"), &a.classes[i].traits, filter);
    }
    for (i, s) in a.scripts.iter().enumerate() {
        body(out, &n, &format!("script {i}"), s.init, filter);
        traits(out, &n, &format!("script {i}"), &s.traits, filter);
    }
}
