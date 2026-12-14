//! E4X: XML, XMLList, QName and Namespace.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use flint_heap::ObjRef;

use crate::Avm2;
use crate::names::{NsId, NsKind, PUBLIC};
use crate::natives::Pack;
use crate::object::NativeData;
use crate::props::{PKey, Pn};
use crate::strs::AvmStr;
use crate::value::Value;
use crate::{Cx, Res};

#[derive(Debug, Clone, PartialEq)]
pub struct Name {
    pub uri: AvmStr,
    pub local: AvmStr,
    pub prefix: AvmStr,
}

impl Name {
    fn local(s: &AvmStr) -> Name {
        Name { uri: "".into(), local: s.clone(), prefix: "".into() }
    }
    fn text(&self) -> String {
        if self.prefix.is_empty() { self.local.to_string() } else { format!("{}:{}", self.prefix, self.local) }
    }
}

#[derive(Debug, Clone)]
pub enum Kind {
    Element { attrs: Vec<Node>, children: Vec<Node>, nss: Vec<(AvmStr, AvmStr)> },
    Text(AvmStr),
    Cdata(AvmStr),
    Comment(AvmStr),
    Pi(AvmStr),
    Attr(AvmStr),
}

#[derive(Debug)]
pub struct NodeData {
    parent: RefCell<Weak<NodeData>>,
    name: RefCell<Name>,
    kind: RefCell<Kind>,
}

pub type Node = Rc<NodeData>;

#[derive(Debug, Clone, Default)]
pub struct List {
    pub nodes: Vec<Node>,
    /// Where an assignment to an empty list goes: the parent, and the
    /// element or attribute to make.
    target: Option<(Node, Name, bool)>,
}

#[derive(Debug, Clone)]
pub struct NsData {
    pub uri: AvmStr,
    pub prefix: Option<AvmStr>,
    pub id: Option<NsId>,
}

#[derive(Debug, Clone)]
pub struct QNameData {
    pub uri: Option<AvmStr>,
    pub local: Option<AvmStr>,
}

