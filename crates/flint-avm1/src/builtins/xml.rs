//! XML and XMLNode: the tree, the parser (with ignoreWhite), toString,
//! and load / send / sendAndLoad through the host's fetch.

use flint_heap::ObjRef;

use crate::builtins::load_vars::{self, start_load};
use crate::builtins::{arg, global, opt_str};
use crate::object::{Kind, Native};
use crate::value::{Value, f64_to_string};
use crate::{Avm1, Avm1Host, Res};

pub const ELEMENT: u8 = 1;
pub const TEXT: u8 = 3;

/// An XML node: an element (type 1; the document is an element without
/// a name) or a text node (type 3).
pub struct XmlNode {
    pub node_type: u8,
    pub name: Option<String>,
    pub value: Option<String>,
    /// The `attributes` object (created with the node).
    pub attributes: Option<ObjRef>,
    pub parent: Option<ObjRef>,
    pub children: Vec<ObjRef>,
}

impl Default for XmlNode {
    fn default() -> Self {
        XmlNode { node_type: ELEMENT, name: None, value: None, attributes: None, parent: None, children: Vec::new() }
    }
}

impl XmlNode {
    pub fn trace(&self, out: &mut Vec<ObjRef>) {
        out.extend(self.parent);
        out.extend(self.attributes);
        out.extend(self.children.iter().copied());
    }
}

fn node(avm: &Avm1, o: ObjRef) -> Option<&XmlNode> {
    match &avm.heap.get(o).kind {
        Kind::Native(n) => match &**n {
            Native::Xml(x) => Some(x),
            _ => None,
        },
        _ => None,
    }
}

fn node_mut(avm: &mut Avm1, o: ObjRef) -> Option<&mut XmlNode> {
    match &mut avm.heap.get_mut(o).kind {
        Kind::Native(n) => match &mut **n {
            Native::Xml(x) => Some(x),
            _ => None,
        },
        _ => None,
    }
}

fn this_node(this: &Value, avm: &Avm1) -> Option<ObjRef> {
    let o = this.as_object()?;
    node(avm, o).map(|_| o)
}

/// A new node object with XMLNode's prototype.
pub fn new_node(avm: &mut Avm1, node_type: u8, name: Option<String>, value: Option<String>) -> ObjRef {
    let attrs = avm.new_object();
    let p = avm.protos.xml_node;
    avm.alloc(
        Some(p),
        Kind::Native(Box::new(Native::Xml(XmlNode { node_type, name, value, attributes: Some(attrs), parent: None, children: Vec::new() }))),
    )
}

fn detach(avm: &mut Avm1, child: ObjRef) {
    let Some(parent) = node(avm, child).and_then(|n| n.parent) else {
        return;
    };
    if let Some(p) = node_mut(avm, parent) {
        p.children.retain(|c| *c != child);
    }
    if let Some(c) = node_mut(avm, child) {
        c.parent = None;
    }
}

/// Whether `a` is `b` or one of its ancestors (no cycles allowed).
fn is_ancestor(avm: &Avm1, a: ObjRef, b: ObjRef) -> bool {
    let mut cur = Some(b);
    for _ in 0..100_000 {
        let Some(c) = cur else {
            return false;
        };
        if c == a {
            return true;
        }
        cur = node(avm, c).and_then(|n| n.parent);
    }
    true
}

fn insert_child(avm: &mut Avm1, parent: ObjRef, child: ObjRef, before: Option<ObjRef>) {
    if is_ancestor(avm, child, parent) {
        return;
    }
    detach(avm, child);
    let Some(p) = node_mut(avm, parent) else {
        return;
    };
    let at = before.and_then(|b| p.children.iter().position(|c| *c == b)).unwrap_or(p.children.len());
    p.children.insert(at, child);
    if let Some(c) = node_mut(avm, child) {
        c.parent = Some(parent);
    }
}

