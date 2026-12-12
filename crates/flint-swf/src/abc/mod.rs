//! ABC files (the body of DoABC), per the AVM2 Overview, chapter 4.
//!
//! Every constant pool keeps the implicit entry 0 at index 0 (0, 0.0, the
//! empty string, `Namespace { kind: 0, name: 0 }`, an empty set,
//! `Multiname::Any`), so pool indices from the file index the vectors
//! directly.

pub mod ops;

use crate::error::{Result, SwfError};
use crate::read::{Reader, SwfStr};

pub use ops::{Op, decode_op_at, decode_ops, op_name};

#[derive(Debug, Clone, PartialEq)]
pub struct AbcFile<'a> {
    pub minor: u16,
    pub major: u16,
    pub pool: ConstantPool<'a>,
    pub methods: Vec<MethodInfo>,
    pub metadata: Vec<Metadata>,
    pub instances: Vec<InstanceInfo>,
    pub classes: Vec<ClassInfo>,
    pub scripts: Vec<ScriptInfo>,
    pub bodies: Vec<MethodBody<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConstantPool<'a> {
    pub ints: Vec<i32>,
    pub uints: Vec<u32>,
    pub doubles: Vec<f64>,
    pub strings: Vec<SwfStr<'a>>,
    pub namespaces: Vec<Namespace>,
    pub ns_sets: Vec<Vec<u32>>,
    pub multinames: Vec<Multiname>,
}

/// `kind`: 0x08 Namespace, 0x16 PackageNamespace, 0x17
/// PackageInternalNs, 0x18 ProtectedNamespace, 0x19 ExplicitNamespace,
/// 0x1A StaticProtectedNs, 0x05 PrivateNs. `name` is a string index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Namespace {
    pub kind: u8,
    pub name: u32,
}

pub const NS_PACKAGE: u8 = 0x16;

