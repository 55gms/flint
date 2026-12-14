//! Compiles an AVM1 action block into instructions once: the constant pool
//! resolved, jumps turned into instruction indices, and an inline-cache
//! slot on constant-name property reads. Jumps into the middle of an
//! action (obfuscators do this) decode a fresh run from the target, so the
//! compiled code follows control flow instead of rejecting the block.

use std::cell::{Cell, OnceCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use flint_heap::{Atom, Atoms};
use flint_swf::avm1::{Action, CatchVar, PushValue, decode_actions};

use crate::BlockRef;
use crate::value::{AvmStr, Value};

/// What happens at a try block's boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TryMark {
    TryEnd,
    CatchEnd,
    FinallyEnd,
}

#[derive(Debug, Clone)]
pub enum CatchTarget {
    Name(Atom),
    Register(u8),
}

#[derive(Debug, Clone)]
pub struct TryInfo {
    pub start: u32,
    pub try_end: u32,
    pub catch_end: u32,
    pub finally_end: u32,
    pub has_catch: bool,
    pub has_finally: bool,
    pub var: CatchTarget,
}

#[derive(Debug, Clone)]
pub enum Instr {
    Push(Value),
    PushReg(u8),
    /// A constant looked up when it runs (`Builder::dynamic`).
    PushConst(u16),
    SetPool(Rc<[AvmStr]>),
    Pop,
    Dup,
    Swap,
    StoreReg(u8),
    Add,
    Add2,
    Sub,
    Mul,
    Div,
    Mod,
    Equals,
    Equals2,
    StrictEquals,
    Less,
    Less2,
    Greater,
    And,
    Or,
    Not,
    StrEquals,
    StrLength,
    StrExtract,
    StrLess,
    StrGreater,
    StrAdd,
    MbStrLength,
    MbStrExtract,
    CharToAscii,
    AsciiToChar,
    ToInteger,
    ToNumber,
    ToString,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Ushr,
    Inc,
    Dec,
    TypeOf,
    InstanceOf,
    CastOp,
    ImplementsOp,
    Extends,
    GetVar,
    GetVarK(Atom),
    SetVar,
    DefineLocal,
    DefineLocal2,
    Delete,
    Delete2,
    GetMember,
    /// GetMember with a constant name and its inline-cache slot.
    GetMemberK(Atom, u32),
    SetMember(u32),
    GetProperty,
    SetProperty,
    CallFunction,
    CallMethod,
    CallMethodK(Atom),
    NewObject,
    NewMethod,
    Return,
    InitArray,
    InitObject,
    Enumerate,
    Enumerate2,
    DefineFunction(Rc<FuncDef>),
    Jump(u32),
    If(u32),
    End,
    With { start: u32, end: u32 },
    WithEnd(u32),
    Try(Rc<TryInfo>),
    TryMark(u32, TryMark),
    Throw,
    GotoFrame(u16),
    GotoLabel(AvmStr),
    GotoFrame2 { play: bool, bias: u16 },
    NextFrame,
    PrevFrame,
    Play,
    Stop,
    ToggleQuality,
    StopSounds,
    SetTarget(AvmStr),
    SetTarget2,
    GetUrl { url: AvmStr, target: AvmStr },
    GetUrl2(u8),
    WaitForFrame { frame: u16, skip_to: u32 },
    WaitForFrame2 { skip_to: u32 },
    CloneSprite,
    RemoveSprite,
    StartDrag,
    EndDrag,
    Trace,
    GetTime,
    Random,
    TargetPath,
    FsCommand2,
    Call,
    Nop,
}

/// A DefineFunction or DefineFunction2, compiled on first call.
#[derive(Debug)]
pub struct FuncDef {
    pub name: AvmStr,
    /// (register, name); register 0 means a named local.
    pub params: Vec<(u8, Atom)>,
    pub register_count: u8,
    pub flags: u16,
    pub v2: bool,
    pub body: BlockRef,
    pub version: u8,
    pub pool: Rc<[AvmStr]>,
    pub code: OnceCell<Rc<Code>>,
    /// Takes the pool in force where it is defined, not `pool`.
    pub dynamic_pool: bool,
}