// ---- text ----

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[..rest.len().min(12)].find(';');
        let ent = end.map(|e| &rest[1..e]);
        let rep = match ent {
            Some("lt") => Some('<'),
            Some("gt") => Some('>'),
            Some("amp") => Some('&'),
            Some("quot") => Some('"'),
            Some("apos") => Some('\''),
            Some("nbsp") => Some('\u{a0}'),
            Some(e) if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            Some(e) if e.starts_with('#') => e[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match (rep, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A primitive attribute value as text (no script runs).
fn plain_string(v: &Value) -> String {
    match v {
        Value::Undefined => "undefined".into(),
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => f64_to_string(*n),
        Value::String(s) => s.to_string(),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// The node as XML text. Iterative, so deep trees can't overflow.
pub fn node_to_string(avm: &Avm1, root: ObjRef) -> String {
    let mut out = String::new();
    // (node, closing): closing entries write the end tag.
    let mut stack: Vec<(ObjRef, bool)> = vec![(root, false)];
    let mut first = true;
    while let Some((o, closing)) = stack.pop() {
        let Some(n) = node(avm, o) else {
            continue;
        };
        if closing {
            if let Some(name) = &n.name {
                out.push_str("</");
                out.push_str(name);
                out.push('>');
            }
            continue;
        }
        let is_doc = first && n.name.is_none() && n.node_type == ELEMENT;
        first = false;
        if is_doc {
            for k in ["xmlDecl", "docTypeDecl"] {
                let a = avm.atoms.lookup(k);
                if let Some(Value::String(s)) = a.and_then(|a| avm.heap.get(o).props.get(&avm.shapes, &avm.atoms, a, false)).map(|p| p.value.clone()) {
                    out.push_str(&s);
                }
            }
        }
        if n.node_type == TEXT {
            escape(n.value.as_deref().unwrap_or(""), &mut out);
            continue;
        }
        if let Some(name) = &n.name {
            out.push('<');
            out.push_str(name);
            if let Some(attrs) = n.attributes {
                let ao = avm.heap.get(attrs);
                for (k, i) in ao.props.entries(&avm.shapes) {
                    if let Some(p) = ao.props.slot(i) {
                        if p.flags & crate::object::DONT_ENUM != 0 {
                            continue;
                        }
                        out.push(' ');
                        out.push_str(avm.atoms.str(k));
                        out.push_str("=\"");
                        escape(&plain_string(&p.value), &mut out);
                        out.push('"');
                    }
                }
            }
            if n.children.is_empty() {
                out.push_str(" />");
                continue;
            }
            out.push('>');
            stack.push((o, true));
        }
        for c in n.children.iter().rev() {
            stack.push((*c, false));
        }
    }
    out
}

// ---- parsing ----

/// Parses `src` into `doc`'s children, replacing them. Returns Flash's
/// status code (0 when well formed) and the XML and DOCTYPE declarations.
fn parse_into(avm: &mut Avm1, doc: ObjRef, src: &str, ignore_white: bool) -> (i32, String, String) {
    if let Some(n) = node_mut(avm, doc) {
        let old = std::mem::take(&mut n.children);
        for c in old {
            if let Some(cn) = node_mut(avm, c) {
                cn.parent = None;
            }
        }
    }
    let mut status = 0;
    let (mut xml_decl, mut doctype) = (String::new(), String::new());
    let mut open: Vec<ObjRef> = vec![doc];
    let mut rest = src;
    let add = |avm: &mut Avm1, open: &[ObjRef], child: ObjRef| {
        let parent = *open.last().unwrap_or(&doc);
        insert_child(avm, parent, child, None);
    };
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("<!--") {
            match r.find("-->") {
                Some(e) => rest = &r[e + 3..],
                None => {
                    status = -5;
                    break;
                }
            }
        } else if let Some(r) = rest.strip_prefix("<![CDATA[") {
            match r.find("]]>") {
                Some(e) => {
                    let t = new_node(avm, TEXT, None, Some(r[..e].to_string()));
                    add(avm, &open, t);
                    rest = &r[e + 3..];
                }
                None => {
                    status = -2;
                    break;
                }
            }
        } else if rest.starts_with("<?") {
            match rest.find("?>") {
                Some(e) => {
                    xml_decl.push_str(&rest[..e + 2]);
                    rest = &rest[e + 2..];
                }
                None => {
                    status = -3;
                    break;
                }
            }
        } else if rest.starts_with("<!") {
            match rest.find('>') {
                Some(e) => {
                    doctype.push_str(&rest[..e + 1]);
                    rest = &rest[e + 1..];
                }
                None => {
                    status = -4;
                    break;
                }
            }
        } else if let Some(r) = rest.strip_prefix("</") {
            let Some(e) = r.find('>') else {
                status = -6;
                break;
            };
            let name = r[..e].trim();
            let top = *open.last().unwrap_or(&doc);
            let matches = open.len() > 1 && node(avm, top).and_then(|n| n.name.as_deref()) == Some(name);
            if matches {
                open.pop();
            } else {
                status = -10;
                break;
            }
            rest = &r[e + 1..];
        } else if let Some(r) = rest.strip_prefix('<') {
            // An element: name, attributes, then > or />.
            let name_end = r.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(r.len());
            let name = &r[..name_end];
            if name.is_empty() {
                status = -6;
                break;
            }
            let el = new_node(avm, ELEMENT, Some(name.to_string()), None);
            let attrs = node(avm, el).and_then(|n| n.attributes);
            let mut a = &r[name_end..];
            let mut closed = false;
            let mut ok = false;
            loop {
                a = a.trim_start();
                if let Some(x) = a.strip_prefix("/>") {
                    a = x;
                    closed = true;
                    ok = true;
                    break;
                }
                if let Some(x) = a.strip_prefix('>') {
                    a = x;
                    ok = true;
                    break;
                }
                let Some(eq) = a.find('=') else {
                    status = -8;
                    break;
                };
                let key = a[..eq].trim().to_string();
                let v = a[eq + 1..].trim_start();
                let Some(q) = v.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                    status = -8;
                    break;
                };
                let Some(end) = v[1..].find(q) else {
                    status = -8;
                    break;
                };
                if let Some(ao) = attrs {
                    if !key.is_empty() && avm.get_own(ao, &key).is_none() {
                        avm.define(ao, &key, Value::from(unescape(&v[1..1 + end])), 0);
                    }
                }
                a = &v[1 + end + 1..];
            }
            if !ok {
                if status == 0 {
                    status = -6;
                }
                break;
            }
            add(avm, &open, el);
            if !closed {
                open.push(el);
            }
            rest = a;
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let text = &rest[..end];
            rest = &rest[end..];
            if ignore_white && text.chars().all(|c| c.is_whitespace()) {
                continue;
            }
            let t = new_node(avm, TEXT, None, Some(unescape(text)));
            add(avm, &open, t);
        }
    }
    if status == 0 && open.len() > 1 {
        status = -9;
    }
    (status, xml_decl, doctype)
}

/// Parses into an XML document object: sets status, xmlDecl, docTypeDecl.
fn parse_xml_on(avm: &mut Avm1, h: &mut dyn Avm1Host, doc: ObjRef, src: &str) -> Res<()> {
    let iw = avm.get_str(h, doc, "ignoreWhite")?.as_bool(avm.version);
    let (status, decl, doctype) = parse_into(avm, doc, src, iw);
    avm.set_str(h, doc, "status", Value::Number(status as f64))?;
    let v = |s: String| if s.is_empty() { Value::Undefined } else { Value::from(s) };
    avm.set_str(h, doc, "xmlDecl", v(decl))?;
    avm.set_str(h, doc, "docTypeDecl", v(doctype))?;
    Ok(())
}

/// A new XML document parsed from `src` (SharedObject XML values).
pub fn parse_document(avm: &mut Avm1, src: &str) -> Value {
    let p = avm.protos.xml;
    let doc = avm.alloc(Some(p), Kind::Native(Box::new(Native::Xml(XmlNode::default()))));
    let attrs = avm.new_object();
    if let Some(n) = node_mut(avm, doc) {
        n.attributes = Some(attrs);
    }
    parse_into(avm, doc, src, false);
    Value::Object(doc)
}

// ---- XMLNode ----

fn node_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let t = avm.to_number(h, &arg(args, 0))?;
    let v = opt_str(avm, h, args, 1)?;
    if let Value::Object(o) = this {
        let attrs = avm.new_object();
        let ty = if t == TEXT as f64 { TEXT } else { ELEMENT };
        let (name, value) = if ty == TEXT { (None, v) } else { (v, None) };
        avm.heap.get_mut(o).kind =
            Kind::Native(Box::new(Native::Xml(XmlNode { node_type: ty, name, value, attributes: Some(attrs), parent: None, children: Vec::new() })));
    }
    Ok(this)
}

fn rel(avm: &mut Avm1, this: &Value, f: fn(&Avm1, &XmlNode) -> Option<ObjRef>) -> Value {
    let Some(o) = this_node(this, avm) else {
        return Value::Undefined;
    };
    let n = node(avm, o).expect("xml node");
    match f(avm, n) {
        Some(r) => Value::Object(r),
        None => Value::Null,
    }
}

fn sibling(avm: &Avm1, n: &XmlNode, me: ObjRef, d: isize) -> Option<ObjRef> {
    let p = node(avm, n.parent?)?;
    let i = p.children.iter().position(|c| *c == me)? as isize + d;
    (i >= 0).then(|| p.children.get(i as usize).copied()).flatten()
}

fn first_child(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(rel(avm, &this, |_, n| n.children.first().copied()))
}

fn last_child(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(rel(avm, &this, |_, n| n.children.last().copied()))
}

fn parent_node(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(rel(avm, &this, |_, n| n.parent))
}

fn next_sibling(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    let r = sibling(avm, node(avm, o).expect("xml node"), o, 1);
    Ok(r.map(Value::Object).unwrap_or(Value::Null))
}

fn previous_sibling(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    let r = sibling(avm, node(avm, o).expect("xml node"), o, -1);
    Ok(r.map(Value::Object).unwrap_or(Value::Null))
}

fn child_nodes(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    let kids: Vec<Value> = node(avm, o).map(|n| n.children.iter().map(|c| Value::Object(*c)).collect()).unwrap_or_default();
    Ok(Value::Object(avm.new_array(kids)))
}

fn attributes(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    Ok(node(avm, o).and_then(|n| n.attributes).map(Value::Object).unwrap_or(Value::Undefined))
}

fn node_name(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    Ok(node(avm, o).and_then(|n| n.name.clone()).map(Value::from).unwrap_or(Value::Null))
}

fn set_node_name(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let v = opt_str(avm, h, args, 0)?;
    if let Some(n) = this_node(&this, avm).and_then(|o| node_mut(avm, o)) {
        if n.node_type == ELEMENT {
            n.name = v;
        }
    }
    Ok(Value::Undefined)
}

fn local_name(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    Ok(node(avm, o)
        .and_then(|n| n.name.clone())
        .map(|s| Value::from(s.rsplit(':').next().unwrap_or("").to_string()))
        .unwrap_or(Value::Null))
}

fn prefix(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    Ok(node(avm, o)
        .and_then(|n| n.name.clone())
        .map(|s| Value::from(s.split_once(':').map(|(p, _)| p.to_string()).unwrap_or_default()))
        .unwrap_or(Value::Null))
}

fn node_value(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    Ok(node(avm, o).and_then(|n| n.value.clone()).map(Value::from).unwrap_or(Value::Null))
}

fn set_node_value(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let v = opt_str(avm, h, args, 0)?;
    if let Some(n) = this_node(&this, avm).and_then(|o| node_mut(avm, o)) {
        if n.node_type == TEXT {
            n.value = v;
        }
    }
    Ok(Value::Undefined)
}

fn node_type(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    Ok(Value::Number(node(avm, o).map(|n| n.node_type as f64).unwrap_or(1.0)))
}

fn append_child(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    if let (Some(p), Some(c)) = (this_node(&this, avm), this_node(&arg(args, 0), avm)) {
        insert_child(avm, p, c, None);
    }
    Ok(Value::Undefined)
}

fn insert_before(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    if let (Some(p), Some(c)) = (this_node(&this, avm), this_node(&arg(args, 0), avm)) {
        let before = this_node(&arg(args, 1), avm);
        insert_child(avm, p, c, before);
    }
    Ok(Value::Undefined)
}

fn remove_node(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    if let Some(o) = this_node(&this, avm) {
        detach(avm, o);
    }
    Ok(Value::Undefined)
}

fn has_child_nodes(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    Ok(Value::Bool(node(avm, o).is_some_and(|n| !n.children.is_empty())))
}

fn clone_one(avm: &mut Avm1, o: ObjRef) -> ObjRef {
    let (ty, name, value, attrs) = {
        let n = node(avm, o).expect("xml node");
        (n.node_type, n.name.clone(), n.value.clone(), n.attributes)
    };
    let c = new_node(avm, ty, name, value);
    if let (Some(src), Some(dst)) = (attrs, node(avm, c).and_then(|n| n.attributes)) {
        let pairs: Vec<(String, Value)> = {
            let ao = avm.heap.get(src);
            ao.props.entries(&avm.shapes).filter_map(|(k, i)| ao.props.slot(i).map(|p| (avm.atoms.str(k).to_string(), p.value.clone()))).collect()
        };
        for (k, v) in pairs {
            avm.define(dst, &k, v, 0);
        }
    }
    c
}

fn clone_node(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(o) = this_node(&this, avm) else {
        return Ok(Value::Undefined);
    };
    let deep = arg(args, 0).as_bool(avm.version);
    let root = clone_one(avm, o);
    if deep {
        let mut work = vec![(o, root)];
        while let Some((src, dst)) = work.pop() {
            let kids = node(avm, src).map(|n| n.children.clone()).unwrap_or_default();
            for k in kids {
                let c = clone_one(avm, k);
                insert_child(avm, dst, c, None);
                work.push((k, c));
            }
        }
    }
    let _ = h;
    Ok(Value::Object(root))
}

fn to_string(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    match this_node(&this, avm) {
        Some(o) => Ok(Value::from(node_to_string(avm, o))),
        None => Ok(Value::str("[object Object]")),
    }
}

// ---- XML ----

fn xml_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(this);
    };
    let attrs = avm.new_object();
    avm.heap.get_mut(o).kind = Kind::Native(Box::new(Native::Xml(XmlNode { attributes: Some(attrs), ..XmlNode::default() })));
    if let Some(src) = opt_str(avm, h, args, 0)? {
        parse_xml_on(avm, h, o, &src)?;
    }
    Ok(this)
}