pub const PACK: Pack = Pack {
    decls: "
class Namespace final
 g uri:String prefix:*
 m toString:String valueOf:String
class QName final
 g uri:* localName:String
 m toString:String valueOf:*
class XML dynamic
 sv ignoreComments:Boolean=true ignoreProcessingInstructions:Boolean=true ignoreWhitespace:Boolean=true
 sv prettyPrinting:Boolean=true prettyIndent:int=2
 sm settings:Object setSettings:void defaultSettings:Object
 m addNamespace:XML appendChild:XML attribute:XMLList attributes:XMLList child:XMLList childIndex:int children:XMLList
 m comments:XMLList contains:Boolean copy:XML descendants:XMLList elements:XMLList hasComplexContent:Boolean
 m hasSimpleContent:Boolean inScopeNamespaces:Array insertChildAfter:* insertChildBefore:* length:int localName:Object
 m name:Object namespace:* namespaceDeclarations:Array nodeKind:String normalize:XML parent:* prependChild:XML
 m processingInstructions:XMLList removeNamespace:XML replace:XML setChildren:XML setLocalName:void setName:void
 m setNamespace:void text:XMLList toString:String toXMLString:String valueOf:XML notification:Function
 m setNotification:* hasOwnProperty:Boolean propertyIsEnumerable:Boolean toJSON:*
class XMLList dynamic
 m addNamespace:XML appendChild:XML attribute:XMLList attributes:XMLList child:XMLList childIndex:int children:XMLList
 m comments:XMLList contains:Boolean copy:XMLList descendants:XMLList elements:XMLList hasComplexContent:Boolean
 m hasSimpleContent:Boolean inScopeNamespaces:Array insertChildAfter:* insertChildBefore:* length:int localName:Object
 m name:Object namespace:* namespaceDeclarations:Array nodeKind:String normalize:XMLList parent:* prependChild:XML
 m processingInstructions:XMLList removeNamespace:XML replace:XML setChildren:XML setLocalName:void setName:void
 m setNamespace:void text:XMLList toString:String toXMLString:String valueOf:XMLList
 m hasOwnProperty:Boolean propertyIsEnumerable:Boolean toJSON:*
",
    fns: &[
        ("Namespace()", namespace_new),
        ("Namespace!", namespace_new),
        ("Namespace.uri", |cx, t, _| Ok(ns_of(cx, t).map(|n| n.uri.clone().into()).unwrap_or(Value::Null))),
        ("Namespace.prefix", |cx, t, _| {
            Ok(ns_of(cx, t).and_then(|n| n.prefix.clone()).map(Value::Str).unwrap_or_default())
        }),
        ("Namespace.toString", |cx, t, _| Ok(ns_of(cx, t).map(|n| n.uri.clone().into()).unwrap_or(Value::Null))),
        ("Namespace.valueOf", |cx, t, _| Ok(ns_of(cx, t).map(|n| n.uri.clone().into()).unwrap_or(Value::Null))),
        ("QName()", qname_new),
        ("QName!", qname_new),
        ("QName.uri", |cx, t, _| Ok(qn_of(cx, t).and_then(|q| q.uri.clone()).map(Value::Str).unwrap_or(Value::Null))),
        ("QName.localName", |cx, t, _| {
            Ok(qn_of(cx, t).and_then(|q| q.local.clone()).map(Value::Str).unwrap_or("*".into()))
        }),
        ("QName.toString", qname_to_string),
        ("QName.valueOf", crate::builtins::object::value_of),
        ("XML()", xml_call),
        ("XML!", xml_new),
        ("XMLList()", list_call),
        ("XMLList!", list_call),
        ("XML.settings", |cx, _, _| Ok(Value::Obj(cx.avm.new_object()))),
        ("XML.defaultSettings", |cx, _, _| Ok(Value::Obj(cx.avm.new_object()))),
        ("XML.appendChild", append_child),
        ("XML.attribute", attribute),
        ("XML.attributes", attributes),
        ("XML.child", child),
        ("XML.childIndex", child_index),
        ("XML.children", children),
        ("XML.comments", |cx, t, _| by_kind(cx, t, |k| matches!(k, Kind::Comment(_)))),
        ("XML.processingInstructions", |cx, t, _| by_kind(cx, t, |k| matches!(k, Kind::Pi(_)))),
        ("XML.text", |cx, t, _| by_kind(cx, t, |k| matches!(k, Kind::Text(_) | Kind::Cdata(_)))),
        ("XML.contains", contains),
        ("XML.copy", copy),
        ("XML.descendants", |cx, t, a| {
            let k = name_arg(cx, a.first())?;
            descendants(cx, t, &k.pn())
        }),
        ("XML.elements", elements),
        ("XML.hasComplexContent", |cx, t, _| Ok(Value::Bool(!simple(&nodes(cx, t))))),
        ("XML.hasSimpleContent", |cx, t, _| Ok(Value::Bool(simple(&nodes(cx, t))))),
        ("XML.insertChildAfter", |cx, t, a| insert_child(cx, t, a, true)),
        ("XML.insertChildBefore", |cx, t, a| insert_child(cx, t, a, false)),
        ("XML.length", |cx, t, _| Ok(Value::Int(nodes(cx, t).len() as i32))),
        ("XML.localName", |cx, t, _| {
            Ok(match nodes(cx, t).first() {
                Some(n) if named(n) => Value::Str(n.name.borrow().local.clone()),
                _ => Value::Null,
            })
        }),
        ("XML.name", |cx, t, _| {
            Ok(match nodes(cx, t).first() {
                Some(n) if named(n) => {
                    let q = n.name.borrow().clone();
                    new_qname(cx, Some(q.uri), q.local)
                }
                _ => Value::Null,
            })
        }),
        ("XML.namespace", |cx, t, _| {
            Ok(match nodes(cx, t).first() {
                Some(n) => {
                    let q = n.name.borrow().clone();
                    let c = cx.avm.known.namespace;
                    let d = NsData { uri: q.uri, prefix: Some(q.prefix), id: None };
                    Value::Obj(cx.avm.alloc(c, NativeData::Namespace(Box::new(d))))
                }
                None => Value::Null,
            })
        }),
        ("XML.namespaceDeclarations", |cx, _, _| Ok(cx.avm.new_array(Vec::new()))),
        ("XML.inScopeNamespaces", |cx, _, _| Ok(cx.avm.new_array(Vec::new()))),
        ("XML.addNamespace", |_, t, _| Ok(t.clone())),
        ("XML.removeNamespace", |_, t, _| Ok(t.clone())),
        ("XML.setNamespace", |_, _, _| Ok(Value::Undefined)),
        ("XML.nodeKind", |cx, t, _| {
            Ok(match nodes(cx, t).first() {
                Some(n) => match &*n.kind.borrow() {
                    Kind::Element { .. } => "element",
                    Kind::Text(_) | Kind::Cdata(_) => "text",
                    Kind::Comment(_) => "comment",
                    Kind::Pi(_) => "processing-instruction",
                    Kind::Attr(_) => "attribute",
                }
                .into(),
                None => Value::Null,
            })
        }),
        ("XML.normalize", |_, t, _| Ok(t.clone())),
        ("XML.parent", |cx, t, _| {
            Ok(match nodes(cx, t).first().and_then(parent_of) {
                Some(p) => wrap(cx, p),
                None => Value::Undefined,
            })
        }),
        ("XML.prependChild", prepend_child),
        ("XML.replace", replace),
        ("XML.setChildren", |cx, t, a| {
            if let Some(n) = nodes(cx, t).first().cloned() {
                if let Kind::Element { children, .. } = &mut *n.kind.borrow_mut() {
                    children.clear();
                }
                append(cx, &n, a.first().unwrap_or(&Value::Undefined))?;
            }
            Ok(t.clone())
        }),
        ("XML.setLocalName", |cx, t, a| {
            let s = cx.string(a, 0, "")?;
            if let Some(n) = nodes(cx, t).first() {
                n.name.borrow_mut().local = s;
            }
            Ok(Value::Undefined)
        }),
        ("XML.setName", |cx, t, a| {
            let k = name_arg(cx, a.first())?;
            if let (Some(n), Some(l)) = (nodes(cx, t).first(), k.local) {
                let mut x = n.name.borrow_mut();
                x.local = l;
                if let Some(u) = k.uri {
                    x.uri = u;
                }
            }
            Ok(Value::Undefined)
        }),
        ("XML.toString", |cx, t, _| Ok(to_text(cx, t).into())),
        ("XML.toXMLString", |cx, t, _| Ok(to_xml_string(cx, t).into())),
        ("XML.valueOf", crate::builtins::object::value_of),
        ("XML.toJSON", |_, _, _| Ok("XML".into())),
        ("XML.hasOwnProperty", |cx, t, a| {
            let k = name_arg(cx, a.first())?;
            match t.obj() {
                Some(o) => Ok(Value::Bool(has(cx, o, &k.pn())?)),
                None => Ok(Value::Bool(false)),
            }
        }),
        ("XML.propertyIsEnumerable", |cx, t, a| {
            let i = cx.num(a, 0, f64::NAN)?;
            Ok(Value::Bool(i >= 0.0 && i < nodes(cx, t).len() as f64))
        }),
        // The list's methods are XML's; they work on one node or many.
        ("XMLList.appendChild", append_child),
        ("XMLList.attribute", attribute),
        ("XMLList.attributes", attributes),
        ("XMLList.child", child),
        ("XMLList.childIndex", child_index),
        ("XMLList.children", children),
        ("XMLList.comments", |cx, t, _| by_kind(cx, t, |k| matches!(k, Kind::Comment(_)))),
        ("XMLList.processingInstructions", |cx, t, _| by_kind(cx, t, |k| matches!(k, Kind::Pi(_)))),
        ("XMLList.text", |cx, t, _| by_kind(cx, t, |k| matches!(k, Kind::Text(_) | Kind::Cdata(_)))),
        ("XMLList.contains", contains),
        ("XMLList.copy", copy),
        ("XMLList.descendants", |cx, t, a| {
            let k = name_arg(cx, a.first())?;
            descendants(cx, t, &k.pn())
        }),
        ("XMLList.elements", elements),
        ("XMLList.hasComplexContent", |cx, t, _| Ok(Value::Bool(!simple(&nodes(cx, t))))),
        ("XMLList.hasSimpleContent", |cx, t, _| Ok(Value::Bool(simple(&nodes(cx, t))))),
        ("XMLList.insertChildAfter", |cx, t, a| insert_child(cx, t, a, true)),
        ("XMLList.insertChildBefore", |cx, t, a| insert_child(cx, t, a, false)),
        ("XMLList.length", |cx, t, _| Ok(Value::Int(nodes(cx, t).len() as i32))),
        ("XMLList.localName", |cx, t, _| sole(cx, t, "localName")),
        ("XMLList.name", |cx, t, _| sole(cx, t, "name")),
        ("XMLList.namespace", |cx, t, _| sole(cx, t, "namespace")),
        ("XMLList.nodeKind", |cx, t, _| sole(cx, t, "nodeKind")),
        ("XMLList.normalize", |_, t, _| Ok(t.clone())),
        ("XMLList.parent", |cx, t, _| {
            let l = nodes(cx, t);
            let p = l.first().and_then(parent_of);
            let same = l.iter().all(|n| match (parent_of(n), &p) {
                (Some(a), Some(b)) => Rc::ptr_eq(&a, b),
                _ => false,
            });
            Ok(match p {
                Some(p) if same => wrap(cx, p),
                _ => Value::Undefined,
            })
        }),
        ("XMLList.prependChild", prepend_child),
        ("XMLList.replace", replace),
        ("XMLList.setName", |cx, t, a| {
            let l = nodes(cx, t);
            if let [n] = &l[..] {
                let x = wrap(cx, Rc::clone(n));
                return cx.call_public(&x, "setName", a);
            }
            Ok(Value::Undefined)
        }),
        ("XMLList.toString", |cx, t, _| Ok(to_text(cx, t).into())),
        ("XMLList.toXMLString", |cx, t, _| Ok(to_xml_string(cx, t).into())),
        ("XMLList.valueOf", crate::builtins::object::value_of),
        ("XMLList.toJSON", |_, _, _| Ok("XMLList".into())),
        ("XMLList.hasOwnProperty", |cx, t, a| {
            let k = name_arg(cx, a.first())?;
            match t.obj() {
                Some(o) => Ok(Value::Bool(has(cx, o, &k.pn())?)),
                None => Ok(Value::Bool(false)),
            }
        }),
        ("XMLList.propertyIsEnumerable", |cx, t, a| {
            let i = cx.num(a, 0, f64::NAN)?;
            Ok(Value::Bool(i >= 0.0 && i < nodes(cx, t).len() as f64))
        }),
    ],
    allocs: &[],
};

