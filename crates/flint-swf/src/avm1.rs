//! AVM1 action records (SWF 19, chapter 5), SWF 3 to 10.
//!
//! `decode_actions` walks one action block. Function, try and with bodies
//! follow their action record in the stream; the iterator returns them as
//! slices and steps over them, so callers recurse into a body themselves.

use crate::error::{Result, SwfError};
use crate::read::{Reader, SwfStr};

/// Where a `Try` stores the caught value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CatchVar<'a> {
    Name(SwfStr<'a>),
    Register(u8),
}

/// One ActionPush value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PushValue<'a> {
    Str(SwfStr<'a>),
    F32(f32),
    Null,
    Undefined,
    Register(u8),
    Bool(bool),
    F64(f64),
    I32(i32),
    /// Index into the active ConstantPool (constant8 and constant16).
    Constant(u16),
}

macro_rules! actions {
    (
        simple { $($code:literal $name:ident,)* }
        data { $($data:tt)* }
        names { $($pat:pat => $str:literal,)* }
    ) => {
        /// One action. Codes without fields are unit variants named as in
        /// SWF 19 (without the `Action` prefix).
        #[derive(Debug, Clone, PartialEq)]
        pub enum Action<'a> {
            $($name,)*
            $($data)*
        }

        fn simple(code: u8) -> Option<Action<'static>> {
            match code {
                $($code => Some(Action::$name),)*
                _ => None,
            }
        }

        /// The SWF 19 name of an action (`"GetVariable"`, `"Push"` …).
        /// `Unknown` gives `"Unknown"`.
        pub fn action_name(a: &Action) -> &'static str {
            match a {
                $(Action::$name => stringify!($name),)*
                $($pat => $str,)*
            }
        }

        /// Every action name decoded by this crate (excluding `"Unknown"`).
        pub const ALL_ACTION_NAMES: &[&str] = &[
            $(stringify!($name),)*
            $($str,)*
        ];
    };
}