fn create_element(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let name = opt_str(avm, h, args, 0)?;
    Ok(Value::Object(new_node(avm, ELEMENT, name, None)))
}

fn create_text_node(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let v = opt_str(avm, h, args, 0)?;
    Ok(Value::Object(new_node(avm, TEXT, None, v)))
}

fn parse_xml(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    if let Some(o) = this_node(&this, avm) {
        let src = avm.to_string(h, &arg(args, 0))?;
        parse_xml_on(avm, h, o, &src)?;
    }
    Ok(Value::Undefined)
}

/// The default onData: parse, mark loaded, then onLoad(success).
fn on_data(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Undefined);
    };
    let ok = match arg(args, 0) {
        Value::Undefined => false,
        v => {
            let src = avm.to_string(h, &v)?;
            parse_xml_on(avm, h, o, &src)?;
            true
        }
    };
    avm.define(o, "loaded", Value::Bool(ok), crate::object::DONT_ENUM);
    avm.call_method(h, &this, "onLoad", &[Value::Bool(ok)])?;
    Ok(Value::Undefined)
}

fn load(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(url) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Bool(false));
    };
    start_load(avm, h, &this, &url, "GET", None)?;
    Ok(Value::Bool(true))
}

fn send_and_load(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(url) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Bool(false));
    };
    let Value::Object(target) = arg(args, 1) else {
        return Ok(Value::Bool(false));
    };
    let body = match this_node(&this, avm) {
        Some(o) => node_to_string(avm, o),
        None => avm.to_string(h, &this)?.to_string(),
    };
    let method = opt_str(avm, h, args, 2)?.unwrap_or_else(|| "POST".into());
    start_load(avm, h, &Value::Object(target), &url, &method, Some(body))?;
    Ok(Value::Bool(true))
}