// Nodes

fn new_node(name: Name, kind: Kind) -> Node {
    Rc::new(NodeData { parent: RefCell::new(Weak::new()), name: RefCell::new(name), kind: RefCell::new(kind) })
}

fn text_node(s: AvmStr) -> Node {
    new_node(Name::local(&"".into()), Kind::Text(s))
}

fn named(n: &Node) -> bool {
    matches!(&*n.kind.borrow(), Kind::Element { .. } | Kind::Attr(_) | Kind::Pi(_))
}

fn parent_of(n: &Node) -> Option<Node> {
    n.parent.borrow().upgrade()
}

pub fn same(a: &Node, b: &Node) -> bool {
    Rc::ptr_eq(a, b)
}

fn kids(n: &Node) -> Vec<Node> {
    match &*n.kind.borrow() {
        Kind::Element { children, .. } => children.clone(),
        _ => Vec::new(),
    }
}

fn attrs(n: &Node) -> Vec<Node> {
    match &*n.kind.borrow() {
        Kind::Element { attrs, .. } => attrs.clone(),
        _ => Vec::new(),
    }
}

fn is_element(n: &Node) -> bool {
    matches!(&*n.kind.borrow(), Kind::Element { .. })
}

fn deep_copy(n: &Node) -> Node {
    let k = match &*n.kind.borrow() {
        Kind::Element { attrs, children, nss } => Kind::Element {
            attrs: attrs.iter().map(deep_copy).collect(),
            children: children.iter().map(deep_copy).collect(),
            nss: nss.clone(),
        },
        k => k.clone(),
    };
    let c = new_node(n.name.borrow().clone(), k);
    adopt(&c);
    c
}

/// Points a node's children back at it.
fn adopt(n: &Node) {
    for c in kids(n).iter().chain(&attrs(n)) {
        *c.parent.borrow_mut() = Rc::downgrade(n);
    }
}

fn wrap(cx: &mut Cx, n: Node) -> Value {
    let c = cx.avm.known.xml;
    Value::Obj(cx.avm.alloc(c, NativeData::Xml(n)))
}

fn wrap_list(cx: &mut Cx, l: List) -> Value {
    let c = cx.avm.known.xml_list;
    Value::Obj(cx.avm.alloc(c, NativeData::XmlList(Box::new(l))))
}

fn list_of(cx: &mut Cx, nodes: Vec<Node>) -> Value {
    wrap_list(cx, List { nodes, target: None })
}

/// The nodes of an XML or XMLList value.
pub fn nodes(cx: &Cx, v: &Value) -> Vec<Node> {
    match crate::props::native(cx, v) {
        Some(NativeData::Xml(n)) => vec![Rc::clone(n)],
        Some(NativeData::XmlList(l)) => l.nodes.clone(),
        _ => Vec::new(),
    }
}

fn is_xml(cx: &Cx, v: &Value) -> bool {
    matches!(crate::props::native(cx, v), Some(NativeData::Xml(_) | NativeData::XmlList(_)))
}

/// A list method that only makes sense for one node.
fn sole(cx: &mut Cx, t: &Value, f: &str) -> Res<Value> {
    let l = nodes(cx, t);
    if let [n] = &l[..] {
        let v = wrap(cx, Rc::clone(n));
        return cx.call_public(&v, f, &[]);
    }
    Err(cx.type_error(1086, &format!("The {f} method only works on lists containing one item.")))
}

// Text

pub fn escape_text(s: &AvmStr) -> String {
    let mut o = String::new();
    for c in s.to_utf8().chars() {
        match c {
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '&' => o.push_str("&amp;"),
            c => o.push(c),
        }
    }
    o
}

pub fn escape_attr(s: &AvmStr) -> String {
    let mut o = String::new();
    for c in s.to_utf8().chars() {
        match c {
            '<' => o.push_str("&lt;"),
            '"' => o.push_str("&quot;"),
            '&' => o.push_str("&amp;"),
            '\n' => o.push_str("&#xA;"),
            '\r' => o.push_str("&#xD;"),
            '\t' => o.push_str("&#x9;"),
            c => o.push(c),
        }
    }
    o
}

fn print(n: &Node, out: &mut String, pretty: bool, depth: usize) {
    let pad = |out: &mut String, d: usize| {
        if pretty {
            for _ in 0..d {
                out.push_str("  ");
            }
        }
    };
    pad(out, depth);
    match &*n.kind.borrow() {
        Kind::Text(s) => {
            let t = escape_text(s);
            out.push_str(if pretty { t.trim() } else { &t });
        }
        Kind::Cdata(s) => out.push_str(&format!("<![CDATA[{s}]]>")),
        Kind::Comment(s) => out.push_str(&format!("<!--{s}-->")),
        Kind::Pi(s) => out.push_str(&format!("<?{} {s}?>", n.name.borrow().local)),
        Kind::Attr(s) => out.push_str(&escape_attr(s)),
        Kind::Element { attrs, children, nss } => {
            let name = n.name.borrow().text();
            out.push('<');
            out.push_str(&name);
            for a in attrs {
                if let Kind::Attr(v) = &*a.kind.borrow() {
                    out.push_str(&format!(" {}=\"{}\"", a.name.borrow().text(), escape_attr(v)));
                }
            }
            for (p, u) in nss {
                if p.is_empty() {
                    out.push_str(&format!(" xmlns=\"{}\"", escape_attr(u)));
                } else {
                    out.push_str(&format!(" xmlns:{p}=\"{}\"", escape_attr(u)));
                }
            }
            if children.is_empty() {
                out.push_str("/>");
                return;
            }
            out.push('>');
            let inline = children.len() == 1 && matches!(&*children[0].kind.borrow(), Kind::Text(_) | Kind::Cdata(_));
            for c in children {
                if inline {
                    print(c, out, false, 0);
                } else {
                    if pretty {
                        out.push('\n');
                    }
                    print(c, out, pretty, depth + 1);
                }
            }
            if !inline {
                if pretty {
                    out.push('\n');
                }
                pad(out, depth);
            }
            out.push_str(&format!("</{name}>"));
        }
    }
}

