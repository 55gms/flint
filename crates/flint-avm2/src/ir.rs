//! The register IR methods compile to. Registers are `locals`, then scope
//! entries, then the operand stack; a call's callee frame starts at its
//! receiver's register, so arguments are never copied. Control flow is
//! explicit (targets are instruction indices) and values are registers with
//! known types at every instruction, so a JIT can consume it.

use std::rc::Rc;

use crate::names::Mn;
use crate::object::{ClassId, MethodId, Ty, VtEntry};
use crate::value::Value;

pub type R = u16;
pub type T = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    Lt,
    Le,
    Gt,
    Ge,
    NotLt,
    NotLe,
    NotGt,
    NotGe,
}

impl Cmp {
    /// The comparison that holds exactly when this one does not.
    pub fn negate(self) -> Cmp {
        use Cmp::*;
        match self {
            Eq => Ne,
            Ne => Eq,
            StrictEq => StrictNe,
            StrictNe => StrictEq,
            Lt => NotLt,
            Le => NotLe,
            Gt => NotGt,
            Ge => NotGe,
            NotLt => Lt,
            NotLe => Le,
            NotGt => Gt,
            NotGe => Ge,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Instr {
    // Constants and moves
    K(R, u32),
    KInt(R, i32),
    KTrue(R),
    KFalse(R),
    KNull(R),
    KUndef(R),
    Move(R, R),
    // Arithmetic. The N forms also take mixed operands: anything not
    // numeric goes through a slower path in the same instruction.
    AddI(R, R, R),
    SubI(R, R, R),
    MulI(R, R, R),
    AddIK(R, R, i32),
    AddN(R, R, R),
    SubN(R, R, R),
    MulN(R, R, R),
    DivN(R, R, R),
    ModN(R, R, R),
    /// `increment`/`decrement`: a Number result.
    AddNK(R, R, i32),
    AddAny(R, R, R),
    Neg(R, R),
    NegI(R, R),
    BitAnd(R, R, R),
    BitOr(R, R, R),
    BitXor(R, R, R),
    Shl(R, R, R),
    Shr(R, R, R),
    UShr(R, R, R),
    BitAndK(R, R, i32),
    ShlK(R, R, i32),
    ShrK(R, R, i32),
    BitNot(R, R),
    Not(R, R),
    Compare(Cmp, R, R, R),
    // Conversions
    ToI(R, R),
    ToU(R, R),
    ToN(R, R),
    ToB(R, R),
    ToS(R, R),
    CoerceS(R, R),
    CoerceO(R, R),
    Coerce(R, R, u32),
    /// Coerce by a type name not known when the method was compiled.
    CoerceLate(R, R, u32),
    AsType(R, R, u32),
    IsType(R, R, u32),
    AsLate(R, R, R),
    IsLate(R, R, R),
    InstanceOf(R, R, R),
    In(R, R, R),
    TypeOf(R, R),
    CheckNull(R),
    EscElem(R, R),
    EscAttr(R, R),
    CheckFilter(R),
    // Slots
    GetSlot(R, R, u32),
    SetSlot(R, u32, R),
    /// `this.slot` on a frame whose receiver cannot be null.
    Outer(R, u32),
    /// The script global holding definition `defs[i]` (initialised).
    FindDef(R, u32),
    /// The value of definition `defs[i]`.
    GetDef(R, u32),
    /// Scope search at run time: `n` local scope entries.
    Find { d: R, n: R, mn: u32, strict: bool },
    // Properties by name, through inline cache `ic`
    GetProp(R, R, u32),
    SetProp(R, R, u32),
    InitProp(R, R, u32),
    /// `o[i]`.
    GetElem { d: R, o: R, i: R, mn: u32 },
    SetElem { o: R, i: R, v: R, mn: u32 },
    /// `length` of an Array, Vector or String.
    Len(R, R),
    /// `getslot`/`setslot` on an object of unknown class.
    GetSlotId(R, R, u32),
    SetSlotId(R, u32, R),
    /// Run-time multinames: object, then namespace and name as needed, from
    /// register `s`.
    GetRt { s: R, mn: u32 },
    /// The value is at `v`.
    SetRt { s: R, v: R, mn: u32 },
    Delete { d: R, s: R, mn: u32 },
    Descend { s: R, mn: u32 },
    // Calls: the receiver at `s`, arguments after it, the result at `s`
    CallVirt { s: R, n: u16, disp: u32 },
    CallFn { s: R, n: u16, f: u32 },
    CallProp { s: R, n: u16, ic: u32 },
    /// The receiver of a `callproplex` is dropped (`this` is the global).
    CallLex { s: R, n: u16, ic: u32 },
    /// Run-time name: receiver, [namespace], [name], `n` arguments.
    CallRt { s: R, n: u16, mn: u32 },
    /// Function at `s`, receiver at `s + 1`.
    Call { s: R, n: u16 },
    Construct { s: R, n: u16 },
    ConstructProp { s: R, n: u16, ic: u32 },
    ConstructRt { s: R, n: u16, mn: u32 },
    ConstructSuper { s: R, n: u16, class: u32 },
    ApplyType { s: R, n: u16 },
    NewObject { s: R, n: u16 },
    NewArray { s: R, n: u16 },
    NewClass { d: R, n: R, class: u32 },
    NewFunction { d: R, n: R, method: u32 },
    NewActivation(R),
    NewCatch(R, u32),
    // Control flow
    Jump(T),
    /// A backward jump: checks the deadline.
    Loop(T),
    BrTrue(R, T),
    BrFalse(R, T),
    BrLtI(R, R, T),
    BrLeI(R, R, T),
    BrGtI(R, R, T),
    BrGeI(R, R, T),
    BrEqI(R, R, T),
    BrNeI(R, R, T),
    BrLt(R, R, T),
    BrLe(R, R, T),
    BrGt(R, R, T),
    BrGe(R, R, T),
    BrNotLt(R, R, T),
    BrNotLe(R, R, T),
    BrNotGt(R, R, T),
    BrNotGe(R, R, T),
    BrEq(R, R, T),
    BrNe(R, R, T),
    BrSEq(R, R, T),
    BrSNe(R, R, T),
    Switch(R, u32),
    Return(R),
    ReturnVoid,
    Throw(R),
    // Iteration
    HasNext2 { d: R, obj: R, idx: R },
    HasNext(R, R, R),
    NextName(R, R, R),
    NextValue(R, R, R),
    // Domain memory: kind, value/destination, address
    Load(MemKind, R, R),
    Store(MemKind, R, R),
    SignExt(u8, R, R),
    Nop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemKind {
    I8,
    I16,
    I32,
    F32,
    F64,
}

#[derive(Debug, Clone)]
pub struct Handler {
    pub from: u32,
    pub to: u32,
    pub target: u32,
    pub ty: HandlerTy,
    /// The register the exception goes to.
    pub reg: R,
}

#[derive(Debug, Clone)]
pub enum HandlerTy {
    Any,
    Known(Ty),
    /// Never defined: catches nothing.
    Never,
}

/// What a cached name resolved to on a class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Slot(u32),
    Method(u32),
    Get(u32),
    Set(u32),
    /// No trait: a dynamic property (or prototype member).
    Dynamic,
}

pub const IC_WAYS: usize = 4;

/// A monomorphic, then up to 4-way, then megamorphic inline cache.
#[derive(Debug, Clone)]
pub struct Ic {
    pub mn: u32,
    pub n: u8,
    pub entries: [(ClassId, Hit); IC_WAYS],
}

/// A definition found in the domain when the method was compiled.
#[derive(Debug, Clone)]
pub struct DefRef {
    pub script: u32,
    pub slot: Option<u32>,
    /// The value once its script has run and it cannot change.
    pub cached: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct SwitchTable {
    pub default: u32,
    pub cases: Vec<u32>,
}

#[derive(Debug, Clone, Copy)]
pub enum Param {
    Known(Ty),
    /// Not defined yet when the method was compiled: a pool index.
    Late(u32),
}

/// A compiled method.
#[derive(Debug)]
pub struct Code {
    pub instrs: Vec<Instr>,
    pub regs: u32,
    pub locals: u32,
    pub params: Vec<Param>,
    /// Values of the optional parameters (the last ones).
    pub optional: Vec<Value>,
    pub rest: bool,
    pub arguments: bool,
    pub ret: Param,
    pub handlers: Vec<Handler>,
    pub consts: Vec<Value>,
    pub types: Vec<Ty>,
    pub mns: Vec<Rc<Mn>>,
    pub ics: std::cell::UnsafeCell<Vec<Ic>>,
    pub defs: std::cell::UnsafeCell<Vec<DefRef>>,
    pub fns: Vec<VtEntry>,
    pub switches: Vec<SwitchTable>,
    pub method: MethodId,
    pub activation: Option<ClassId>,
    /// The classes of the captured scopes it was compiled for.
    pub outer: Vec<ClassId>,
    pub counts: IrCounts,
}

/// How a method's property operations compiled (`ir_stats`).
#[derive(Debug, Clone, Copy, Default)]
pub struct IrCounts {
    /// Slots, dispatch ids and known functions.
    pub typed: u32,
    /// Named operations through an inline cache.
    pub cached: u32,
    /// Names only known at run time (`o[i]` on a typed collection counts
    /// as typed).
    pub dynamic: u32,
    /// Instructions in all.
    pub instrs: u32,
}