fn send(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(url) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Bool(false));
    };
    let target = opt_str(avm, h, args, 1)?.unwrap_or_else(|| "_self".into());
    let _ = this;
    h.navigate(&url, &target);
    Ok(Value::Bool(true))
}

pub fn init(avm: &mut Avm1) {
    let np = avm.protos.xml_node;
    let nc = avm.new_class(node_construct, Some(node_construct), np);
    avm.define_accessor(np, "firstChild", first_child, None);
    avm.define_accessor(np, "lastChild", last_child, None);
    avm.define_accessor(np, "parentNode", parent_node, None);
    avm.define_accessor(np, "nextSibling", next_sibling, None);
    avm.define_accessor(np, "previousSibling", previous_sibling, None);
    avm.define_accessor(np, "childNodes", child_nodes, None);
    avm.define_accessor(np, "attributes", attributes, None);
    avm.define_accessor(np, "nodeName", node_name, Some(set_node_name));
    avm.define_accessor(np, "nodeValue", node_value, Some(set_node_value));
    avm.define_accessor(np, "nodeType", node_type, None);
    avm.define_accessor(np, "localName", local_name, None);
    avm.define_accessor(np, "prefix", prefix, None);
    avm.define_fn(np, "appendChild", append_child);
    avm.define_fn(np, "insertBefore", insert_before);
    avm.define_fn(np, "removeNode", remove_node);
    avm.define_fn(np, "hasChildNodes", has_child_nodes);
    avm.define_fn(np, "cloneNode", clone_node);
    avm.define_fn(np, "toString", to_string);
    global(avm, "XMLNode", Value::Object(nc));

    let p = avm.protos.xml;
    let c = avm.new_class(xml_construct, Some(xml_construct), p);
    avm.define_fn(p, "createElement", create_element);
    avm.define_fn(p, "createTextNode", create_text_node);
    avm.define_fn(p, "parseXML", parse_xml);
    avm.define_fn(p, "load", load);
    avm.define_fn(p, "sendAndLoad", send_and_load);
    avm.define_fn(p, "send", send);
    avm.define_fn(p, "onData", on_data);
    avm.define_fn(p, "onLoad", crate::builtins::undef);
    avm.define_fn(p, "addRequestHeader", crate::builtins::undef);
    avm.define_fn(p, "getBytesLoaded", load_vars::get_bytes_loaded);
    avm.define_fn(p, "getBytesTotal", load_vars::get_bytes_total);
    avm.define(p, "contentType", Value::str("application/x-www-form-urlencoded"), crate::object::DONT_ENUM);
    avm.define(p, "ignoreWhite", Value::Bool(false), crate::object::DONT_ENUM);
    avm.define(p, "loaded", Value::Undefined, crate::object::DONT_ENUM);
    avm.define(p, "status", Value::Number(0.0), crate::object::DONT_ENUM);
    global(avm, "XML", Value::Object(c));
}