fn setting(cx: &Cx, name: &str) -> bool {
    let c = cx.avm.class(cx.avm.known.xml);
    let (Some(o), m) = (c.object, cx.avm.class(c.meta)) else {
        return true;
    };
    for (n, p) in m.props.iter() {
        if let Some(crate::object::Prop::Slot(s)) = p.find(&[PUBLIC]) {
            if cx.avm.names.str(*n).eq_str(name) {
                return cx.avm.heap.get(o).slots[s as usize].truthy();
            }
        }
    }
    true
}

pub fn to_xml_string(cx: &Cx, v: &Value) -> String {
    let pretty = setting(cx, "prettyPrinting");
    let mut out = String::new();
    for (i, n) in nodes(cx, v).iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        print(n, &mut out, pretty, 0);
    }
    out
}

/// No element below (text, attributes, or empty).
fn simple(l: &[Node]) -> bool {
    match l {
        [] => true,
        [n] => match &*n.kind.borrow() {
            Kind::Comment(_) | Kind::Pi(_) => false,
            Kind::Element { children, .. } => !children.iter().any(is_element),
            _ => true,
        },
        l => !l.iter().any(is_element),
    }
}

fn gather(n: &Node, out: &mut Vec<u16>) {
    match &*n.kind.borrow() {
        Kind::Text(s) | Kind::Cdata(s) | Kind::Attr(s) => out.extend(s.iter()),
        Kind::Element { children, .. } => children.iter().for_each(|c| gather(c, out)),
        _ => {}
    }
}

fn to_text(cx: &Cx, v: &Value) -> AvmStr {
    let l = nodes(cx, v);
    if !simple(&l) {
        return to_xml_string(cx, v).into();
    }
    let mut out = Vec::new();
    for n in &l {
        gather(n, &mut out);
    }
    AvmStr::from_units(out)
}

// Parsing

struct Parser<'a> {
    s: &'a [char],
    i: usize,
    white: bool,
    comments: bool,
    pis: bool,
}

enum Bad {
    EndTag(String),
    Other,
}