pub const F2_PRELOAD_THIS: u16 = 0x0001;
pub const F2_SUPPRESS_THIS: u16 = 0x0002;
pub const F2_PRELOAD_ARGUMENTS: u16 = 0x0004;
pub const F2_SUPPRESS_ARGUMENTS: u16 = 0x0008;
pub const F2_PRELOAD_SUPER: u16 = 0x0010;
pub const F2_SUPPRESS_SUPER: u16 = 0x0020;
pub const F2_PRELOAD_ROOT: u16 = 0x0040;
pub const F2_PRELOAD_PARENT: u16 = 0x0080;
pub const F2_PRELOAD_GLOBAL: u16 = 0x0100;

/// Compiled code for one block.
#[derive(Debug)]
pub struct Code {
    pub instrs: Vec<Instr>,
    /// Byte offset of each instruction's action in the block.
    pub offsets: Vec<u32>,
    /// Inline caches: (shape id + 1, slot, atom); 0 shape is empty.
    pub ics: Vec<Cell<(u32, u32, u32)>>,
    pub version: u8,
}

struct Raw {
    off: u32,
    instrs: Vec<Instr>,
    /// Jumps to resolve: (index in `instrs`, target byte offset).
    jumps: Vec<(usize, u32)>,
}

struct Builder<'a> {
    data: &'a [u8],
    base: BlockRef,
    version: u8,
    atoms: &'a mut Atoms,
    /// Pools by the offset of the ConstantPool that set them.
    pools: BTreeMap<u32, Rc<[AvmStr]>>,
    initial_pool: Rc<[AvmStr]>,
    /// Constants are resolved as the code runs, not here. Obfuscated code
    /// needs it: which pool is in force depends on the path taken.
    dynamic: bool,
    left_block: bool,
    raws: HashMap<u32, Raw>,
    /// Each straight run in decode order: offsets, then where it falls
    /// through to (an offset decoded by an earlier run), if anywhere.
    runs: Vec<(Vec<u32>, Option<u32>)>,
    /// Offsets of with/try boundaries and their markers.
    marks: BTreeMap<u32, Vec<Instr>>,
    pending: Vec<u32>,
    targets: HashSet<u32>,
    /// The movie's bytes outside the block, by file position: obfuscated
    /// code jumps out of its tag into others and back. Offsets outside the
    /// block are relative to it all the same, wrapping below its start.
    outside: &'a dyn Fn(u32) -> Option<Vec<u8>>,
}

fn header_len(data: &[u8], off: usize) -> usize {
    match data.get(off) {
        Some(&c) if c >= 0x80 => {
            let len = data.get(off + 1..off + 3).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).unwrap_or(0);
            3 + len
        }
        _ => 1,
    }
}

