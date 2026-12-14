//! The parts of flash.utils that need no player: Dictionary, Proxy,
//! class lookup and reflection.

use std::rc::Rc;

use flint_swf::abc::{Trait, TraitKind};

use crate::natives::Pack;
use crate::object::{ClassId, NativeData, Prop, Ty};
use crate::value::Value;
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class flash.utils::Dictionary dynamic
 m toJSON:*
class flash.utils::Proxy proxy dynamic
 m getProperty:* setProperty:void callProperty:* hasProperty:Boolean deleteProperty:Boolean
 m getDescendants:* nextNameIndex:int nextName:String nextValue:* isAttribute:Boolean
fn flash.utils::getTimer:int flash.utils::getQualifiedClassName:String flash.utils::getQualifiedSuperclassName:String
fn flash.utils::getDefinitionByName:Object flash.utils::describeType:XML flash.utils::escapeMultiByte:String
fn flash.utils::unescapeMultiByte:String
fn flash.net::registerClassAlias:void flash.net::getClassByAlias:Class
",
    fns: &[
        ("Dictionary.toJSON", |_, _, _| Ok("Dictionary".into())),
        ("getTimer", |cx, _, _| Ok(Value::Int(cx.host.now_ms() as i32))),
        ("getQualifiedClassName", qualified),
        ("getQualifiedSuperclassName", qualified_super),
        ("getDefinitionByName", definition),
        ("describeType", describe),
        ("registerClassAlias", |cx, _, a| {
            let n = cx.string(a, 0, "")?;
            if let Some(c) = a.get(1).and_then(|v| cx.avm.as_class(v)) {
                cx.avm.aliases.retain(|x| x.0 != n && x.1 != c);
                cx.avm.aliases.push((n, c));
            }
            Ok(Value::Undefined)
        }),
        ("getClassByAlias", |cx, _, a| {
            let n = cx.string(a, 0, "")?;
            match cx.avm.aliases.iter().find(|x| x.0 == n).map(|x| x.1) {
                Some(c) => Ok(cx.avm.class(c).object.into()),
                None => Err(cx.ref_error(1014, &format!("Class {n} could not be found."))),
            }
        }),
    ],
    allocs: &[("Dictionary", |_, _| Ok(NativeData::Dict))],
};

/// The class a value is about: itself if it is a class object.
fn subject(cx: &Cx, v: &Value) -> ClassId {
    if let Some(c) = cx.avm.as_class(v) {
        return c;
    }
    if let Value::Number(n) = v {
        if *n == *n as i32 as f64 {
            return cx.avm.known.int;
        }
    }
    cx.avm.class_of(v)
}

fn qualified(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(match a.first() {
        None | Some(Value::Null) => "null".into(),
        Some(Value::Undefined) => "void".into(),
        Some(v) => cx.avm.class_name(subject(cx, v)).into(),
    })
}

fn qualified_super(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(match a.first() {
        None | Some(Value::Null | Value::Undefined) => Value::Null,
        Some(v) => match cx.avm.class(subject(cx, v)).super_class {
            Some(b) => cx.avm.class_name(b).into(),
            None => Value::Null,
        },
    })
}

/// The domain of the code that called the running native.
pub fn caller_domain(cx: &Cx) -> crate::domain::DomainId {
    cx.avm
        .frames
        .last()
        .map(|f| cx.avm.methods[f.method.0 as usize].abc.domain)
        .unwrap_or(cx.avm.current_domain)
}

fn definition(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let n = cx.string(a, 0, "")?;
    let d = caller_domain(cx);
    match cx.definition(d, &n.to_utf8())? {
        Some(v) => Ok(v),
        None => Err(cx.ref_error(1065, &format!("Variable {n} is not defined."))),
    }
}

fn esc(s: &str) -> String {
    crate::builtins::xml::escape_attr(&s.into())
}

struct Desc {
    out: String,
}

fn describe(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let v = a.first().cloned().unwrap_or_default();
    let is_class = cx.avm.as_class(&v).is_some();
    let c = subject(cx, &v);
    let name = if v.is_nullish() { "null".to_string() } else { cx.avm.class_name(c) };
    let mut d = Desc { out: String::new() };
    let def = cx.avm.class(c);
    let base = if is_class {
        "Class".to_string()
    } else {
        def.super_class.map(|b| cx.avm.class_name(b)).unwrap_or_default()
    };
    d.out.push_str(&format!(
        "<type name=\"{}\" base=\"{}\" isDynamic=\"{}\" isFinal=\"{}\" isStatic=\"{is_class}\">",
        esc(&name),
        esc(&base),
        is_class || !def.sealed,
        is_class || def.final_,
    ));
    if is_class {
        d.out.push_str("<extendsClass type=\"Class\"/><extendsClass type=\"Object\"/>");
        let meta = def.meta;
        d.members(cx, meta);
        d.out.push_str(&format!("<factory type=\"{}\">", esc(&name)));
    }
    let supers = cx.avm.class(c).supers.clone();
    for s in supers.iter().rev().skip(1) {
        d.out.push_str(&format!("<extendsClass type=\"{}\"/>", esc(&cx.avm.class_name(*s))));
    }
    for i in cx.avm.class(c).interfaces.clone() {
        d.out.push_str(&format!("<implementsInterface type=\"{}\"/>", esc(&cx.avm.class_name(i))));
    }
    d.members(cx, c);
    if is_class {
        d.out.push_str("</factory>");
    }
    d.out.push_str("</type>");
    cx.make("XML", &[d.out.into()])
}