impl Parser<'_> {
    fn at(&self, p: &str) -> bool {
        p.chars().enumerate().all(|(k, c)| self.s.get(self.i + k) == Some(&c))
    }

    fn until(&mut self, p: &str) -> Result<String, Bad> {
        let b = self.i;
        while self.i < self.s.len() {
            if self.at(p) {
                let r = self.s[b..self.i].iter().collect();
                self.i += p.chars().count();
                return Ok(r);
            }
            self.i += 1;
        }
        Err(Bad::Other)
    }

    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_whitespace()) {
            self.i += 1;
        }
    }

    fn word(&mut self) -> String {
        let b = self.i;
        while self.s.get(self.i).is_some_and(|c| !c.is_whitespace() && !"/>=<\"'".contains(*c)) {
            self.i += 1;
        }
        self.s[b..self.i].iter().collect()
    }

    fn nodes(&mut self, scope: &mut Vec<(AvmStr, AvmStr)>, end: Option<&str>, depth: u32) -> Result<Vec<Node>, Bad> {
        if depth > 400 {
            return Err(Bad::Other);
        }
        let mut out = Vec::new();
        loop {
            if self.i >= self.s.len() {
                return match end {
                    Some(e) => Err(Bad::EndTag(e.to_string())),
                    None => Ok(out),
                };
            }
            if self.s[self.i] != '<' {
                let b = self.i;
                while self.i < self.s.len() && self.s[self.i] != '<' {
                    self.i += 1;
                }
                let t: String = self.s[b..self.i].iter().collect();
                if self.white && t.trim().is_empty() {
                    continue;
                }
                let t = if self.white { t.trim().to_string() } else { t };
                out.push(text_node(unescape(&t).into()));
                continue;
            }
            if self.at("<!--") {
                self.i += 4;
                let t = self.until("-->")?;
                if !self.comments {
                    out.push(new_node(Name::local(&"".into()), Kind::Comment(t.into())));
                }
            } else if self.at("<![CDATA[") {
                self.i += 9;
                let t = self.until("]]>")?;
                out.push(new_node(Name::local(&"".into()), Kind::Cdata(t.into())));
            } else if self.at("<?") {
                self.i += 2;
                let t = self.until("?>")?;
                let (n, r) = t.split_once(char::is_whitespace).unwrap_or((&t, ""));
                if !self.pis && !n.eq_ignore_ascii_case("xml") {
                    out.push(new_node(Name::local(&n.into()), Kind::Pi(r.into())));
                }
            } else if self.at("<!") {
                // A doctype, possibly with an internal subset.
                let mut d = 0;
                while self.i < self.s.len() {
                    match self.s[self.i] {
                        '<' => d += 1,
                        '>' => {
                            d -= 1;
                            if d == 0 {
                                self.i += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    self.i += 1;
                }
            } else if self.at("</") {
                self.i += 2;
                let n = self.word();
                self.ws();
                if self.s.get(self.i) != Some(&'>') {
                    return Err(Bad::Other);
                }
                self.i += 1;
                return match end {
                    Some(e) if e == n => Ok(out),
                    Some(e) => Err(Bad::EndTag(e.to_string())),
                    None => Err(Bad::Other),
                };
            } else {
                self.i += 1;
                out.push(self.element(scope, depth)?);
            }
        }
    }

    fn element(&mut self, scope: &mut Vec<(AvmStr, AvmStr)>, depth: u32) -> Result<Node, Bad> {
        let name = self.word();
        if name.is_empty() {
            return Err(Bad::Other);
        }
        let mark = scope.len();
        let mut raw: Vec<(String, AvmStr)> = Vec::new();
        let mut nss = Vec::new();
        let empty = loop {
            self.ws();
            match self.s.get(self.i) {
                Some('/') if self.s.get(self.i + 1) == Some(&'>') => {
                    self.i += 2;
                    break true;
                }
                Some('>') => {
                    self.i += 1;
                    break false;
                }
                Some(_) => {}
                None => return Err(Bad::EndTag(name)),
            }
            let a = self.word();
            self.ws();
            if a.is_empty() || self.s.get(self.i) != Some(&'=') {
                return Err(Bad::Other);
            }
            self.i += 1;
            self.ws();
            let q = match self.s.get(self.i) {
                Some(c @ ('"' | '\'')) => *c,
                _ => return Err(Bad::Other),
            };
            self.i += 1;
            let v: AvmStr = unescape(&self.until(&q.to_string())?).into();
            if a == "xmlns" {
                nss.push((AvmStr::from(""), v.clone()));
                scope.push(("".into(), v));
            } else if let Some(p) = a.strip_prefix("xmlns:") {
                nss.push((p.into(), v.clone()));
                scope.push((p.into(), v));
            } else {
                raw.push((a, v));
            }
        };
        let resolve = |scope: &Vec<(AvmStr, AvmStr)>, n: &str, attr: bool| -> Name {
            let (p, l) = n.split_once(':').unwrap_or(("", n));
            let uri = if p.is_empty() && attr {
                None
            } else {
                scope.iter().rev().find(|s| s.0.eq_str(p)).map(|s| s.1.clone())
            };
            let uri = uri.or_else(|| (p == "xml").then(|| "http://www.w3.org/XML/1998/namespace".into()));
            Name { uri: uri.unwrap_or_else(|| "".into()), local: l.into(), prefix: p.into() }
        };
        let attrs: Vec<Node> =
            raw.into_iter().map(|(n, v)| new_node(resolve(scope, &n, true), Kind::Attr(v))).collect();
        let children = if empty { Vec::new() } else { self.nodes(scope, Some(&name), depth + 1)? };
        let n = new_node(resolve(scope, &name, false), Kind::Element { attrs, children, nss });
        scope.truncate(mark);
        adopt(&n);
        Ok(n)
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
        let end = rest.char_indices().take(12).find(|c| c.1 == ';').map(|c| c.0);
        let c = end.and_then(|e| match &rest[1..e] {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            x => {
                let n = match x.strip_prefix("#x") {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => x.strip_prefix('#').and_then(|d| d.parse().ok()),
                };
                n.and_then(char::from_u32)
            }
        });
        match (c, end) {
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

fn parse(cx: &mut Cx, s: &AvmStr) -> Res<Vec<Node>> {
    let t = s.to_utf8();
    let chars: Vec<char> = t.trim_start_matches('\u{feff}').chars().collect();
    let mut p = Parser {
        s: &chars,
        i: 0,
        white: setting(cx, "ignoreWhitespace"),
        comments: setting(cx, "ignoreComments"),
        pis: setting(cx, "ignoreProcessingInstructions"),
    };
    match p.nodes(&mut Vec::new(), None, 0) {
        Ok(v) => Ok(v),
        Err(Bad::EndTag(n)) => Err(cx.type_error(
            1085,
            &format!("The element type \"{n}\" must be terminated by the matching end-tag \"</{n}>\"."),
        )),
        Err(Bad::Other) => Err(cx.type_error(1090, "XML parser failure: element is malformed.")),
    }
}

// Construction

fn to_source(cx: &mut Cx, v: Option<&Value>) -> Res<AvmStr> {
    match v {
        None | Some(Value::Null | Value::Undefined) => Ok("".into()),
        Some(v) => cx.to_str(v),
    }
}

fn xml_from(cx: &mut Cx, v: Option<&Value>) -> Res<Node> {
    let s = to_source(cx, v)?;
    let mut l = parse(cx, &s)?;
    let elements = l.iter().filter(|n| is_element(n)).count();
    if elements > 1 {
        return Err(cx.type_error(1088, "The markup in the document following the root element must be well-formed."));
    }
    if elements == 1 {
        l.retain(is_element);
    }
    Ok(if l.is_empty() { text_node("".into()) } else { l.remove(0) })
}

fn xml_call(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    if let Some(v) = a.first() {
        match crate::props::native(cx, v) {
            Some(NativeData::Xml(_)) => return Ok(v.clone()),
            Some(NativeData::XmlList(l)) => {
                if let [n] = &l.nodes[..] {
                    let n = Rc::clone(n);
                    return Ok(wrap(cx, n));
                }
                return Err(cx.type_error(1088, "The markup in the document following the root element must be well-formed."));
            }
            _ => {}
        }
    }
    let n = xml_from(cx, a.first())?;
    Ok(wrap(cx, n))
}

fn xml_new(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let l = a.first().map(|v| nodes(cx, v)).unwrap_or_default();
    if let [n] = &l[..] {
        let n = deep_copy(n);
        return Ok(wrap(cx, n));
    }
    let n = match a.first().and_then(|v| v.obj()).and_then(|o| crate::builtins::byte_array::data_of(cx, o)) {
        Some(d) => {
            let s = AvmStr::from_utf8_lenient(d);
            xml_from(cx, Some(&Value::Str(s)))?
        }
        None => xml_from(cx, a.first())?,
    };
    Ok(wrap(cx, n))
}

fn list_call(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    if let Some(v) = a.first() {
        match crate::props::native(cx, v) {
            Some(NativeData::XmlList(_)) => return Ok(v.clone()),
            Some(NativeData::Xml(n)) => {
                let n = Rc::clone(n);
                return Ok(list_of(cx, vec![n]));
            }
            _ => {}
        }
    }
    let s = to_source(cx, a.first())?;
    let l = parse(cx, &s)?;
    Ok(list_of(cx, l))
}

// Names

fn ns_of<'a>(cx: &'a Cx, v: &Value) -> Option<&'a NsData> {
    match crate::props::native(cx, v) {
        Some(NativeData::Namespace(n)) => Some(n),
        _ => None,
    }
}

fn qn_of<'a>(cx: &'a Cx, v: &Value) -> Option<&'a QNameData> {
    match crate::props::native(cx, v) {
        Some(NativeData::QName(q)) => Some(q),
        _ => None,
    }
}

fn namespace_new(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let (prefix, uri) = match a {
        [] => (Some("".into()), "".into()),
        [u] => {
            if let Some(n) = ns_of(cx, u) {
                (n.prefix.clone(), n.uri.clone())
            } else if let Some(q) = qn_of(cx, u) {
                (None, q.uri.clone().unwrap_or_else(|| "".into()))
            } else {
                (None, cx.to_str(u)?)
            }
        }
        [p, u, ..] => (Some(cx.to_str(p)?), cx.to_str(u)?),
    };
    let c = cx.avm.known.namespace;
    Ok(Value::Obj(cx.avm.alloc(c, NativeData::Namespace(Box::new(NsData { uri, prefix, id: None })))))
}

/// A Namespace object for a namespace of the code (`pushnamespace`).
pub fn namespace_value(avm: &mut Avm2, ns: NsId) -> Value {
    let uri = avm.names.ns_uri(ns).clone();
    let c = avm.known.namespace;
    Value::Obj(avm.alloc(c, NativeData::Namespace(Box::new(NsData { uri, prefix: None, id: Some(ns) }))))
}

/// The namespace a run-time namespace operand names.
pub fn namespace_id(cx: &mut Cx, v: &Value) -> Res<NsId> {
    if let Some(n) = ns_of(cx, v) {
        if let Some(id) = n.id {
            return Ok(id);
        }
        let u = n.uri.clone();
        let a = cx.avm.names.intern(&u);
        return Ok(cx.avm.names.ns(NsKind::Public, a));
    }
    let s = cx.to_str(v)?;
    let a = cx.avm.names.intern(&s);
    Ok(cx.avm.names.ns(NsKind::Public, a))
}

pub fn new_qname(cx: &mut Cx, uri: Option<AvmStr>, local: AvmStr) -> Value {
    let c = cx.avm.known.qname;
    Value::Obj(cx.avm.alloc(c, NativeData::QName(Box::new(QNameData { uri, local: Some(local) }))))
}

fn qname_new(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let (uri, local) = match a {
        [] => (Some("".into()), "".into()),
        [n] => {
            if qn_of(cx, n).is_some() {
                return Ok(n.clone());
            }
            let l = if matches!(n, Value::Undefined) { "".into() } else { cx.to_str(n)? };
            (if l.eq_str("*") { None } else { Some("".into()) }, l)
        }
        [u, n, ..] => {
            let l = match qn_of(cx, n).and_then(|q| q.local.clone()) {
                Some(l) => l,
                None => cx.to_str(n)?,
            };
            let u = if matches!(u, Value::Null) { None } else { Some(cx.to_str(u)?) };
            (u, l)
        }
    };
    Ok(new_qname(cx, uri, local))
}

fn qname_to_string(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let Some(q) = qn_of(cx, t) else {
        return Ok("".into());
    };
    let l = q.local.clone().unwrap_or_else(|| "*".into());
    Ok(match &q.uri {
        None => format!("*::{l}").into(),
        Some(u) if u.is_empty() => Value::Str(l),
        Some(u) => format!("{u}::{l}").into(),
    })
}

/// A QName used as a run-time name: its namespace and local name.
pub fn qname_parts(cx: &mut Cx, v: &Value) -> Option<(Option<NsId>, PKey)> {
    let q = qn_of(cx, v)?.clone();
    let ns = q.uri.map(|u| {
        let a = cx.avm.names.intern(&u);
        cx.avm.names.ns(NsKind::Public, a)
    });
    let k = match q.local {
        Some(l) if !l.eq_str("*") => PKey::Atom(cx.avm.names.intern(&l)),
        _ => PKey::Any,
    };
    Some((ns, k))
}

/// A name argument of an XML method.
struct NameArg {
    key: PKey,
    nss: Vec<NsId>,
    any_ns: bool,
    attr: bool,
    local: Option<AvmStr>,
    uri: Option<AvmStr>,
}

impl NameArg {
    fn pn(&self) -> Pn<'_> {
        Pn { key: self.key, nss: &self.nss, any_ns: self.any_ns, public: true, attr: self.attr }
    }
}

