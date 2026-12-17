//! AS3 strings: immutable UTF-16 code unit sequences, kept as Latin-1
//! bytes when every unit fits.

use std::borrow::Cow;
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Units {
    Latin(Vec<u8>),
    Wide(Vec<u16>),
}

#[derive(Debug)]
pub struct StrData {
    units: Units,
    /// The interned name id plus one; 0 when not interned yet.
    atom: Cell<u32>,
}

/// A shared string.
#[derive(Clone)]
pub struct AvmStr(Rc<StrData>);

impl std::fmt::Debug for AvmStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.to_utf8())
    }
}

impl std::fmt::Display for AvmStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_utf8())
    }
}

impl PartialEq for AvmStr {
    #[inline]
    fn eq(&self, o: &AvmStr) -> bool {
        Rc::ptr_eq(&self.0, &o.0) || self.0.units == o.0.units
    }
}
impl Eq for AvmStr {}

impl Hash for AvmStr {
    fn hash<H: Hasher>(&self, h: &mut H) {
        match &self.0.units {
            Units::Latin(b) => {
                for c in b {
                    h.write_u16(*c as u16);
                }
            }
            Units::Wide(w) => {
                for c in w {
                    h.write_u16(*c);
                }
            }
        }
    }
}

impl From<&str> for AvmStr {
    fn from(s: &str) -> AvmStr {
        if s.is_ascii() {
            return AvmStr::latin(s.as_bytes().to_vec());
        }
        AvmStr::from_units(s.encode_utf16().collect())
    }
}
impl From<String> for AvmStr {
    fn from(s: String) -> AvmStr {
        if s.is_ascii() { AvmStr::latin(s.into_bytes()) } else { AvmStr::from(s.as_str()) }
    }
}

impl AvmStr {
    pub fn latin(v: Vec<u8>) -> AvmStr {
        AvmStr(Rc::new(StrData { units: Units::Latin(v), atom: Cell::new(0) }))
    }

    pub fn from_units(v: Vec<u16>) -> AvmStr {
        if v.iter().all(|c| *c < 256) {
            return AvmStr::latin(v.into_iter().map(|c| c as u8).collect());
        }
        AvmStr(Rc::new(StrData { units: Units::Wide(v), atom: Cell::new(0) }))
    }

    /// Bytes that should be UTF-8; anything that is not decodes as Latin-1,
    /// byte by byte, as Flash does.
    pub fn from_utf8_lenient(b: &[u8]) -> AvmStr {
        if b.is_ascii() {
            return AvmStr::latin(b.to_vec());
        }
        match std::str::from_utf8(b) {
            Ok(s) => AvmStr::from(s),
            Err(_) => {
                let mut out: Vec<u16> = Vec::with_capacity(b.len());
                let mut rest = b;
                while !rest.is_empty() {
                    match std::str::from_utf8(rest) {
                        Ok(s) => {
                            out.extend(s.encode_utf16());
                            break;
                        }
                        Err(e) => {
                            let (good, bad) = rest.split_at(e.valid_up_to());
                            out.extend(std::str::from_utf8(good).unwrap_or("").encode_utf16());
                            out.push(bad[0] as u16);
                            rest = &bad[1..];
                        }
                    }
                }
                AvmStr::from_units(out)
            }
        }
    }

    pub fn empty() -> AvmStr {
        AvmStr::latin(Vec::new())
    }

    pub(crate) fn atom_cell(&self) -> &Cell<u32> {
        &self.0.atom
    }

    #[inline]
    pub fn units(&self) -> &Units {
        &self.0.units
    }