impl Builder<'_> {
    fn pool_at(&self, off: u32) -> Rc<[AvmStr]> {
        self.pools.range(..off).next_back().map(|(_, p)| p.clone()).unwrap_or_else(|| self.initial_pool.clone())
    }

    fn s(&self, s: flint_swf::SwfStr) -> AvmStr {
        Rc::from(s.decode(self.version).as_ref())
    }

    /// Decodes a straight run of actions from `start` until End, the end of
    /// the data, an undecodable action, or an offset decoded already.
    fn run(&mut self, start: u32) {
        self.runs.push((Vec::new(), None));
        // `data` is the block, or the bytes a jump out of it landed in;
        // `at` turns a position in it into an offset relative to the block.
        let outer;
        let (data, shift): (&[u8], u32) = if (start as usize) < self.data.len() {
            (self.data, 0)
        } else {
            match if self.past_end(start) { None } else { (self.outside)(self.base.start.wrapping_add(start)) } {
                Some(v) => {
                    outer = v;
                    (&outer, start)
                }
                None => {
                    self.push_raw(start, vec![Instr::End], vec![]);
                    return;
                }
            }
        };
        let at = |i: usize| shift.wrapping_add(i as u32);
        let mut off = start.wrapping_sub(shift) as usize;
        let mut pool = self.pool_at(start);
        loop {
            if self.raws.contains_key(&at(off)) {
                if at(off) != start {
                    // Falls through into code decoded before.
                    self.targets.insert(at(off));
                    self.runs.last_mut().unwrap().1 = Some(at(off));
                }
                return;
            }
            if off >= data.len() || self.past_end(at(off)) {
                self.push_raw(at(off), vec![Instr::End], vec![]);
                return;
            }
            let action = decode_actions(&data[off..], self.version).next();
            let (_, action) = match action {
                Some(Ok(a)) => a,
                // ActionEnd (None) or a broken record: stop.
                _ => {
                    self.push_raw(at(off), vec![Instr::End], vec![]);
                    return;
                }
            };
            let hl = header_len(data, off);
            let mut next = off + hl;
            let o = at(off);
            let mut jumps = Vec::new();
            let mut stop = false;
            let mut v: Vec<Instr> = Vec::with_capacity(1);
            match action {
                Action::Push(values) => {
                    for pv in values {
                        v.push(match pv {
                            PushValue::Str(s) => Instr::Push(Value::String(self.s(s))),
                            PushValue::F32(f) => Instr::Push(Value::Number(f as f64)),
                            PushValue::F64(f) => Instr::Push(Value::Number(f)),
                            PushValue::I32(i) => Instr::Push(Value::Number(i as f64)),
                            PushValue::Null => Instr::Push(Value::Null),
                            PushValue::Undefined => Instr::Push(Value::Undefined),
                            PushValue::Bool(b) => Instr::Push(Value::Bool(b)),
                            PushValue::Register(r) => Instr::PushReg(r),
                            PushValue::Constant(i) if self.dynamic => Instr::PushConst(i),
                            PushValue::Constant(i) => Instr::Push(
                                pool.get(i as usize).map(|s| Value::String(s.clone())).unwrap_or(Value::Undefined),
                            ),
                        });
                    }
                }
                Action::ConstantPool(list) => {
                    let p: Rc<[AvmStr]> = list.iter().map(|s| self.s(*s)).collect::<Vec<_>>().into();
                    pool = p.clone();
                    self.pools.insert(o, p.clone());
                    v.push(Instr::SetPool(p));
                }
                Action::Jump(d) => {
                    let t = at(next).wrapping_add(d as i32 as u32);
                    self.leaving(t);
                    jumps.push((0, t));
                    v.push(Instr::Jump(0));
                    stop = true;
                }
                Action::If(d) => {
                    let t = at(next).wrapping_add(d as i32 as u32);
                    self.leaving(t);
                    jumps.push((0, t));
                    v.push(Instr::If(0));
                }
                Action::DefineFunction { name, params, body } => {
                    let body_off = off + hl;
                    next = body_off + body.len();
                    let params = params.iter().map(|p| (0u8, self.atoms.intern(&p.decode(self.version)))).collect();
                    v.push(Instr::DefineFunction(Rc::new(FuncDef {
                        name: self.s(name),
                        params,
                        register_count: 4,
                        flags: 0,
                        v2: false,
                        body: BlockRef { swf: self.base.swf, start: self.base.start.wrapping_add(at(body_off)), len: body.len() as u32 },
                        version: self.version,
                        pool: pool.clone(),
                        code: OnceCell::new(),
                        dynamic_pool: self.dynamic,
                    })));
                }
                Action::DefineFunction2 { name, register_count, flags, params, body } => {
                    let body_off = off + hl;
                    next = body_off + body.len();
                    let params = params.iter().map(|(r, p)| (*r, self.atoms.intern(&p.decode(self.version)))).collect();
                    v.push(Instr::DefineFunction(Rc::new(FuncDef {
                        name: self.s(name),
                        params,
                        register_count,
                        flags,
                        v2: true,
                        body: BlockRef { swf: self.base.swf, start: self.base.start.wrapping_add(at(body_off)), len: body.len() as u32 },
                        version: self.version,
                        pool: pool.clone(),
                        code: OnceCell::new(),
                        dynamic_pool: self.dynamic,
                    })));
                }
                Action::With { body } => {
                    let end = at(off + hl + body.len());
                    v.push(Instr::With { start: at(next), end });
                    self.marks.entry(end).or_default().push(Instr::WithEnd(end));
                }
                Action::Try { catch_var, try_body, catch_body, finally_body } => {
                    let start = at(next);
                    // Sizes come from the record; bodies are clamped slices.
                    let try_end = start + try_body.len() as u32;
                    let catch_len = catch_body.map(|b| b.len()).unwrap_or(0) as u32;
                    let catch_end = try_end + catch_len;
                    let finally_end = catch_end + finally_body.map(|b| b.len()).unwrap_or(0) as u32;
                    let var = match catch_var {
                        CatchVar::Name(n) => CatchTarget::Name(self.atoms.intern(&n.decode(self.version))),
                        CatchVar::Register(r) => CatchTarget::Register(r),
                    };
                    let info = TryInfo {
                        start,
                        try_end,
                        catch_end,
                        finally_end,
                        has_catch: catch_body.is_some(),
                        has_finally: finally_body.is_some(),
                        var,
                    };
                    v.push(Instr::Try(Rc::new(info)));
                    self.marks.entry(try_end).or_default().push(Instr::TryMark(start, TryMark::TryEnd));
                    self.marks.entry(catch_end).or_default().push(Instr::TryMark(start, TryMark::CatchEnd));
                    self.marks.entry(finally_end).or_default().push(Instr::TryMark(start, TryMark::FinallyEnd));
                }
                Action::WaitForFrame { frame, skip } => {
                    let t = at(self.skip_target(data, next, skip));
                    jumps.push((0, t));
                    v.push(Instr::WaitForFrame { frame, skip_to: 0 });
                }
                Action::WaitForFrame2 { skip } => {
                    let t = at(self.skip_target(data, next, skip));
                    jumps.push((0, t));
                    v.push(Instr::WaitForFrame2 { skip_to: 0 });
                }
                Action::Return => {
                    v.push(Instr::Return);
                }
                Action::Throw => {
                    v.push(Instr::Throw);
                }
                a => v.push(self.simple(a)),
            }
            let is_end = stop;
            self.push_raw(o, v, jumps);
            if is_end {
                return;
            }
            off = next;
        }
    }

    /// The offset after skipping `n` actions from `from`.
    fn skip_target(&self, data: &[u8], from: usize, n: u8) -> usize {
        let mut off = from;
        for _ in 0..n {
            if off >= data.len() {
                break;
            }
            let hl = header_len(data, off);
            let extra = match decode_actions(&data[off..], self.version).next() {
                Some(Ok((_, Action::DefineFunction { body, .. }))) | Some(Ok((_, Action::DefineFunction2 { body, .. }))) => {
                    body.len()
                }
                _ => 0,
            };
            off += hl + extra;
        }
        off
    }

    /// Code at or after the block's end is an implicit return: a jump
    /// there ends the block or function (a jump before its start runs on).
    fn past_end(&self, at: u32) -> bool {
        at as i32 >= self.data.len() as i32
    }

    /// Notes a jump out of the block.
    fn leaving(&mut self, t: u32) {
        self.left_block |= (t as i32) < 0;
    }

    fn push_raw(&mut self, off: u32, instrs: Vec<Instr>, jumps: Vec<(usize, u32)>) {
        for (_, t) in &jumps {
            self.targets.insert(*t);
            if !self.raws.contains_key(t) {
                self.pending.push(*t);
            }
        }
        self.runs.last_mut().unwrap().0.push(off);
        self.raws.insert(off, Raw { off, instrs, jumps });
    }

    fn simple(&self, a: Action) -> Instr {
        use Instr as I;
        match a {
            Action::NextFrame => I::NextFrame,
            Action::PreviousFrame => I::PrevFrame,
            Action::Play => I::Play,
            Action::Stop => I::Stop,
            Action::ToggleQuality => I::ToggleQuality,
            Action::StopSounds => I::StopSounds,
            Action::Add => I::Add,
            Action::Subtract => I::Sub,
            Action::Multiply => I::Mul,
            Action::Divide => I::Div,
            Action::Equals => I::Equals,
            Action::Less => I::Less,
            Action::And => I::And,
            Action::Or => I::Or,
            Action::Not => I::Not,
            Action::StringEquals => I::StrEquals,
            Action::StringLength => I::StrLength,
            Action::StringExtract => I::StrExtract,
            Action::Pop => I::Pop,
            Action::ToInteger => I::ToInteger,
            Action::GetVariable => I::GetVar,
            Action::SetVariable => I::SetVar,
            Action::SetTarget2 => I::SetTarget2,
            Action::StringAdd => I::StrAdd,
            Action::GetProperty => I::GetProperty,
            Action::SetProperty => I::SetProperty,
            Action::CloneSprite => I::CloneSprite,
            Action::RemoveSprite => I::RemoveSprite,
            Action::Trace => I::Trace,
            Action::StartDrag => I::StartDrag,
            Action::EndDrag => I::EndDrag,
            Action::StringLess => I::StrLess,
            Action::Throw => I::Throw,
            Action::CastOp => I::CastOp,
            Action::ImplementsOp => I::ImplementsOp,
            Action::FsCommand2 => I::FsCommand2,
            Action::RandomNumber => I::Random,
            Action::MbStringLength => I::MbStrLength,
            Action::CharToAscii => I::CharToAscii,
            Action::AsciiToChar => I::AsciiToChar,
            Action::GetTime => I::GetTime,
            Action::MbStringExtract => I::MbStrExtract,
            Action::MbCharToAscii => I::CharToAscii,
            Action::MbAsciiToChar => I::AsciiToChar,
            Action::Delete => I::Delete,
            Action::Delete2 => I::Delete2,
            Action::DefineLocal => I::DefineLocal,
            Action::CallFunction => I::CallFunction,
            Action::Return => I::Return,
            Action::Modulo => I::Mod,
            Action::NewObject => I::NewObject,
            Action::DefineLocal2 => I::DefineLocal2,
            Action::InitArray => I::InitArray,
            Action::InitObject => I::InitObject,
            Action::TypeOf => I::TypeOf,
            Action::TargetPath => I::TargetPath,
            Action::Enumerate => I::Enumerate,
            Action::Add2 => I::Add2,
            Action::Less2 => I::Less2,
            Action::Equals2 => I::Equals2,
            Action::ToNumber => I::ToNumber,
            Action::ToString => I::ToString,
            Action::PushDuplicate => I::Dup,
            Action::StackSwap => I::Swap,
            Action::GetMember => I::GetMember,
            Action::SetMember => I::SetMember(u32::MAX),
            Action::Increment => I::Inc,
            Action::Decrement => I::Dec,
            Action::CallMethod => I::CallMethod,
            Action::NewMethod => I::NewMethod,
            Action::InstanceOf => I::InstanceOf,
            Action::Enumerate2 => I::Enumerate2,
            Action::BitAnd => I::BitAnd,
            Action::BitOr => I::BitOr,
            Action::BitXor => I::BitXor,
            Action::BitLShift => I::Shl,
            Action::BitRShift => I::Shr,
            Action::BitURShift => I::Ushr,
            Action::StrictEquals => I::StrictEquals,
            Action::Greater => I::Greater,
            Action::StringGreater => I::StrGreater,
            Action::Extends => I::Extends,
            Action::Call => I::Call,
            Action::GotoFrame(f) => I::GotoFrame(f),
            Action::GetUrl { url, target } => I::GetUrl { url: self.s(url), target: self.s(target) },
            Action::StoreRegister(r) => I::StoreReg(r),
            Action::SetTarget(t) => I::SetTarget(self.s(t)),
            Action::GotoLabel(l) => I::GotoLabel(self.s(l)),
            Action::GetUrl2 { flags } => I::GetUrl2(flags),
            Action::GotoFrame2 { play, scene_bias } => I::GotoFrame2 { play, bias: scene_bias.unwrap_or(0) },
            _ => I::Nop,
        }
    }
}