fn name_arg(cx: &mut Cx, v: Option<&Value>) -> Res<NameArg> {
    let star = Value::from("*");
    let v = v.unwrap_or(&star);
    if let Some(q) = qn_of(cx, v).cloned() {
        let (ns, key) = qname_parts(cx, v).unwrap_or((None, PKey::Any));
        return Ok(NameArg { key, any_ns: ns.is_none(), nss: ns.into_iter().collect(), attr: false, local: q.local, uri: q.uri });
    }
    let s = cx.to_str(v)?;
    if let Some(i) = s.as_index() {
        return Ok(NameArg { key: PKey::Index(i), nss: vec![PUBLIC], any_ns: false, attr: false, local: Some(s), uri: None });
    }
    if s.eq_str("*") {
        return Ok(NameArg { key: PKey::Any, nss: Vec::new(), any_ns: true, attr: false, local: None, uri: None });
    }
    let (attr, s) = if s.at(0) == Some(b'@' as u16) { (true, s.slice(1, s.len())) } else { (false, s) };
    let key = if s.eq_str("*") { PKey::Any } else { PKey::Atom(cx.avm.names.intern(&s)) };
    Ok(NameArg { key, nss: vec![PUBLIC], any_ns: key == PKey::Any, attr, local: Some(s), uri: None })
}

fn matches_name(cx: &Cx, n: &Node, pn: &Pn) -> bool {
    let q = n.name.borrow();
    let name_ok = match pn.key {
        PKey::Any => true,
        PKey::Atom(a) => *cx.avm.names.str(a) == q.local,
        PKey::Index(i) => q.local.as_index() == Some(i),
        PKey::Obj(_) => false,
    };
    name_ok
        && (pn.any_ns
            || pn.key == PKey::Any && pn.nss.is_empty()
            || pn.nss.iter().any(|ns| *cx.avm.names.ns_uri(*ns) == q.uri)
            // `x.name` with no default namespace set also finds elements
            // in none.
            || (q.uri.is_empty() && pn.public))
}

/// The children or attributes a name selects.
fn select(cx: &Cx, n: &Node, pn: &Pn) -> Vec<Node> {
    if pn.attr {
        return attrs(n).into_iter().filter(|a| matches_name(cx, a, pn)).collect();
    }
    let all = pn.key == PKey::Any && (pn.any_ns || pn.nss.is_empty() || pn.public);
    kids(n).into_iter().filter(|c| all || (is_element(c) && matches_name(cx, c, pn))).collect()
}

/// The name an assignment through this property makes.
fn made_name(cx: &Cx, pn: &Pn) -> Option<Name> {
    let PKey::Atom(a) = pn.key else {
        return None;
    };
    let local = cx.avm.names.str(a).clone();
    let uri = if pn.public || pn.nss.len() != 1 { "".into() } else { cx.avm.names.ns_uri(pn.nss[0]).clone() };
    Some(Name { uri, local, prefix: "".into() })
}

// Property access

pub fn get(cx: &mut Cx, o: ObjRef, pn: &Pn) -> Res<Value> {
    let v = Value::Obj(o);
    let l = nodes(cx, &v);
    if let (PKey::Index(i), false) = (pn.key, pn.attr) {
        return Ok(match l.get(i as usize) {
            Some(n) if matches!(cx.avm.heap.get(o).native, NativeData::Xml(_)) => {
                let _ = n;
                v
            }
            Some(n) => wrap(cx, Rc::clone(n)),
            None => Value::Undefined,
        });
    }
    let mut out = Vec::new();
    for n in &l {
        out.extend(select(cx, n, pn));
    }
    let target = match &l[..] {
        [n] => made_name(cx, pn).map(|m| (Rc::clone(n), m, pn.attr)),
        _ => None,
    };
    Ok(wrap_list(cx, List { nodes: out, target }))
}

pub fn has(cx: &mut Cx, o: ObjRef, pn: &Pn) -> Res<bool> {
    let l = nodes(cx, &Value::Obj(o));
    if let (PKey::Index(i), false) = (pn.key, pn.attr) {
        return Ok((i as usize) < l.len());
    }
    Ok(l.iter().any(|n| !select(cx, n, pn).is_empty()))
}

fn set_text(n: &Node, s: AvmStr) {
    let mut k = n.kind.borrow_mut();
    match &mut *k {
        Kind::Text(t) | Kind::Cdata(t) | Kind::Comment(t) | Kind::Pi(t) | Kind::Attr(t) => *t = s,
        Kind::Element { children, .. } => {
            children.clear();
            if !s.is_empty() {
                let t = text_node(s);
                *t.parent.borrow_mut() = Rc::downgrade(n);
                children.push(t);
            }
        }
    }
}

/// Puts nodes in place of a child.
fn swap_child(p: &Node, old: Option<&Node>, new: Vec<Node>) {
    for n in &new {
        *n.parent.borrow_mut() = Rc::downgrade(p);
    }
    if let Kind::Element { children, .. } = &mut *p.kind.borrow_mut() {
        match old.and_then(|o| children.iter().position(|c| Rc::ptr_eq(c, o))) {
            Some(i) => {
                children.splice(i..i + 1, new);
            }
            None => children.extend(new),
        }
    }
}

