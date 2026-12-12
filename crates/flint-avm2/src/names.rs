//! Interned names, namespaces and multinames.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::strs::AvmStr;

/// A small multiplicative hasher for interned ids (and short strings).
#[derive(Default, Clone, Copy)]
pub struct Fx(u64);

impl Hasher for Fx {
    #[inline]
    fn write(&mut self, b: &[u8]) {
        for c in b {
            self.write_u64(*c as u64);
        }
    }
    #[inline]
    fn write_u16(&mut self, v: u16) {
        self.write_u64(v as u64);
    }
    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

pub type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Atom(pub u32);

/// An interned namespace. `PUBLIC` is the unnamed package; the AS3
/// built-in namespace is the same id (native methods live in both).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NsId(pub u32);

pub const PUBLIC: NsId = NsId(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NsKind {
    Public,
    Internal,
    Protected,
    StaticProtected,
    Explicit,
    Private,
}

#[derive(Debug, Clone, Copy)]
pub struct NsInfo {
    pub kind: NsKind,
    pub uri: Atom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QName {
    pub ns: NsId,
    pub name: Atom,
}

pub const AS3_URI: &str = "http://adobe.com/AS3/2006/builtin";
pub const PROXY_URI: &str = "http://www.adobe.com/2006/actionscript/flash/proxy";

pub struct Names {
    map: HashMap<AvmStr, Atom, BuildHasherDefault<Fx>>,
    list: Vec<AvmStr>,
    ns: Vec<NsInfo>,
    ns_map: FxMap<(NsKindKey, Atom), NsId>,
    /// The flash_proxy namespace.
    pub proxy: NsId,
}

type NsKindKey = u8;

impl Default for Names {
    fn default() -> Self {
        let mut n = Names { map: HashMap::default(), list: Vec::new(), ns: Vec::new(), ns_map: FxMap::default(), proxy: PUBLIC };
        let empty = n.atom("");
        n.ns.push(NsInfo { kind: NsKind::Public, uri: empty });
        n.ns_map.insert((0, empty), PUBLIC);
        let as3 = n.atom(AS3_URI);
        n.ns_map.insert((0, as3), PUBLIC);
        n.proxy = n.public_ns(PROXY_URI);
        n
    }
}

impl Names {
    pub fn atom(&mut self, s: &str) -> Atom {
        self.intern(&AvmStr::from(s))
    }

    pub fn intern(&mut self, s: &AvmStr) -> Atom {
        let c = s.atom_cell().get();
        if c != 0 {
            return Atom(c - 1);
        }
        if let Some(a) = self.map.get(s) {
            s.atom_cell().set(a.0 + 1);
            return *a;
        }
        let a = Atom(self.list.len() as u32);
        s.atom_cell().set(a.0 + 1);
        self.map.insert(s.clone(), a);
        self.list.push(s.clone());
        a
    }

    pub fn str(&self, a: Atom) -> &AvmStr {
        &self.list[a.0 as usize]
    }

    pub fn public_ns(&mut self, uri: &str) -> NsId {
        let a = self.atom(uri);
        self.ns(NsKind::Public, a)
    }

    pub fn ns(&mut self, kind: NsKind, uri: Atom) -> NsId {
        if kind == NsKind::Private {
            return self.new_private(uri);
        }
        if let Some(n) = self.ns_map.get(&(kind as u8, uri)) {
            return *n;
        }
        let id = NsId(self.ns.len() as u32);
        self.ns.push(NsInfo { kind, uri });
        self.ns_map.insert((kind as u8, uri), id);
        id
    }

    pub fn new_private(&mut self, uri: Atom) -> NsId {
        let id = NsId(self.ns.len() as u32);
        self.ns.push(NsInfo { kind: NsKind::Private, uri });
        id
    }

    pub fn ns_info(&self, n: NsId) -> NsInfo {
        self.ns[n.0 as usize]
    }

    pub fn ns_uri(&self, n: NsId) -> &AvmStr {
        self.str(self.ns_info(n).uri)
    }

    /// `pkg::Name` or `Name`.
    pub fn qname(&mut self, s: &str) -> QName {
        match s.rsplit_once("::") {
            Some((ns, n)) => QName { ns: self.public_ns(ns), name: self.atom(n) },
            None => QName { ns: PUBLIC, name: self.atom(s) },
        }
    }

    pub fn qname_str(&self, q: QName) -> String {
        let uri = self.ns_uri(q.ns);
        let kind = self.ns_info(q.ns).kind;
        let name = self.str(q.name);
        if uri.is_empty() || kind == NsKind::Private { name.to_string() } else { format!("{uri}::{name}") }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MnName {
    Any,
    Name(Atom),
    Runtime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MnNs {
    Any,
    Set(Box<[NsId]>),
    Runtime,
}

/// A multiname from an ABC's pool, with names and namespaces interned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mn {
    pub name: MnName,
    pub ns: MnNs,
    pub attr: bool,
    /// The set contains the public namespace: dynamic properties match.
    pub public: bool,
    /// `base.<params>`: pool indices.
    pub params: Option<(u32, Vec<u32>)>,
}

impl Mn {
    pub fn public(name: Atom) -> Mn {
        Mn { name: MnName::Name(name), ns: MnNs::Set(Box::new([PUBLIC])), attr: false, public: true, params: None }
    }

    pub fn qname(q: QName) -> Mn {
        Mn { name: MnName::Name(q.name), ns: MnNs::Set(Box::new([q.ns])), attr: false, public: q.ns == PUBLIC, params: None }
    }

    pub fn nss(&self) -> &[NsId] {
        match &self.ns {
            MnNs::Set(s) => s,
            _ => &[],
        }
    }

    pub fn is_static(&self) -> bool {
        matches!(self.name, MnName::Name(_)) && matches!(self.ns, MnNs::Set(_))
    }

    pub fn atom(&self) -> Option<Atom> {
        match self.name {
            MnName::Name(a) => Some(a),
            _ => None,
        }
    }
}