/// Every AVM1 action name compiled by `compile_with` and `simple` (including
/// `"Unknown"`, which compiles to `Instr::Nop` as Flash Player does).
pub fn supported_actions() -> Vec<&'static str> {
    flint_swf::ALL_ACTION_NAMES.to_vec()
}

/// Compiles `data` (the bytes of `base`). `outside` gives the movie's bytes
/// from a file position to the end of the tag it is in.
pub fn compile(
    data: &[u8],
    base: BlockRef,
    version: u8,
    pool: Rc<[AvmStr]>,
    atoms: &mut Atoms,
    outside: &dyn Fn(u32) -> Option<Vec<u8>>,
) -> Code {
    compile_with(data, base, version, pool.clone(), atoms, outside, false)
        .unwrap_or_else(|| compile_with(data, base, version, pool, atoms, outside, true).unwrap())
}

/// `None` when the block needs its constants resolved as it runs.
fn compile_with(
    data: &[u8],
    base: BlockRef,
    version: u8,
    pool: Rc<[AvmStr]>,
    atoms: &mut Atoms,
    outside: &dyn Fn(u32) -> Option<Vec<u8>>,
    dynamic: bool,
) -> Option<Code> {
    let mut b = Builder {
        data,
        base,
        version,
        atoms,
        pools: BTreeMap::new(),
        initial_pool: pool,
        dynamic,
        left_block: false,
        raws: HashMap::new(),
        runs: Vec::new(),
        marks: BTreeMap::new(),
        pending: Vec::new(),
        targets: HashSet::new(),
        outside,
    };
    b.run(0);
    while let Some(t) = b.pending.pop() {
        if !b.raws.contains_key(&t) {
            b.run(t);
        }
    }
    if !dynamic && (b.left_block || b.pools.len() > 1) {
        return None;
    }
    // Lay out each run in decode order; boundary markers go before the
    // action at their offset, the first time a run reaches it.
    let mut instrs: Vec<Instr> = Vec::new();
    let mut offsets: Vec<u32> = Vec::new();
    let mut index_of: HashMap<u32, u32> = HashMap::new();
    let mut fix: Vec<(usize, u32)> = Vec::new();
    let mut emitted_marks: HashSet<u32> = HashSet::new();
    for (run, fall) in &b.runs {
        for off in run {
            if let Some(ms) = b.marks.get(off) {
                if emitted_marks.insert(*off) {
                    index_of.entry(*off).or_insert(instrs.len() as u32);
                    for m in ms {
                        instrs.push(m.clone());
                        offsets.push(*off);
                    }
                }
            }
            index_of.entry(*off).or_insert(instrs.len() as u32);
            let raw = &b.raws[off];
            let base_i = instrs.len();
            for ins in &raw.instrs {
                instrs.push(ins.clone());
                offsets.push(raw.off);
            }
            for (i, t) in &raw.jumps {
                fix.push((base_i + i, *t));
            }
        }
        if let Some(t) = fall {
            fix.push((instrs.len(), *t));
            instrs.push(Instr::Jump(0));
            offsets.push(u32::MAX);
        }
    }
    let end_index = instrs.len() as u32;
    instrs.push(Instr::End);
    offsets.push(data.len() as u32);
    for (i, t) in fix {
        let idx = index_of.get(&t).copied().unwrap_or(end_index);
        match &mut instrs[i] {
            Instr::Jump(x) | Instr::If(x) => *x = idx,
            Instr::WaitForFrame { skip_to, .. } | Instr::WaitForFrame2 { skip_to } => *skip_to = idx,
            _ => {}
        }
    }
    // Fuse constant-name reads with the push before them.
    let jump_targets: HashSet<u32> = instrs
        .iter()
        .filter_map(|i| match i {
            Instr::Jump(t) | Instr::If(t) => Some(*t),
            Instr::WaitForFrame { skip_to, .. } | Instr::WaitForFrame2 { skip_to } => Some(*skip_to),
            _ => None,
        })
        .collect();
    let mut ic = 0u32;
    let mut out: Vec<Instr> = Vec::with_capacity(instrs.len());
    let mut out_off: Vec<u32> = Vec::with_capacity(instrs.len());
    let mut remap: Vec<u32> = vec![0; instrs.len() + 1];
    let mut i = 0;
    while i < instrs.len() {
        remap[i] = out.len() as u32;
        let fusable = i + 1 < instrs.len() && !jump_targets.contains(&(i as u32 + 1)) && offsets[i + 1] != offsets[i];
        if fusable {
            if let Instr::Push(Value::String(s)) = &instrs[i] {
                let fused = match &instrs[i + 1] {
                    Instr::GetVar => Some(Instr::GetVarK(b.atoms.intern(s))),
                    Instr::GetMember => {
                        ic += 1;
                        Some(Instr::GetMemberK(b.atoms.intern(s), ic - 1))
                    }
                    Instr::CallMethod => Some(Instr::CallMethodK(b.atoms.intern(s))),
                    _ => None,
                };
                if let Some(f) = fused {
                    out.push(f);
                    out_off.push(offsets[i]);
                    remap[i + 1] = out.len() as u32 - 1;
                    i += 2;
                    continue;
                }
            }
        }
        let mut ins = instrs[i].clone();
        if let Instr::SetMember(slot) = &mut ins {
            *slot = ic;
            ic += 1;
        }
        out.push(ins);
        out_off.push(offsets[i]);
        i += 1;
    }
    remap[instrs.len()] = out.len() as u32;
    for ins in out.iter_mut() {
        match ins {
            Instr::Jump(t) | Instr::If(t) => *t = remap[*t as usize],
            Instr::WaitForFrame { skip_to, .. } | Instr::WaitForFrame2 { skip_to } => *skip_to = remap[*skip_to as usize],
            _ => {}
        }
    }
    Some(Code { instrs: out, offsets: out_off, ics: (0..ic).map(|_| Cell::new((0, 0, 0))).collect(), version })
}