fn remove_child(p: &Node, n: &Node) {
    if let Kind::Element { children, attrs, .. } = &mut *p.kind.borrow_mut() {
        children.retain(|c| !Rc::ptr_eq(c, n));
        attrs.retain(|c| !Rc::ptr_eq(c, n));
    }
    *n.parent.borrow_mut() = Weak::new();
}

/// Nodes to insert for a value, detached from wherever they were.
fn to_insert(cx: &mut Cx, v: &Value) -> Res<Vec<Node>> {
    if is_xml(cx, v) {
        return Ok(nodes(cx, v)
            .into_iter()
            .map(|n| {
                if let Kind::Attr(s) = &*n.kind.borrow() {
                    return text_node(s.clone());
                }
                if parent_of(&n).is_some() { deep_copy(&n) } else { Rc::clone(&n) }
            })
            .collect());
    }
    Ok(vec![text_node(cx.to_str(v)?)])
}

fn set_on(cx: &mut Cx, n: &Node, pn: &Pn, v: &Value) -> Res<()> {
    let found = select(cx, n, pn);
    if pn.attr {
        let s = cx.to_str(v)?;
        match found.first() {
            Some(a) => set_text(a, s),
            None => {
                if let Some(m) = made_name(cx, pn) {
                    let a = new_node(m, Kind::Attr(s));
                    *a.parent.borrow_mut() = Rc::downgrade(n);
                    if let Kind::Element { attrs, .. } = &mut *n.kind.borrow_mut() {
                        attrs.push(a);
                    }
                }
            }
        }
        return Ok(());
    }
    let complex = is_xml(cx, v) && nodes(cx, v).iter().any(|n| is_element(n));
    if complex {
        let new = to_insert(cx, v)?;
        swap_child(n, found.first(), new);
    } else {
        let s = cx.to_str(v)?;
        match found.first() {
            Some(e) => set_text(e, s),
            None => {
                if let Some(m) = made_name(cx, pn) {
                    let e = new_node(m, Kind::Element { attrs: Vec::new(), children: Vec::new(), nss: Vec::new() });
                    set_text(&e, s);
                    swap_child(n, None, vec![e]);
                }
            }
        }
    }
    for extra in found.iter().skip(1) {
        remove_child(n, extra);
    }
    Ok(())
}

pub fn set(cx: &mut Cx, o: ObjRef, pn: &Pn, v: Value) -> Res<()> {
    let t = Value::Obj(o);
    let list = match &cx.avm.heap.get(o).native {
        NativeData::XmlList(l) => Some((**l).clone()),
        _ => None,
    };
    let Some(list) = list else {
        if let PKey::Index(_) = pn.key {
            return Err(cx.type_error(1087, "Assignment to indexed XML is not allowed."));
        }
        let l = nodes(cx, &t);
        return set_on(cx, &l[0], pn, &v);
    };
    if let (PKey::Index(i), false) = (pn.key, pn.attr) {
        let i = i as usize;
        if let Some(n) = list.nodes.get(i) {
            if !is_xml(cx, &v) {
                let s = cx.to_str(&v)?;
                set_text(n, s);
                return Ok(());
            }
            let new = to_insert(cx, &v)?;
            if let Some(p) = parent_of(n) {
                swap_child(&p, Some(n), new.clone());
            }
            if let NativeData::XmlList(l) = &mut cx.avm.heap.get_mut(o).native {
                l.nodes.splice(i..i + 1, new);
            }
            return Ok(());
        }
        // Past the end: a new sibling.
        let p = list.target.as_ref().map(|t| Rc::clone(&t.0)).or_else(|| list.nodes.last().and_then(parent_of));
        let new = if is_xml(cx, &v) {
            to_insert(cx, &v)?
        } else {
            let s = cx.to_str(&v)?;
            match &list.target {
                Some((_, m, _)) => {
                    let e = new_node(m.clone(), Kind::Element { attrs: Vec::new(), children: Vec::new(), nss: Vec::new() });
                    set_text(&e, s);
                    vec![e]
                }
                None => vec![text_node(s)],
            }
        };
        if let Some(p) = p {
            match list.nodes.last() {
                Some(last) => {
                    let mut l = vec![Rc::clone(last)];
                    l.extend(new.clone());
                    swap_child(&p, Some(last), l);
                }
                None => swap_child(&p, None, new.clone()),
            }
        }
        if let NativeData::XmlList(l) = &mut cx.avm.heap.get_mut(o).native {
            l.nodes.extend(new);
        }
        return Ok(());
    }
    match (&list.nodes[..], list.target) {
        ([n], _) => set_on(cx, n, pn, &v),
        ([], Some((p, m, false))) => {
            // `x.a.b = 1` makes the missing `a`.
            let e = new_node(m, Kind::Element { attrs: Vec::new(), children: Vec::new(), nss: Vec::new() });
            swap_child(&p, None, vec![Rc::clone(&e)]);
            set_on(cx, &e, pn, &v)
        }
        _ => Err(cx.type_error(1089, "Assignment to lists with more than one item is not supported.")),
    }
}

pub fn delete(cx: &mut Cx, o: ObjRef, pn: &Pn) -> Res<bool> {
    let l = nodes(cx, &Value::Obj(o));
    if let (PKey::Index(i), false) = (pn.key, pn.attr) {
        if let Some(n) = l.get(i as usize) {
            if let Some(p) = parent_of(n) {
                remove_child(&p, n);
            }
            if let NativeData::XmlList(l) = &mut cx.avm.heap.get_mut(o).native {
                l.nodes.remove(i as usize);
            }
        }
        return Ok(true);
    }
    for n in &l {
        for c in select(cx, n, pn) {
            remove_child(n, &c);
        }
    }
    Ok(true)
}

fn walk(cx: &Cx, n: &Node, pn: &Pn, out: &mut Vec<Node>) {
    if pn.attr {
        out.extend(attrs(n).into_iter().filter(|a| matches_name(cx, a, pn)));
    }
    for c in kids(n) {
        if !pn.attr && (pn.key == PKey::Any || (is_element(&c) && matches_name(cx, &c, pn))) {
            out.push(Rc::clone(&c));
        }
        walk(cx, &c, pn, out);
    }
}

pub fn descendants(cx: &mut Cx, v: &Value, pn: &Pn) -> Res<Value> {
    if v.is_nullish() {
        return Err(cx.null_error(v));
    }
    if !is_xml(cx, v) {
        let c = cx.avm.class_of(v);
        let n = cx.avm.class_name(c);
        return Err(cx.type_error(1016, &format!("Descendants operator (..) not supported on type {n}.")));
    }
    let mut out = Vec::new();
    for n in nodes(cx, v) {
        walk(cx, &n, pn, &mut out);
    }
    Ok(list_of(cx, out))
}

/// A method neither XML class has: simple content answers as its string.
pub fn call_missing(cx: &mut Cx, o: ObjRef, pn: &Pn, args: &[Value]) -> Res<Value> {
    let v = Value::Obj(o);
    if simple(&nodes(cx, &v)) {
        let s = Value::Str(to_text(cx, &v));
        return cx.call_pn(&s, pn, args);
    }
    let n = cx.key_name(pn.key);
    Err(cx.type_error(1006, &format!("{n} is not a function.")))
}