/// A multiname. `attr` is set for the attribute forms (QNameA,
/// RTQNameA, RTQNameLA, MultinameA, MultinameLA).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Multiname {
    /// Index 0: any name (`*`).
    Any,
    /// 0x07 / 0x0D
    QName { ns: u32, name: u32, attr: bool },
    /// 0x0F / 0x10
    RtQName { name: u32, attr: bool },
    /// 0x11 / 0x12
    RtQNameL { attr: bool },
    /// 0x09 / 0x0E
    Multiname { name: u32, ns_set: u32, attr: bool },
    /// 0x1B / 0x1C
    MultinameL { ns_set: u32, attr: bool },
    /// 0x1D: `base.<params>` (Vector.<T>).
    TypeName { base: u32, params: Vec<u32> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodInfo {
    pub params: Vec<u32>,
    pub return_type: u32,
    pub name: u32,
    /// NEED_ARGUMENTS 0x01, NEED_ACTIVATION 0x02, NEED_REST 0x04,
    /// HAS_OPTIONAL 0x08, SET_DXNS 0x40, HAS_PARAM_NAMES 0x80.
    pub flags: u8,
    /// (value index, kind) of each optional parameter.
    pub options: Vec<(u32, u8)>,
    pub param_names: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Metadata {
    pub name: u32,
    /// (key, value) string indices; key 0 means a keyless value.
    pub items: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InstanceInfo {
    pub name: u32,
    pub super_name: u32,
    /// Sealed 0x01, Final 0x02, Interface 0x04, ProtectedNs 0x08.
    pub flags: u8,
    pub protected_ns: Option<u32>,
    pub interfaces: Vec<u32>,
    pub init: u32,
    pub traits: Vec<Trait>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassInfo {
    pub init: u32,
    pub traits: Vec<Trait>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptInfo {
    pub init: u32,
    pub traits: Vec<Trait>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodBody<'a> {
    pub method: u32,
    pub max_stack: u32,
    pub locals: u32,
    pub init_scope: u32,
    pub max_scope: u32,
    pub code: &'a [u8],
    pub exceptions: Vec<Exception>,
    pub traits: Vec<Trait>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Exception {
    pub from: u32,
    pub to: u32,
    pub target: u32,
    pub exc_type: u32,
    pub var_name: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trait {
    pub name: u32,
    pub kind: TraitKind,
    /// Final 0x1, Override 0x2, Metadata 0x4 (the kind byte's high nibble).
    pub attributes: u8,
    pub metadata: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TraitKind {
    /// `value` is (index, kind) when a default is given.
    Slot { slot_id: u32, type_name: u32, value: Option<(u32, u8)> },
    Const { slot_id: u32, type_name: u32, value: Option<(u32, u8)> },
    Method { disp_id: u32, method: u32 },
    Getter { disp_id: u32, method: u32 },
    Setter { disp_id: u32, method: u32 },
    Class { slot_id: u32, class: u32 },
    Function { slot_id: u32, function: u32 },
}

/// u30 (stored in up to 5 bytes).
fn u30(r: &mut Reader) -> Result<u32> {
    r.encoded_u32()
}

/// s32: variable length, sign-extended from the bits read.
fn s32(r: &mut Reader) -> Result<i32> {
    let mut out: u32 = 0;
    for i in 0..5u32 {
        let b = r.u8()?;
        out |= ((b & 0x7f) as u32).checked_shl(i * 7).unwrap_or(0);
        if b & 0x80 == 0 {
            let bits = (i + 1) * 7;
            if bits < 32 {
                let shift = 32 - bits;
                return Ok(((out << shift) as i32) >> shift);
            }
            return Ok(out as i32);
        }
    }
    Ok(out as i32)
}

/// A count followed by entries 1..count (entry 0 is implicit).
fn pool<'a, T>(
    r: &mut Reader<'a>,
    zero: T,
    mut f: impl FnMut(&mut Reader<'a>) -> Result<T>,
) -> Result<Vec<T>> {
    let n = u30(r)?;
    let mut v = vec![zero];
    for _ in 1..n {
        v.push(f(r)?);
    }
    Ok(v)
}

fn list<'a, T>(
    r: &mut Reader<'a>,
    n: u32,
    mut f: impl FnMut(&mut Reader<'a>) -> Result<T>,
) -> Result<Vec<T>> {
    let mut v = Vec::new();
    for _ in 0..n {
        v.push(f(r)?);
    }
    Ok(v)
}

fn counted<'a, T>(
    r: &mut Reader<'a>,
    f: impl FnMut(&mut Reader<'a>) -> Result<T>,
) -> Result<Vec<T>> {
    let n = u30(r)?;
    list(r, n, f)
}

/// Parses a whole ABC file. Strings borrow from `data`.
pub fn parse_abc(data: &[u8]) -> Result<AbcFile<'_>> {
    let mut r = Reader::new(data, 10);
    let r = &mut r;
    let minor = r.u16()?;
    let major = r.u16()?;

    let ints = pool(r, 0, s32)?;
    let uints = pool(r, 0, u30)?;
    let doubles = pool(r, 0.0, |r| r.f64())?;
    let strings = pool(r, SwfStr(&[]), |r| {
        let n = u30(r)? as usize;
        Ok(SwfStr(r.bytes(n)?))
    })?;
    let namespaces = pool(r, Namespace { kind: 0, name: 0 }, |r| {
        Ok(Namespace {
            kind: r.u8()?,
            name: u30(r)?,
        })
    })?;
    let ns_sets = pool(r, Vec::new(), |r| counted(r, u30))?;
    let multinames = pool(r, Multiname::Any, multiname)?;
    let pool = ConstantPool {
        ints,
        uints,
        doubles,
        strings,
        namespaces,
        ns_sets,
        multinames,
    };

    let methods = counted(r, method_info)?;
    let metadata = counted(r, |r| {
        let name = u30(r)?;
        let n = u30(r)?;
        let keys = list(r, n, u30)?;
        let values = list(r, n, u30)?;
        Ok(Metadata {
            name,
            items: keys.into_iter().zip(values).collect(),
        })
    })?;
    let class_count = u30(r)?;
    let instances = list(r, class_count, instance_info)?;
    let classes = list(r, class_count, |r| {
        Ok(ClassInfo {
            init: u30(r)?,
            traits: traits(r)?,
        })
    })?;
    let scripts = counted(r, |r| {
        Ok(ScriptInfo {
            init: u30(r)?,
            traits: traits(r)?,
        })
    })?;
    let bodies = counted(r, method_body)?;
    Ok(AbcFile {
        minor,
        major,
        pool,
        methods,
        metadata,
        instances,
        classes,
        scripts,
        bodies,
    })
}

fn multiname(r: &mut Reader) -> Result<Multiname> {
    let kind = r.u8()?;
    Ok(match kind {
        0x07 | 0x0D => Multiname::QName {
            ns: u30(r)?,
            name: u30(r)?,
            attr: kind == 0x0D,
        },
        0x0F | 0x10 => Multiname::RtQName {
            name: u30(r)?,
            attr: kind == 0x10,
        },
        0x11 | 0x12 => Multiname::RtQNameL { attr: kind == 0x12 },
        0x09 | 0x0E => Multiname::Multiname {
            name: u30(r)?,
            ns_set: u30(r)?,
            attr: kind == 0x0E,
        },
        0x1B | 0x1C => Multiname::MultinameL {
            ns_set: u30(r)?,
            attr: kind == 0x1C,
        },
        0x1D => Multiname::TypeName {
            base: u30(r)?,
            params: counted(r, u30)?,
        },
        v => {
            return Err(SwfError::Unknown {
                what: "multiname kind",
                value: v as u32,
            });
        }
    })
}

fn method_info(r: &mut Reader) -> Result<MethodInfo> {
    let n = u30(r)?;
    let return_type = u30(r)?;
    let params = list(r, n, u30)?;
    let name = u30(r)?;
    let flags = r.u8()?;
    let options = if flags & 0x08 != 0 {
        counted(r, |r| Ok((u30(r)?, r.u8()?)))?
    } else {
        Vec::new()
    };
    let param_names = if flags & 0x80 != 0 {
        list(r, n, u30)?
    } else {
        Vec::new()
    };
    Ok(MethodInfo {
        params,
        return_type,
        name,
        flags,
        options,
        param_names,
    })
}

fn instance_info(r: &mut Reader) -> Result<InstanceInfo> {
    let name = u30(r)?;
    let super_name = u30(r)?;
    let flags = r.u8()?;
    let protected_ns = if flags & 0x08 != 0 { Some(u30(r)?) } else { None };
    let interfaces = counted(r, u30)?;
    let init = u30(r)?;
    Ok(InstanceInfo {
        name,
        super_name,
        flags,
        protected_ns,
        interfaces,
        init,
        traits: traits(r)?,
    })
}

fn traits(r: &mut Reader) -> Result<Vec<Trait>> {
    counted(r, trait_info)
}

fn trait_info(r: &mut Reader) -> Result<Trait> {
    let name = u30(r)?;
    let kind_byte = r.u8()?;
    let attributes = kind_byte >> 4;
    let slot = |r: &mut Reader| -> Result<(u32, u32, Option<(u32, u8)>)> {
        let slot_id = u30(r)?;
        let type_name = u30(r)?;
        let v = u30(r)?;
        let value = if v != 0 { Some((v, r.u8()?)) } else { None };
        Ok((slot_id, type_name, value))
    };
    let kind = match kind_byte & 0x0f {
        0 => {
            let (slot_id, type_name, value) = slot(r)?;
            TraitKind::Slot { slot_id, type_name, value }
        }
        6 => {
            let (slot_id, type_name, value) = slot(r)?;
            TraitKind::Const { slot_id, type_name, value }
        }
        1 => TraitKind::Method { disp_id: u30(r)?, method: u30(r)? },
        2 => TraitKind::Getter { disp_id: u30(r)?, method: u30(r)? },
        3 => TraitKind::Setter { disp_id: u30(r)?, method: u30(r)? },
        4 => TraitKind::Class { slot_id: u30(r)?, class: u30(r)? },
        5 => TraitKind::Function { slot_id: u30(r)?, function: u30(r)? },
        v => {
            return Err(SwfError::Unknown {
                what: "trait kind",
                value: v as u32,
            });
        }
    };
    let metadata = if attributes & 0x04 != 0 {
        counted(r, u30)?
    } else {
        Vec::new()
    };
    Ok(Trait {
        name,
        kind,
        attributes,
        metadata,
    })
}

fn method_body<'a>(r: &mut Reader<'a>) -> Result<MethodBody<'a>> {
    let method = u30(r)?;
    let max_stack = u30(r)?;
    let locals = u30(r)?;
    let init_scope = u30(r)?;
    let max_scope = u30(r)?;
    let len = u30(r)? as usize;
    let code = r.bytes(len)?;
    let exceptions = counted(r, |r| {
        Ok(Exception {
            from: u30(r)?,
            to: u30(r)?,
            target: u30(r)?,
            exc_type: u30(r)?,
            var_name: u30(r)?,
        })
    })?;
    Ok(MethodBody {
        method,
        max_stack,
        locals,
        init_scope,
        max_scope,
        code,
        exceptions,
        traits: traits(r)?,
    })
}