impl Desc {
    /// Public members, with the metadata their traits carry.
    fn members(&mut self, cx: &mut Cx, c: ClassId) {
        let mut l: Vec<(String, Prop)> = Vec::new();
        for (n, p) in cx.avm.class(c).props.iter() {
            if let Some(p) = p.find(&[crate::names::PUBLIC]) {
                let n = cx.avm.names.str(*n).to_string();
                if !n.starts_with('$') {
                    l.push((n, p));
                }
            }
        }
        l.sort_by(|a, b| a.0.cmp(&b.0));
        for (n, p) in l {
            let meta = self.metadata(cx, c, &n);
            let n2 = esc(&n);
            match p {
                Prop::Slot(s) => {
                    let t = cx.avm.slot_type(c, s).unwrap_or(Ty::Any);
                    let t = esc(&cx.avm.ty_name(t));
                    let tag = if cx.avm.class(c).slots[s as usize].is_const { "constant" } else { "variable" };
                    self.out.push_str(&format!("<{tag} name=\"{n2}\" type=\"{t}\">{meta}</{tag}>"));
                }
                Prop::Accessor { get, set } => {
                    let access = match (get, set) {
                        (Some(_), Some(_)) => "readwrite",
                        (Some(_), None) => "readonly",
                        _ => "writeonly",
                    };
                    let e = get.or(set).map(|d| cx.avm.class(c).vtable[d as usize].clone());
                    let Some(e) = e else {
                        continue;
                    };
                    let t = match (get, e.func) {
                        (Some(_), _) => cx.avm.resolve_ty(&e.ret).unwrap_or(Ty::Any),
                        (None, crate::Func::Abc(m)) => {
                            let m = &cx.avm.methods[m.0 as usize];
                            let (abc, p) = (Rc::clone(&m.abc), m.abc.file.methods[m.idx as usize].params.first().copied());
                            cx.avm.type_of_mn(&abc, p.unwrap_or(0)).unwrap_or(Ty::Any)
                        }
                        _ => Ty::Any,
                    };
                    let t = esc(&cx.avm.ty_name(t));
                    let by = esc(&cx.avm.class_name(e.def));
                    self.out.push_str(&format!(
                        "<accessor name=\"{n2}\" access=\"{access}\" type=\"{t}\" declaredBy=\"{by}\">{meta}</accessor>"
                    ));
                }
                Prop::Method(m) => {
                    let e = cx.avm.class(c).vtable[m as usize].clone();
                    let t = cx.avm.resolve_ty(&e.ret).unwrap_or(Ty::Any);
                    let t = esc(&cx.avm.ty_name(t));
                    let by = esc(&cx.avm.class_name(e.def));
                    let mut params = String::new();
                    if let crate::Func::Abc(m) = e.func {
                        let m = &cx.avm.methods[m.0 as usize];
                        let (abc, idx) = (Rc::clone(&m.abc), m.idx as usize);
                        let info = &abc.file.methods[idx];
                        let need = info.params.len() - info.options.len().min(info.params.len());
                        for (i, p) in info.params.iter().enumerate() {
                            let t = cx.avm.type_of_mn(&abc, *p).unwrap_or(Ty::Any);
                            params.push_str(&format!(
                                "<parameter index=\"{}\" type=\"{}\" optional=\"{}\"/>",
                                i + 1,
                                esc(&cx.avm.ty_name(t)),
                                i >= need
                            ));
                        }
                    }
                    self.out.push_str(&format!(
                        "<method name=\"{n2}\" declaredBy=\"{by}\" returnType=\"{t}\">{params}{meta}</method>"
                    ));
                }
            }
        }
    }

    fn metadata(&self, cx: &Cx, c: ClassId, n: &str) -> String {
        let mut out = String::new();
        for s in cx.avm.class(c).supers.iter().rev() {
            let Some((abc, i)) = &cx.avm.class(*s).abc else {
                break;
            };
            let l: &[Trait] = if cx.avm.class(*s).meta_of.is_some() {
                &abc.file.classes[*i as usize].traits
            } else {
                &abc.file.instances[*i as usize].traits
            };
            let Some(t) = l.iter().find(|t| {
                abc.mns[t.name as usize].atom().is_some_and(|a| cx.avm.names.str(a).eq_str(n))
                    && !matches!(t.kind, TraitKind::Class { .. })
            }) else {
                continue;
            };
            let str = |i: u32| abc.strings.get(i as usize).map(|a| cx.avm.names.str(*a).to_string()).unwrap_or_default();
            for m in &t.metadata {
                let Some(m) = abc.file.metadata.get(*m as usize) else {
                    continue;
                };
                out.push_str(&format!("<metadata name=\"{}\">", esc(&str(m.name))));
                for (k, v) in &m.items {
                    out.push_str(&format!("<arg key=\"{}\" value=\"{}\"/>", esc(&str(*k)), esc(&str(*v))));
                }
                out.push_str("</metadata>");
            }
            break;
        }
        out
    }
}