    #[inline]
    pub fn len(&self) -> usize {
        match &self.0.units {
            Units::Latin(v) => v.len(),
            Units::Wide(v) => v.len(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn at(&self, i: usize) -> Option<u16> {
        match &self.0.units {
            Units::Latin(v) => v.get(i).map(|c| *c as u16),
            Units::Wide(v) => v.get(i).copied(),
        }
    }

    pub fn to_units(&self) -> Vec<u16> {
        match &self.0.units {
            Units::Latin(v) => v.iter().map(|c| *c as u16).collect(),
            Units::Wide(v) => v.clone(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = u16> + '_ {
        (0..self.len()).map(move |i| self.at(i).unwrap_or(0))
    }

    pub fn to_utf8(&self) -> Cow<'_, str> {
        match &self.0.units {
            Units::Latin(v) if v.is_ascii() => match std::str::from_utf8(v) {
                Ok(s) => Cow::Borrowed(s),
                Err(_) => Cow::Borrowed(""),
            },
            Units::Latin(v) => Cow::Owned(v.iter().map(|c| *c as char).collect()),
            Units::Wide(v) => Cow::Owned(String::from_utf16_lossy(v)),
        }
    }

    /// `self[b..e]`, clamped.
    pub fn slice(&self, b: usize, e: usize) -> AvmStr {
        let n = self.len();
        let (b, e) = (b.min(n), e.min(n));
        if b >= e {
            return AvmStr::empty();
        }
        if b == 0 && e == n {
            return self.clone();
        }
        match &self.0.units {
            Units::Latin(v) => AvmStr::latin(v[b..e].to_vec()),
            Units::Wide(v) => AvmStr::from_units(v[b..e].to_vec()),
        }
    }

    pub fn concat(&self, o: &AvmStr) -> AvmStr {
        if o.is_empty() {
            return self.clone();
        }
        if self.is_empty() {
            return o.clone();
        }
        match (&self.0.units, &o.0.units) {
            (Units::Latin(a), Units::Latin(b)) => {
                let mut v = Vec::with_capacity(a.len() + b.len());
                v.extend_from_slice(a);
                v.extend_from_slice(b);
                AvmStr::latin(v)
            }
            _ => {
                let mut v = self.to_units();
                v.extend(o.iter());
                AvmStr(Rc::new(StrData { units: Units::Wide(v), atom: Cell::new(0) }))
            }
        }
    }

    /// Appends in place when this is the only reference (`s += x` loops).
    pub fn append(&mut self, o: &AvmStr) {
        if let Some(d) = Rc::get_mut(&mut self.0) {
            d.atom.set(0);
            match (&mut d.units, &o.0.units) {
                (Units::Latin(a), Units::Latin(b)) => {
                    a.extend_from_slice(b);
                    return;
                }
                (Units::Wide(a), _) => {
                    a.extend(o.iter());
                    return;
                }
                _ => {}
            }
        }
        *self = self.concat(o);
    }

    pub fn find(&self, pat: &AvmStr, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), pat.len());
        if m == 0 {
            return (from <= n).then_some(from);
        }
        if m > n {
            return None;
        }
        match (&self.0.units, &pat.0.units) {
            (Units::Latin(a), Units::Latin(b)) => {
                if from > n - m {
                    return None;
                }
                if m == 1 {
                    let needle = b[0];
                    return a[from..].iter().position(|&c| c == needle).map(|i| i + from);
                }
                a[from..].windows(m).position(|w| w == &b[..]).map(|i| i + from)
            }
            (Units::Wide(a), Units::Wide(b)) => {
                if from > n - m {
                    return None;
                }
                if m == 1 {
                    let needle = b[0];
                    return a[from..].iter().position(|&c| c == needle).map(|i| i + from);
                }
                a[from..].windows(m).position(|w| w == &b[..]).map(|i| i + from)
            }
            _ => (from..=n - m).find(|i| (0..m).all(|k| self.at(i + k) == pat.at(k))),
        }
    }

    pub fn rfind(&self, pat: &AvmStr, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), pat.len());
        if m > n {
            return None;
        }
        (0..=from.min(n - m)).rev().find(|i| (0..m).all(|k| self.at(i + k) == pat.at(k)))
    }

    /// Orders by code unit.
    pub fn cmp_units(&self, o: &AvmStr) -> std::cmp::Ordering {
        if let (Units::Latin(a), Units::Latin(b)) = (&self.0.units, &o.0.units) {
            return a.cmp(b);
        }
        self.iter().cmp(o.iter())
    }

    pub fn map(&self, f: impl Fn(char) -> String) -> AvmStr {
        let s = self.to_utf8();
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            out.push_str(&f(c));
        }
        AvmStr::from(out)
    }

    pub fn to_lower(&self) -> AvmStr {
        if let Units::Latin(v) = &self.0.units {
            if v.is_ascii() {
                return AvmStr::latin(v.to_ascii_lowercase());
            }
        }
        self.map(|c| if c == 'İ' { "i".to_string() } else { c.to_lowercase().collect() })
    }

    pub fn to_upper(&self) -> AvmStr {
        if let Units::Latin(v) = &self.0.units {
            if v.is_ascii() {
                return AvmStr::latin(v.to_ascii_uppercase());
            }
        }
        // One-to-one mappings only, as Flash (ß stays).
        self.map(|c| {
            let u: Vec<char> = c.to_uppercase().collect();
            if u.len() == 1 { u[0].to_string() } else { c.to_string() }
        })
    }

    pub fn eq_str(&self, s: &str) -> bool {
        match &self.0.units {
            Units::Latin(v) if s.is_ascii() => v.as_slice() == s.as_bytes(),
            _ => self.to_utf8() == s,
        }
    }

    /// The array index this string spells, if it is one ("0", "17", not
    /// "017" or "-1").
    pub fn as_index(&self) -> Option<u32> {
        let Units::Latin(v) = &self.0.units else {
            return None;
        };
        if v.is_empty() || v.len() > 10 || !v[0].is_ascii_digit() || (v[0] == b'0' && v.len() > 1) {
            return None;
        }
        let mut n: u64 = 0;
        for c in v {
            if !c.is_ascii_digit() {
                return None;
            }
            n = n * 10 + (c - b'0') as u64;
        }
        (n < u32::MAX as u64).then_some(n as u32)
    }
}
