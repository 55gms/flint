//! AVM2 opcodes (AVM2 Overview, chapter 5, plus the Alchemy domain-memory
//! ops and the undocumented ones avmplus accepts in Flash content).

use crate::error::{Result, SwfError};
use crate::read::Reader;

macro_rules! ops {
    (
        none { $($c0:literal $n0:ident $s0:literal,)* }
        u30 { $($c1:literal $n1:ident $s1:literal,)* }
        u30x2 { $($c2:literal $n2:ident $s2:literal,)* }
        s24 { $($c3:literal $n3:ident $s3:literal,)* }
        u8 { $($c4:literal $n4:ident $s4:literal,)* }
        i8 { $($c5:literal $n5:ident $s5:literal,)* }
    ) => {
        /// One instruction. Operands keep the encoding of each op: u30
        /// pool or register indices as `u32`, branch offsets (s24, from
        /// the end of the instruction) as `i32`.
        #[derive(Debug, Clone, PartialEq)]
        pub enum Op {
            $($n0,)*
            $($n1(u32),)*
            $($n2(u32, u32),)*
            $($n3(i32),)*
            $($n4(u8),)*
            $($n5(i8),)*
            /// 0x1B: default offset and case offsets (case_count + 1).
            LookupSwitch { default: i32, cases: Vec<i32> },
            /// 0xEF
            Debug { kind: u8, name: u32, register: u8, extra: u32 },
        }

        fn decode_op(code: u8, r: &mut Reader) -> Result<Op> {
            Ok(match code {
                $($c0 => Op::$n0,)*
                $($c1 => Op::$n1(r.encoded_u32()?),)*
                $($c2 => Op::$n2(r.encoded_u32()?, r.encoded_u32()?),)*
                $($c3 => Op::$n3(s24(r)?),)*
                $($c4 => Op::$n4(r.u8()?),)*
                $($c5 => Op::$n5(r.i8()?),)*
                0x1B => {
                    let default = s24(r)?;
                    let n = r.encoded_u32()?;
                    let mut cases = Vec::new();
                    for _ in 0..=n as u64 {
                        cases.push(s24(r)?);
                    }
                    Op::LookupSwitch { default, cases }
                }
                0xEF => Op::Debug {
                    kind: r.u8()?,
                    name: r.encoded_u32()?,
                    register: r.u8()?,
                    extra: r.encoded_u32()?,
                },
                v => {
                    return Err(SwfError::Unknown {
                        what: "avm2 opcode",
                        value: v as u32,
                    })
                }
            })
        }

        /// The AVM2 Overview mnemonic (`"getproperty"`, `"li32"` …).
        pub fn op_name(op: &Op) -> &'static str {
            match op {
                $(Op::$n0 => $s0,)*
                $(Op::$n1(..) => $s1,)*
                $(Op::$n2(..) => $s2,)*
                $(Op::$n3(..) => $s3,)*
                $(Op::$n4(..) => $s4,)*
                $(Op::$n5(..) => $s5,)*
                Op::LookupSwitch { .. } => "lookupswitch",
                Op::Debug { .. } => "debug",
            }
        }

        /// Every AVM2 opcode mnemonic decoded by this crate.
        pub const ALL_OP_NAMES: &[&str] = &[
            $($s0,)*
            $($s1,)*
            $($s2,)*
            $($s3,)*
            $($s4,)*
            $($s5,)*
            "lookupswitch",
            "debug",
        ];
    };
}