actions! {
    simple {
        0x04 NextFrame, 0x05 PreviousFrame, 0x06 Play, 0x07 Stop,
        0x08 ToggleQuality, 0x09 StopSounds,
        0x0A Add, 0x0B Subtract, 0x0C Multiply, 0x0D Divide, 0x0E Equals,
        0x0F Less, 0x10 And, 0x11 Or, 0x12 Not, 0x13 StringEquals,
        0x14 StringLength, 0x15 StringExtract, 0x17 Pop, 0x18 ToInteger,
        0x1C GetVariable, 0x1D SetVariable, 0x20 SetTarget2, 0x21 StringAdd,
        0x22 GetProperty, 0x23 SetProperty, 0x24 CloneSprite,
        0x25 RemoveSprite, 0x26 Trace, 0x27 StartDrag, 0x28 EndDrag,
        0x29 StringLess, 0x2A Throw, 0x2B CastOp, 0x2C ImplementsOp,
        0x2D FsCommand2, 0x30 RandomNumber, 0x31 MbStringLength,
        0x32 CharToAscii, 0x33 AsciiToChar, 0x34 GetTime,
        0x35 MbStringExtract, 0x36 MbCharToAscii, 0x37 MbAsciiToChar,
        0x3A Delete, 0x3B Delete2, 0x3C DefineLocal, 0x3D CallFunction,
        0x3E Return, 0x3F Modulo, 0x40 NewObject, 0x41 DefineLocal2,
        0x42 InitArray, 0x43 InitObject, 0x44 TypeOf, 0x45 TargetPath,
        0x46 Enumerate, 0x47 Add2, 0x48 Less2, 0x49 Equals2, 0x4A ToNumber,
        0x4B ToString, 0x4C PushDuplicate, 0x4D StackSwap, 0x4E GetMember,
        0x4F SetMember, 0x50 Increment, 0x51 Decrement, 0x52 CallMethod,
        0x53 NewMethod, 0x54 InstanceOf, 0x55 Enumerate2,
        0x60 BitAnd, 0x61 BitOr, 0x62 BitXor, 0x63 BitLShift,
        0x64 BitRShift, 0x65 BitURShift, 0x66 StrictEquals, 0x67 Greater,
        0x68 StringGreater, 0x69 Extends, 0x9E Call,
    }
    data {
        /// 0x81
        GotoFrame(u16),
        /// 0x83
        GetUrl { url: SwfStr<'a>, target: SwfStr<'a> },
        /// 0x87
        StoreRegister(u8),
        /// 0x88
        ConstantPool(Vec<SwfStr<'a>>),
        /// 0x8A
        WaitForFrame { frame: u16, skip: u8 },
        /// 0x8B
        SetTarget(SwfStr<'a>),
        /// 0x8C
        GotoLabel(SwfStr<'a>),
        /// 0x8D
        WaitForFrame2 { skip: u8 },
        /// 0x8E. `flags` is the two flag bytes read little-endian
        /// (PreloadThis 0x0001 … PreloadParent 0x0080, PreloadGlobal 0x0100).
        /// `params` are (register, name); register 0 means a named variable.
        DefineFunction2 {
            name: SwfStr<'a>,
            register_count: u8,
            flags: u16,
            params: Vec<(u8, SwfStr<'a>)>,
            body: &'a [u8],
        },
        /// 0x8F
        Try {
            catch_var: CatchVar<'a>,
            try_body: &'a [u8],
            catch_body: Option<&'a [u8]>,
            finally_body: Option<&'a [u8]>,
        },
        /// 0x94
        With { body: &'a [u8] },
        /// 0x96
        Push(Vec<PushValue<'a>>),
        /// 0x99: byte offset from the next action.
        Jump(i16),
        /// 0x9A: SendVarsMethod in the low 2 bits, LoadTarget 0x40,
        /// LoadVariables 0x80.
        GetUrl2 { flags: u8 },
        /// 0x9B
        DefineFunction {
            name: SwfStr<'a>,
            params: Vec<SwfStr<'a>>,
            body: &'a [u8],
        },
        /// 0x9D: byte offset from the next action.
        If(i16),
        /// 0x9F
        GotoFrame2 { play: bool, scene_bias: Option<u16> },
        /// Any other code, with its payload (empty below 0x80).
        Unknown { code: u8, data: &'a [u8] },
    }
    names {
        Action::GotoFrame(_) => "GotoFrame",
        Action::GetUrl { .. } => "GetUrl",
        Action::StoreRegister(_) => "StoreRegister",
        Action::ConstantPool(_) => "ConstantPool",
        Action::WaitForFrame { .. } => "WaitForFrame",
        Action::SetTarget(_) => "SetTarget",
        Action::GotoLabel(_) => "GotoLabel",
        Action::WaitForFrame2 { .. } => "WaitForFrame2",
        Action::DefineFunction2 { .. } => "DefineFunction2",
        Action::Try { .. } => "Try",
        Action::With { .. } => "With",
        Action::Push(_) => "Push",
        Action::Jump(_) => "Jump",
        Action::GetUrl2 { .. } => "GetUrl2",
        Action::DefineFunction { .. } => "DefineFunction",
        Action::If(_) => "If",
        Action::GotoFrame2 { .. } => "GotoFrame2",
        Action::Unknown { .. } => "Unknown",
    }
}

/// Decodes an action block. Each item is the byte offset of the action
/// record in `data` and the action. Stops at ActionEnd (0x00), at the end
/// of `data`, or after the first error.
pub fn decode_actions<'a>(
    data: &'a [u8],
    version: u8,
) -> impl Iterator<Item = Result<(usize, Action<'a>)>> + 'a {
    let mut r = Reader::new(data, version);
    let mut done = false;
    std::iter::from_fn(move || {
        if done || r.remaining() == 0 {
            return None;
        }
        let pos = r.pos();
        let res = next_action(&mut r);
        match &res {
            Ok(None) | Err(_) => done = true,
            Ok(Some(_)) => {}
        }
        res.transpose().map(|x| x.map(|a| (pos, a)))
    })
}

/// One action record, plus any body that follows it. `None` is ActionEnd.
fn next_action<'a>(r: &mut Reader<'a>) -> Result<Option<Action<'a>>> {
    let code = r.u8()?;
    if code == 0 {
        return Ok(None);
    }
    if code < 0x80 {
        return Ok(Some(
            simple(code).unwrap_or(Action::Unknown { code, data: &[] }),
        ));
    }
    let len = r.u16()? as usize;
    let data = r.bytes(len)?;
    let mut d = Reader::new(data, r.version);
    let d = &mut d;
    let a = match code {
        0x81 => Action::GotoFrame(d.u16()?),
        0x83 => Action::GetUrl {
            url: d.str()?,
            target: d.str()?,
        },
        0x87 => Action::StoreRegister(d.u8()?),
        0x88 => {
            let n = d.u16()?;
            let mut pool = Vec::new();
            for _ in 0..n {
                pool.push(d.str()?);
            }
            Action::ConstantPool(pool)
        }
        0x8A => Action::WaitForFrame {
            frame: d.u16()?,
            skip: d.u8()?,
        },
        0x8B => Action::SetTarget(d.str()?),
        0x8C => Action::GotoLabel(d.str()?),
        0x8D => Action::WaitForFrame2 { skip: d.u8()? },
        0x8E => {
            let name = d.str()?;
            let n = d.u16()?;
            let register_count = d.u8()?;
            let flags = d.u16()?;
            let mut params = Vec::new();
            for _ in 0..n {
                params.push((d.u8()?, d.str()?));
            }
            let size = d.u16()? as usize;
            Action::DefineFunction2 {
                name,
                register_count,
                flags,
                params,
                body: block(r, size),
            }
        }
        0x8F => {
            let flags = d.u8()?;
            let try_size = d.u16()? as usize;
            let catch_size = d.u16()? as usize;
            let finally_size = d.u16()? as usize;
            let catch_var = if flags & 0x04 != 0 {
                CatchVar::Register(d.u8()?)
            } else {
                CatchVar::Name(d.str()?)
            };
            let try_body = block(r, try_size);
            let catch_body = block(r, catch_size);
            let finally_body = block(r, finally_size);
            Action::Try {
                catch_var,
                try_body,
                catch_body: (flags & 0x01 != 0).then_some(catch_body),
                finally_body: (flags & 0x02 != 0).then_some(finally_body),
            }
        }
        0x94 => {
            let size = d.u16()? as usize;
            Action::With {
                body: block(r, size),
            }
        }
        0x96 => {
            let mut values = Vec::new();
            while d.remaining() > 0 {
                values.push(push_value(d)?);
            }
            Action::Push(values)
        }
        0x99 => Action::Jump(d.i16()?),
        0x9A => Action::GetUrl2 { flags: d.u8()? },
        0x9B => {
            let name = d.str()?;
            let n = d.u16()?;
            let mut params = Vec::new();
            for _ in 0..n {
                params.push(d.str()?);
            }
            let size = d.u16()? as usize;
            Action::DefineFunction {
                name,
                params,
                body: block(r, size),
            }
        }
        0x9D => Action::If(d.i16()?),
        0x9E => Action::Call,
        0x9F => {
            let flags = d.u8()?;
            let scene_bias = if flags & 0x02 != 0 { Some(d.u16()?) } else { None };
            Action::GotoFrame2 {
                play: flags & 0x01 != 0,
                scene_bias,
            }
        }
        code => Action::Unknown { code, data },
    };
    Ok(Some(a))
}

/// A function, with or try block that follows its action record. One that
/// runs past the end of `r` is cut there: obfuscators write With blocks
/// longer than the function holding them, and Flash Player reads on into
/// the enclosing code instead of failing.
fn block<'a>(r: &mut Reader<'a>, size: usize) -> &'a [u8] {
    let n = size.min(r.remaining());
    r.bytes(n).unwrap_or(&[])
}

fn push_value<'a>(d: &mut Reader<'a>) -> Result<PushValue<'a>> {
    let kind = d.u8()?;
    Ok(match kind {
        0 => PushValue::Str(d.str()?),
        1 => PushValue::F32(d.f32()?),
        2 => PushValue::Null,
        3 => PushValue::Undefined,
        4 => PushValue::Register(d.u8()?),
        5 => PushValue::Bool(d.u8()? != 0),
        6 => {
            // High word first, each word little-endian.
            let hi = d.u32()? as u64;
            let lo = d.u32()? as u64;
            PushValue::F64(f64::from_bits(hi << 32 | lo))
        }
        7 => PushValue::I32(d.i32()?),
        8 => PushValue::Constant(d.u8()? as u16),
        9 => PushValue::Constant(d.u16()?),
        v => {
            return Err(SwfError::Unknown {
                what: "push value type",
                value: v as u32,
            });
        }
    })
}