fn deep_eq(a: &Node, b: &Node) -> bool {
    if Rc::ptr_eq(a, b) {
        return true;
    }
    match (&*a.kind.borrow(), &*b.kind.borrow()) {
        (Kind::Text(x) | Kind::Cdata(x), Kind::Text(y) | Kind::Cdata(y)) => x == y,
        (Kind::Comment(x), Kind::Comment(y)) | (Kind::Pi(x), Kind::Pi(y)) => x == y,
        (Kind::Attr(x), Kind::Attr(y)) => x == y && a.name.borrow().local == b.name.borrow().local,
        (Kind::Element { attrs: p, children: c, .. }, Kind::Element { attrs: q, children: d, .. }) => {
            let (m, n) = (a.name.borrow(), b.name.borrow());
            m.local == n.local
                && m.uri == n.uri
                && p.len() == q.len()
                && p.iter().all(|x| q.iter().any(|y| deep_eq(x, y)))
                && c.len() == d.len()
                && c.iter().zip(d).all(|(x, y)| deep_eq(x, y))
        }
        _ => false,
    }
}

/// `a == b` with `a` XML.
pub fn eq(cx: &mut Cx, a: &Value, b: &Value) -> Res<bool> {
    let l = nodes(cx, a);
    if is_xml(cx, b) {
        let m = nodes(cx, b);
        if simple(&l) && simple(&m) {
            return Ok(to_text(cx, a) == to_text(cx, b));
        }
        return Ok(l.len() == m.len() && l.iter().zip(&m).all(|(x, y)| deep_eq(x, y)));
    }
    if b.is_nullish() {
        return Ok(l.is_empty() && matches!(b, Value::Undefined));
    }
    if simple(&l) {
        let s = Value::Str(to_text(cx, a));
        let t = Value::Str(cx.to_str(b)?);
        if b.is_numeric() {
            return cx.loose_eq(&s, b);
        }
        return Ok(cx.strict_eq(&s, &t));
    }
    Ok(false)
}

pub fn concat(cx: &mut Cx, a: ObjRef, b: ObjRef) -> Res<Value> {
    let mut l = nodes(cx, &Value::Obj(a));
    l.extend(nodes(cx, &Value::Obj(b)));
    Ok(list_of(cx, l))
}

// Methods

fn append(cx: &mut Cx, n: &Node, v: &Value) -> Res<()> {
    let new = to_insert(cx, v)?;
    swap_child(n, None, new);
    Ok(())
}

fn append_child(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    if let Some(n) = nodes(cx, t).first() {
        append(cx, n, a.first().unwrap_or(&Value::Undefined))?;
    }
    Ok(t.clone())
}

fn prepend_child(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    if let Some(n) = nodes(cx, t).first() {
        let mut new = to_insert(cx, a.first().unwrap_or(&Value::Undefined))?;
        for x in &new {
            *x.parent.borrow_mut() = Rc::downgrade(n);
        }
        if let Kind::Element { children, .. } = &mut *n.kind.borrow_mut() {
            new.append(children);
            *children = new;
        }
    }
    Ok(t.clone())
}

fn insert_child(cx: &mut Cx, t: &Value, a: &[Value], after: bool) -> Res<Value> {
    let Some(n) = nodes(cx, t).first().cloned() else {
        return Ok(Value::Undefined);
    };
    let at = a.first().map(|v| nodes(cx, v)).unwrap_or_default();
    let new = to_insert(cx, a.get(1).unwrap_or(&Value::Undefined))?;
    for x in &new {
        *x.parent.borrow_mut() = Rc::downgrade(&n);
    }
    if let Kind::Element { children, .. } = &mut *n.kind.borrow_mut() {
        let i = match at.first() {
            Some(m) => match children.iter().position(|c| Rc::ptr_eq(c, m)) {
                Some(i) => i + after as usize,
                None => return Ok(Value::Undefined),
            },
            None if after => 0,
            None => children.len(),
        };
        children.splice(i..i, new);
    }
    Ok(t.clone())
}

fn replace(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let k = name_arg(cx, a.first())?;
    let Some(n) = nodes(cx, t).first().cloned() else {
        return Ok(t.clone());
    };
    let found = match k.key {
        PKey::Index(i) => kids(&n).get(i as usize).cloned().into_iter().collect(),
        _ => select(cx, &n, &k.pn()),
    };
    let new = to_insert(cx, a.get(1).unwrap_or(&Value::Undefined))?;
    if let Some(f) = found.first() {
        swap_child(&n, Some(f), new);
        for x in &found[1..] {
            remove_child(&n, x);
        }
    }
    Ok(t.clone())
}

fn attribute(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let mut k = name_arg(cx, a.first())?;
    k.attr = true;
    match t.obj() {
        Some(o) => get(cx, o, &k.pn()),
        None => Ok(Value::Undefined),
    }
}

fn attributes(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let l = nodes(cx, t).iter().flat_map(attrs).collect();
    Ok(list_of(cx, l))
}

fn child(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let k = name_arg(cx, a.first())?;
    if let PKey::Index(i) = k.key {
        let l = nodes(cx, t).iter().filter_map(|n| kids(n).get(i as usize).cloned()).collect();
        return Ok(list_of(cx, l));
    }
    match t.obj() {
        Some(o) => get(cx, o, &k.pn()),
        None => Ok(Value::Undefined),
    }
}

fn child_index(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let i = nodes(cx, t).first().and_then(|n| {
        let p = parent_of(n)?;
        kids(&p).iter().position(|c| Rc::ptr_eq(c, n))
    });
    Ok(Value::Int(i.map_or(-1, |i| i as i32)))
}

fn children(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let l = nodes(cx, t).iter().flat_map(kids).collect();
    Ok(list_of(cx, l))
}

fn by_kind(cx: &mut Cx, t: &Value, f: fn(&Kind) -> bool) -> Res<Value> {
    let l = nodes(cx, t).iter().flat_map(kids).filter(|n| f(&n.kind.borrow())).collect();
    Ok(list_of(cx, l))
}

fn elements(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let k = name_arg(cx, a.first())?;
    let mut l = Vec::new();
    for n in nodes(cx, t) {
        l.extend(select(cx, &n, &k.pn()).into_iter().filter(is_element));
    }
    Ok(list_of(cx, l))
}

fn contains(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let l = a.first().map(|v| nodes(cx, v)).unwrap_or_default();
    let m = nodes(cx, t);
    Ok(Value::Bool(l.first().is_some_and(|x| m.iter().any(|y| deep_eq(x, y)))))
}

fn copy(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let l: Vec<Node> = nodes(cx, t).iter().map(deep_copy).collect();
    Ok(match (crate::props::native(cx, t), l.first().cloned()) {
        (Some(NativeData::Xml(_)), Some(n)) => wrap(cx, n),
        _ => list_of(cx, l),
    })
}