ops! {
    none {
        0x01 Bkpt "bkpt", 0x02 Nop "nop", 0x03 Throw "throw",
        0x07 DxnsLate "dxnslate", 0x09 Label "label",
        0x1C PushWith "pushwith", 0x1D PopScope "popscope",
        0x1E NextName "nextname", 0x1F HasNext "hasnext",
        0x20 PushNull "pushnull", 0x21 PushUndefined "pushundefined",
        0x23 NextValue "nextvalue", 0x26 PushTrue "pushtrue",
        0x27 PushFalse "pushfalse", 0x28 PushNan "pushnan", 0x29 Pop "pop",
        0x2A Dup "dup", 0x2B Swap "swap", 0x30 PushScope "pushscope",
        0x35 Li8 "li8", 0x36 Li16 "li16", 0x37 Li32 "li32",
        0x38 Lf32 "lf32", 0x39 Lf64 "lf64", 0x3A Si8 "si8",
        0x3B Si16 "si16", 0x3C Si32 "si32", 0x3D Sf32 "sf32",
        0x3E Sf64 "sf64",
        0x47 ReturnVoid "returnvoid", 0x48 ReturnValue "returnvalue",
        0x50 Sxi1 "sxi1", 0x51 Sxi8 "sxi8", 0x52 Sxi16 "sxi16",
        0x57 NewActivation "newactivation",
        0x64 GetGlobalScope "getglobalscope",
        0x70 ConvertS "convert_s", 0x71 EscXElem "esc_xelem",
        0x72 EscXAttr "esc_xattr", 0x73 ConvertI "convert_i",
        0x74 ConvertU "convert_u", 0x75 ConvertD "convert_d",
        0x76 ConvertB "convert_b", 0x77 ConvertO "convert_o",
        0x78 CheckFilter "checkfilter",
        0x81 CoerceB "coerce_b", 0x82 CoerceA "coerce_a",
        0x83 CoerceI "coerce_i", 0x84 CoerceD "coerce_d",
        0x85 CoerceS "coerce_s", 0x87 AsTypeLate "astypelate",
        0x88 CoerceU "coerce_u", 0x89 CoerceO "coerce_o",
        0x90 Negate "negate", 0x91 Increment "increment",
        0x93 Decrement "decrement", 0x95 TypeOf "typeof", 0x96 Not "not",
        0x97 BitNot "bitnot",
        0xA0 Add "add", 0xA1 Subtract "subtract", 0xA2 Multiply "multiply",
        0xA3 Divide "divide", 0xA4 Modulo "modulo", 0xA5 LShift "lshift",
        0xA6 RShift "rshift", 0xA7 URShift "urshift", 0xA8 BitAnd "bitand",
        0xA9 BitOr "bitor", 0xAA BitXor "bitxor", 0xAB Equals "equals",
        0xAC StrictEquals "strictequals", 0xAD LessThan "lessthan",
        0xAE LessEquals "lessequals", 0xAF GreaterThan "greaterthan",
        0xB0 GreaterEquals "greaterequals", 0xB1 InstanceOf "instanceof",
        0xB3 IsTypeLate "istypelate", 0xB4 In "in",
        0xC0 IncrementI "increment_i", 0xC1 DecrementI "decrement_i",
        0xC4 NegateI "negate_i", 0xC5 AddI "add_i",
        0xC6 SubtractI "subtract_i", 0xC7 MultiplyI "multiply_i",
        0xD0 GetLocal0 "getlocal0", 0xD1 GetLocal1 "getlocal1",
        0xD2 GetLocal2 "getlocal2", 0xD3 GetLocal3 "getlocal3",
        0xD4 SetLocal0 "setlocal0", 0xD5 SetLocal1 "setlocal1",
        0xD6 SetLocal2 "setlocal2", 0xD7 SetLocal3 "setlocal3",
        0xF3 Timestamp "timestamp",
    }
    u30 {
        0x04 GetSuper "getsuper", 0x05 SetSuper "setsuper", 0x06 Dxns "dxns",
        0x08 Kill "kill", 0x25 PushShort "pushshort",
        0x2C PushString "pushstring", 0x2D PushInt "pushint",
        0x2E PushUint "pushuint", 0x2F PushDouble "pushdouble",
        0x31 PushNamespace "pushnamespace", 0x40 NewFunction "newfunction",
        0x41 Call "call", 0x42 Construct "construct",
        0x49 ConstructSuper "constructsuper", 0x53 ApplyType "applytype",
        0x55 NewObject "newobject", 0x56 NewArray "newarray",
        0x58 NewClass "newclass", 0x59 GetDescendants "getdescendants",
        0x5A NewCatch "newcatch", 0x5D FindPropStrict "findpropstrict",
        0x5E FindProperty "findproperty", 0x5F FindDef "finddef",
        0x60 GetLex "getlex", 0x61 SetProperty "setproperty",
        0x62 GetLocal "getlocal", 0x63 SetLocal "setlocal",
        0x66 GetProperty "getproperty", 0x67 GetOuterScope "getouterscope",
        0x68 InitProperty "initproperty",
        0x6A DeleteProperty "deleteproperty", 0x6C GetSlot "getslot",
        0x6D SetSlot "setslot", 0x6E GetGlobalSlot "getglobalslot",
        0x6F SetGlobalSlot "setglobalslot", 0x80 Coerce "coerce",
        0x86 AsType "astype", 0x92 IncLocal "inclocal",
        0x94 DecLocal "declocal", 0xB2 IsType "istype",
        0xC2 IncLocalI "inclocal_i", 0xC3 DecLocalI "declocal_i",
        0xF0 DebugLine "debugline", 0xF1 DebugFile "debugfile",
        0xF2 BkptLine "bkptline",
    }
    u30x2 {
        0x32 HasNext2 "hasnext2", 0x43 CallMethod "callmethod",
        0x44 CallStatic "callstatic", 0x45 CallSuper "callsuper",
        0x46 CallProperty "callproperty",
        0x4A ConstructProp "constructprop",
        0x4C CallPropLex "callproplex",
        0x4E CallSuperVoid "callsupervoid",
        0x4F CallPropVoid "callpropvoid",
    }
    s24 {
        0x0C IfNLt "ifnlt", 0x0D IfNLe "ifnle", 0x0E IfNGt "ifngt",
        0x0F IfNGe "ifnge", 0x10 Jump "jump", 0x11 IfTrue "iftrue",
        0x12 IfFalse "iffalse", 0x13 IfEq "ifeq", 0x14 IfNe "ifne",
        0x15 IfLt "iflt", 0x16 IfLe "ifle", 0x17 IfGt "ifgt",
        0x18 IfGe "ifge", 0x19 IfStrictEq "ifstricteq",
        0x1A IfStrictNe "ifstrictne",
    }
    u8 {
        0x65 GetScopeObject "getscopeobject",
    }
    i8 {
        0x24 PushByte "pushbyte",
    }
}

fn s24(r: &mut Reader) -> Result<i32> {
    let b = r.bytes(3)?;
    let v = b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16;
    Ok(((v << 8) as i32) >> 8)
}

/// The instruction at `pos` and where the next one starts.
pub fn decode_op_at(code: &[u8], pos: usize) -> Result<(Op, usize)> {
    let rest = code.get(pos..).unwrap_or(&[]);
    let mut r = Reader::new(rest, 10);
    let op = r.u8().and_then(|c| decode_op(c, &mut r))?;
    Ok((op, pos + r.pos()))
}

/// Decodes a method body's code. Each item is the instruction's byte
/// offset and the op. Stops at the end of `code` or after the first error.
pub fn decode_ops(code: &[u8]) -> impl Iterator<Item = Result<(usize, Op)>> + '_ {
    let mut r = Reader::new(code, 10);
    let mut done = false;
    std::iter::from_fn(move || {
        if done || r.remaining() == 0 {
            return None;
        }
        let pos = r.pos();
        let res = r.u8().and_then(|c| decode_op(c, &mut r));
        if res.is_err() {
            done = true;
        }
        Some(res.map(|op| (pos, op)))
    })
}
