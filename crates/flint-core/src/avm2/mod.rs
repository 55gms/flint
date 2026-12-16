//! ActionScript 3 inside the player: the VM's host, the state the display
//! classes share, loading of ABCs and symbols, and garbage collection.
//!
//! In an AS3 movie the display tree's root node is the stage and the main
//! timeline its child. Containers keep their children in `Node::list`;
//! `Node::children` then only maps the depths a timeline placed things at.

mod bitmap;
mod display;
mod events;
mod frame;
mod geom;
mod graphics;
mod input;
mod media;
mod loader;
mod legacy;
mod net;
mod saves;
mod noise;
mod system;
mod text;
pub(crate) use input::{mouse_down, mouse_up, mouse_move, cursor, field_events, key};
pub(crate) use saves::flush;

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use flint_avm2::domain::{DomainId, PLAYER};
use flint_avm2::{Avm2, Avm2Error, ClassId, Cx, Host, NativeData, ObjRef, Pack, Res, Value};
use flint_avm1::Avm1Host;

use crate::avm::{EMPTY_SPRITE, unpack};
use crate::display::{ClipState, Node, NodeId, NodeKind};
use crate::library::{Character, CharacterId, SpriteDef};
use crate::{Player, Request};

pub const DECLS: Pack = Pack { decls: include_str!("decls.txt"), fns: &[], allocs: &[] };

pub fn packs() -> Vec<Pack> {
    vec![
        DECLS,
        events::PACK,
        display::PACK,
        graphics::PACK,
        bitmap::PACK,
        geom::PACK,
        text::PACK,
        media::PACK,
        loader::PACK,
        net::PACK,
        saves::PACK,
        system::PACK,
    ]
}

/// What ActionScript 3 keeps on a display node.
#[derive(Debug, Clone, Default)]
pub struct As3 {
    pub obj: Option<ObjRef>,
    pub legacy: bool,
    /// Made or put where it is by a script.
    pub by_script: bool,
    /// The next frame's update leaves it on the frame it is on.
    pub skip_next: bool,
    /// Its constructor has run.
    pub initialized: bool,
    /// Placed while its parent was not constructed: the parent's
    /// constructor constructs it.
    pub manual: bool,
    /// Its native constructor is constructing the children.
    pub constructing: bool,
    /// One of its frame scripts is running.
    pub executing: bool,
    /// The frame it is on has a script to run.
    pub pending: bool,
    pub queued_frame: u16,
    /// The frame whose script ran last (0: none).
    pub last_frame: u16,
    /// A goto a frame script asked for, with whether to play on.
    pub goto: Option<(u16, bool)>,
    pub scripts: Vec<(u16, ObjRef)>,
    pub mouse_off: bool,
    pub kids_off: bool,
    pub button_mode: bool,
    pub no_hand: bool,
    pub double: bool,
    pub hit_area: Option<NodeId>,
    /// A button's up, over, down and hit test states.
    pub states: [Option<NodeId>; 4],
    /// A Bitmap's BitmapData.
    pub bitmap: Option<ObjRef>,
    /// A Shape (a clip node without children).
    pub shape: bool,
    pub graphics: Option<ObjRef>,
    /// Stored on the display object because each transform read creates a wrapper.
    pub projection: Option<ObjRef>,
    /// A Loader's contentLoaderInfo.
    pub info: Option<ObjRef>,
}

impl As3 {
    fn trace(&self, out: &mut Vec<ObjRef>) {
        out.extend(self.obj);
        out.extend(self.bitmap);
        out.extend(self.graphics);
        out.extend(self.projection);
        out.extend(self.info);
        out.extend(self.scripts.iter().map(|x| x.1));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Enter,
    Construct,
    Scripts,
    Exit,
}

pub(crate) enum ScriptTag {
    Abc { lazy: bool, data: Rc<[u8]> },
    Symbols(Vec<(u16, String)>),
}

/// A movie: the main one (0) or one a Loader brought in.
pub(crate) struct Swf {
    pub domain: DomainId,
    pub version: u8,
    pub url: String,
    pub bytes_total: u32,
    pub bytes_loaded: u32,
    pub stream: Option<Box<loader::MovieStream>>,
    pub legacy: Option<Box<legacy::Movie>>,
    pub size: (f64, f64),
    pub fps: f64,
    /// DoABC and SymbolClass tags by frame; `ran` of them have run.
    pub tags: Vec<(u16, ScriptTag)>,
    pub ran: usize,
    pub params: Vec<(String, String)>,
    /// The LoaderInfo and the Loader.
    pub info: Option<ObjRef>,
    pub loader: Option<ObjRef>,
    pub root: Option<NodeId>,
    pub bytes: Option<Rc<[u8]>>,
}

impl Swf {
    pub fn new(domain: DomainId, version: u8) -> Swf {
        Swf {
            domain,
            version,
            url: String::new(),
            bytes_total: 0,
            bytes_loaded: 0,
            stream: None,
            legacy: None,
            size: (550.0, 400.0),
            fps: 24.0,
            tags: Vec::new(),
            ran: 0,
            params: Vec::new(),
            info: None,
            loader: None,
            root: None,
            bytes: None,
        }
    }
}

pub struct State {
    pub(crate) stage: NodeId,
    pub(crate) main: NodeId,
    pub(crate) stage_obj: Option<ObjRef>,
    /// The node the next display object allocated is for.
    pub(crate) adopt: Option<NodeId>,
    pub(crate) phase: Phase,
    /// Clips whose frame script was added while scripts ran.
    pub(crate) cleanup: Vec<NodeId>,
    /// Listeners of enterFrame, frameConstructed, exitFrame and render.
    pub(crate) broadcast: [Vec<ObjRef>; 4],
    /// Clips off the stage, which run on all the same.
    pub(crate) orphans: Vec<NodeId>,
    pub(crate) swfs: Vec<Swf>,
    pub(crate) symbols: HashMap<ClassId, CharacterId>,
    pub(crate) classes: HashMap<CharacterId, ClassId>,
    pub(crate) timers: Vec<system::Timer>,
    pub(crate) next_timer: u32,
    /// Nodes the running collection has come to.
    seen: HashSet<NodeId>,
    /// An interpreter collection kept nodes alive until the frame can sweep them.
    sweep_pending: bool,
    /// Nodes taken off the stage since the last collection.
    pub(crate) detached: usize,
    pub(crate) input: input::Input,
    pub(crate) bitmaps: bitmap::Ids,
    pub(crate) media: media::Media,
    pub(crate) net: net::Net,
    pub(crate) render_asked: bool,
    /// The root LoaderInfo's events fired so far: 1 init, 2 complete.
    info_state: u8,
    info_bytes: usize,
    /// A focused object that is not a text field.
    pub(crate) focus: Option<NodeId>,
    pub(crate) frame_rate: Option<f64>,
    pub(crate) scale_mode: String,
    pub(crate) align: String,
}

impl State {
    pub(crate) fn new() -> State {
        let none = NodeId { index: u32::MAX, generation: 0 };
        State {
            stage: none,
            main: none,
            stage_obj: None,
            adopt: None,
            phase: Phase::Idle,
            cleanup: Vec::new(),
            broadcast: Default::default(),
            orphans: Vec::new(),
            swfs: vec![Swf::new(DomainId(0), 9)],
            symbols: HashMap::new(),
            classes: HashMap::new(),
            timers: Vec::new(),
            next_timer: 1,
            seen: HashSet::new(),
            sweep_pending: false,
            detached: 0,
            input: Default::default(),
            bitmaps: Default::default(),
            media: Default::default(),
            net: Default::default(),
            render_asked: false,
            info_state: 0,
            info_bytes: 0,
            focus: None,
            frame_rate: None,
            scale_mode: "showAll".into(),
            align: String::new(),
        }
    }
}

/// The player behind a native's context.
#[inline]
pub(crate) fn pl<'a>(cx: &'a mut Cx) -> &'a mut Player {
    cx.host.as_any().downcast_mut::<Player>().expect("host")
}

#[inline]
pub(crate) fn st<'a>(cx: &'a mut Cx) -> &'a mut State {
    pl(cx).as3.as_mut().expect("as3")
}

/// The node of a display object.
pub(crate) fn node_of(cx: &Cx, v: &Value) -> Option<NodeId> {
    match cx.avm.heap.get(v.obj()?).native {
        NativeData::Display(id) => Some(unpack(id)),
        _ => None,
    }
}

/// The same of a native's `this`.
pub(crate) fn me(cx: &mut Cx, v: &Value) -> Res<NodeId> {
    match node_of(cx, v) {
        Some(n) => Ok(n),
        None => Err(cx.null_error(&Value::Null)),
    }
}

impl Player {
    pub(crate) fn a3(&self, id: NodeId) -> Option<&As3> {
        self.tree.get(id)?.script.as3.as_deref()
    }

    pub(crate) fn a3m(&mut self, id: NodeId) -> Option<&mut As3> {
        Some(self.tree.get_mut(id)?.script.as3.get_or_insert_with(Default::default))
    }

    pub(crate) fn obj(&self, id: NodeId) -> Option<ObjRef> {
        self.a3(id)?.obj
    }

    pub(crate) fn clip(&self, id: NodeId) -> Option<ClipState> {
        match self.tree.get(id)?.kind {
            NodeKind::Clip(c) => Some(c),
            _ => None,
        }
    }

    pub(crate) fn on_stage(&self, id: NodeId) -> bool {
        let Some(s) = self.as3.as_ref().map(|s| s.stage) else {
            return false;
        };
        let mut cur = Some(id);
        while let Some(c) = cur {
            if c == s {
                return true;
            }
            cur = self.tree.get(c).and_then(|n| n.parent);
        }
        false
    }

    /// The movie's number a node's character is from.
    pub(crate) fn swf_of(&self, id: NodeId) -> usize {
        let c = self.tree.get(id).map_or(0, |n| n.kind.character());
        let i = (c >> 16) as usize;
        if i < self.as3.as_ref().map_or(1, |s| s.swfs.len()) { i } else { 0 }
    }

    pub(crate) fn swf_version_of(&self, id: NodeId) -> u8 {
        let i = self.swf_of(id);
        self.as3.as_ref().and_then(|s| s.swfs.get(i)).map_or(10, |s| s.version)
    }

    /// The topmost loaded movie's root above (or at) a node.
    pub(crate) fn root_of(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = Some(id);
        while let Some(c) = cur {
            let n = self.tree.get(c)?;
            if let NodeKind::Clip(s) = n.kind {
                if s.sprite & 0xFFFF == 0 {
                    return Some(c);
                }
            }
            if n.parent.is_none() && Some(c) == self.as3.as_ref().map(|s| s.stage) {
                return Some(c);
            }
            cur = n.parent;
        }
        None
    }

    pub(crate) fn sprite_with<R>(&self, sprite: CharacterId, f: impl FnOnce(&SpriteDef) -> R) -> Option<R> {
        if sprite == 0 {
            return Some(f(&self.root));
        }
        match self.library.get(sprite) {
            Some(Character::Sprite(s)) => Some(f(s)),
            _ => None,
        }
    }

    /// Runs scripts. Nothing happens when they are running already.
    pub(crate) fn with_vm<R>(&mut self, f: impl FnOnce(&mut Cx) -> R) -> Option<R> {
        let mut avm = self.vm2.take()?;
        let mut cx = Cx { avm: &mut avm, host: self };
        cx.arm();
        let r = f(&mut cx);
        cx.avm.roots.clear();
        self.vm2 = Some(avm);
        Some(r)
    }

    /// The AS3 engine, for tools and the profiler.
    pub fn avm2(&mut self) -> Option<&mut Avm2> {
        self.vm2.as_deref_mut()
    }
}

impl Host for Player {
    fn trace(&mut self, s: &str) {
        self.requests.push(Request::Trace(s.to_string()));
    }
    fn now_ms(&mut self) -> f64 {
        self.script_clock().floor()
    }
    fn date_ms(&mut self) -> f64 {
        self.config.epoch_ms + self.script_clock()
    }
    fn tz_offset(&mut self, _: f64) -> f64 {
        self.config.tz_offset_min
    }
    fn random(&mut self) -> f64 {
        Avm1Host::random(self)
    }
    fn wall_ms(&mut self) -> f64 {
        match self.config.wall_clock {
            Some(f) => f(),
            None => self.clock_ms,
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }

    fn roots(&mut self, out: &mut Vec<ObjRef>) {
        let Some(s) = self.as3.as_mut() else {
            return;
        };
        s.seen.clear();
        out.extend(s.stage_obj);
        out.extend(s.swfs[0].info);
        for t in &s.timers {
            t.trace(out);
        }
        s.media.trace(out);
        s.net.trace(out);
    }

    fn active_roots(&mut self, out: &mut Vec<ObjRef>) {
        // A long-running script can collect between two steps of the same
        // display traversal. Detached clips still advance until the player
        // sweeps the tree. Keep their AS3 objects valid for that entire interval.
        let Some(s) = self.as3.as_mut() else { return };
        s.sweep_pending = true;
        for id in self.tree.ids() {
            if let Some(a) = self.tree.get(id).and_then(|n| n.script.as3.as_deref()) {
                a.trace(out);
            }
        }
    }

    fn allocated(&mut self, obj: ObjRef, id: u64) {
        if let Some(a) = self.a3m(unpack(id)) {
            a.obj = Some(obj);
        }
    }

    /// A display object keeps its whole tree: its parents, their children
    /// and everything those nodes refer to.
    fn visit(&mut self, native: &NativeData, out: &mut Vec<ObjRef>) {
        let NativeData::Display(id) = native else {
            return;
        };
        let Some(s) = self.as3.as_mut() else {
            return;
        };
        let mut work = vec![unpack(*id)];
        while let Some(n) = work.pop() {
            if s.seen.contains(&n) {
                continue;
            }
            let Some(node) = self.tree.get(n) else {
                continue;
            };
            s.seen.insert(n);
            work.extend(node.parent);
            work.extend(node.kids());
            work.extend(node.children.values());
            work.extend(node.script.masked_by);
            if let Some(a) = &node.script.as3 {
                work.extend(a.hit_area);
                work.extend(a.states.iter().flatten());
                a.trace(out);
            }
        }
    }
}

/// Reports an error nothing caught. Timeouts and runaway recursion share
/// AVM1's kinds: the page shows a stalled script, and only logs the rest.
pub(crate) fn report(cx: &mut Cx, e: &Avm2Error) {
    let message = cx.describe_error(e);
    let kind = match e {
        Avm2Error::Timeout => "script-timeout",
        Avm2Error::RecursionLimit => "script-recursion",
        Avm2Error::Thrown(_) => "as3",
    };
    if cx.avm.console_errors < 200 {
        cx.avm.console_errors += 1;
        pl(cx).requests.push(Request::Error { kind: kind.into(), message });
    }
}

/// Keeps values alive while `f` runs scripts.
pub(crate) fn rooted<R>(cx: &mut Cx, vs: &[&Value], f: impl FnOnce(&mut Cx) -> R) -> R {
    let n = cx.avm.roots.len();
    cx.avm.roots.extend(vs.iter().filter_map(|v| v.obj()));
    let r = f(cx);
    cx.avm.roots.truncate(n);
    r
}

/// Sets the VM up and puts the stage and the main timeline in place.
fn boot(p: &mut Player) {
    let mut avm = Box::new(Avm2::new(&packs()));
    let version = p.version();
    avm.swf_version = version;
    if let Some((rec, secs)) = p.script_limits {
        if rec > 0 {
            avm.max_depth = rec as u32;
        }
        if secs > 0 {
            avm.time_limit_ms = secs as f64 * 1000.0;
        }
    }
    let domain = avm.new_domain(Some(PLAYER));
    avm.current_domain = domain;
    let stage = p.tree.root();
    if let Some(n) = p.tree.get_mut(stage) {
        n.kind = NodeKind::Clip(ClipState { sprite: EMPTY_SPRITE, frame: 1, playing: false });
        n.list = Some(Vec::new());
        n.name = None;
    }
    let mut node = Node::new(NodeKind::Clip(ClipState { sprite: 0, frame: 0, playing: true }), 0);
    node.list = Some(Vec::new());
    node.name = Some("root1".into());
    node.script.as3 = Some(Box::default());
    let main = p.tree.add_orphan(node);
    p.tree.link(stage, main, 0);
    let url = p.shown_url();
    let size = Avm1Host::stage_size(p);
    let (total, fps) = p.header.as_ref().map_or((0, 24.0), |h| (h.uncompressed_len as u32, h.frame_rate as f64));
    let s = p.as3.as_mut().expect("as3");
    s.stage = stage;
    s.main = main;
    let w = &mut s.swfs[0];
    w.domain = domain;
    w.version = version;
    w.bytes_total = total;
    w.size = size;
    w.fps = fps;
    w.root = Some(main);
    if let Some((_, q)) = url.split_once('?') {
        w.params = net::parse_query(q);
    }
    for (k, v) in &p.config.params {
        w.params.push((k.clone(), v.clone()));
    }
    w.url = url;
    p.vm2 = Some(avm);
    p.with_vm(|cx| {
        st(cx).adopt = Some(stage);
        let c = cx.avm.native_class("Stage");
        if let Ok(v) = cx.allocate(c) {
            st(cx).stage_obj = v.obj();
        }
        net::new_info(cx, 0);
    });
}

pub(crate) fn start(p: &mut Player) {
    boot(p);
    p.started = true;
    p.with_vm(frame::run);
    after_frame(p);
}

pub(crate) fn run_frame(p: &mut Player) {
    p.with_vm(frame::run);
    input::refresh(p);
    after_frame(p);
}

fn after_frame(p: &mut Player) {
    root_info_events(p);
    if std::mem::take(&mut p.as3.as_mut().expect("as3").render_asked) {
        p.with_vm(|cx| events::broadcast(cx, 3));
    }
    p.update_audio();
    if let Some(f) = p.focused_field() {
        if p.on_stage(f) {
            p.tree.mark_dirty(f);
        } else {
            p.focus = None;
        }
    }
    p.end_frame();
    collect(p, false);
}

/// The main movie's LoaderInfo: progress while the file comes in, init
/// after the first frame, then complete.
fn root_info_events(p: &mut Player) {
    let s = p.as3.as_mut().expect("as3");
    let done = p.complete;
    if s.info_state >= 2 {
        return;
    }
    let first = s.info_state == 0;
    let bytes = p.decoder.bytes_in();
    let moved = bytes != s.info_bytes;
    s.info_bytes = bytes;
    s.info_state = if done { 2 } else { 1 };
    let Some(info) = s.swfs[0].info else {
        return;
    };
    let total = s.swfs[0].bytes_total as f64;
    let info = Value::Obj(info);
    p.with_vm(|cx| {
        if first {
            events::fire(cx, &info, "Event", "init", &[]);
        }
        if moved || done {
            let b = if done { total } else { (bytes as f64).min(total) };
            let a = [false.into(), false.into(), b.into(), total.into()];
            events::fire(cx, &info, "ProgressEvent", "progress", &a);
        }
        if done {
            events::fire(cx, &info, "Event", "complete", &[]);
        }
    });
}

/// Frees what neither scripts nor the stage refer to.
pub(crate) fn collect(p: &mut Player, force: bool) {
    let detached = p.as3.as_ref().map_or(0, |s| s.detached);
    let heavy = p.as3.as_ref().is_some_and(|s| s.sweep_pending || s.bitmaps.grown());
    let Some(mut avm) = p.vm2.take() else {
        return;
    };
    if !(force || detached > 4000 || heavy || avm.heap.len() > 30_000 && avm.heap.should_collect()) {
        p.vm2 = Some(avm);
        return;
    }
    avm.collect(p);
    let mut s = p.as3.take().expect("as3");
    s.sweep_pending = false;
    s.detached = 0;
    for l in &mut s.broadcast {
        l.retain(|o| avm.heap.try_get(*o).is_some());
    }
    let dead: Vec<NodeId> = p.tree.ids().filter(|id| !s.seen.contains(id)).collect();
    for id in dead {
        // A node without an object goes with the tree it is in, all of
        // which is unseen.
        p.tree.free_one(id);
    }
    for w in s.swfs.iter_mut().skip(1) {
        if w.loader.is_some_and(|o| avm.heap.try_get(o).is_none()) {
            w.loader = None;
            w.info = None;
            w.bytes = None;
            w.stream = None;
        }
        if w.root.is_some_and(|r| !s.seen.contains(&r)) {
            w.legacy = None;
            w.root = None;
        }
    }
    s.seen.clear();
    let tree = &p.tree;
    s.orphans.retain(|o| tree.get(*o).is_some_and(|n| n.parent.is_none()));
    bitmap::sweep(p, &mut s, &avm);
    p.as3 = Some(s);
    p.vm2 = Some(avm);
}

pub(crate) fn run_timers(p: &mut Player) {
    net::finish(p);
    legacy::each(p, legacy::timers);
    p.with_vm(|cx| {
        system::run_timers(cx);
        media::run_complete(cx);
    });
}

/// Files a DoABC or SymbolClass tag of a movie under its frame.
pub(crate) fn script_tag(p: &mut Player, swf: usize, frame: u16, tag: &flint_swf::Tag) {
    let Some(s) = p.as3.as_mut() else {
        return;
    };
    let v = s.swfs[swf].version;
    let t = match tag {
        flint_swf::Tag::DoAbc { lazy, data, .. } => ScriptTag::Abc { lazy: *lazy, data: Rc::from(*data) },
        flint_swf::Tag::SymbolClass(l) => ScriptTag::Symbols(l.iter().map(|(i, n)| (*i, n.decode(v).into_owned())).collect()),
        _ => return,
    };
    s.swfs[swf].tags.push((frame, t));
}

/// Runs a movie's ABC and symbol tags up to a frame.
pub(crate) fn run_tags(cx: &mut Cx, swf: usize, frame: u16) {
    loop {
        let w = &mut st(cx).swfs[swf];
        let domain = w.domain;
        let Some((f, _)) = w.tags.get(w.ran) else {
            return;
        };
        if *f > frame {
            return;
        }
        let i = w.ran;
        w.ran += 1;
        let t = std::mem::replace(&mut w.tags[i].1, ScriptTag::Symbols(Vec::new()));
        match t {
            ScriptTag::Abc { lazy, data } => match cx.avm.load_abc(data, domain) {
                Ok(Some(s)) if !lazy => {
                    if let Err(e) = cx.script_global(s) {
                        report(cx, &e);
                    }
                }
                Ok(_) => {}
                Err(e) => pl(cx).requests.push(Request::Error { kind: "as3".into(), message: format!("bad ABC: {e}") }),
            },
            ScriptTag::Symbols(l) => {
                for (id, name) in l {
                    let c = (swf as u32) << 16 | id as u32;
                    match cx.definition(domain, &name) {
                        Ok(Some(v)) => {
                            if let Some(k) = cx.avm.as_class(&v) {
                                let s = st(cx);
                                s.symbols.entry(k).or_insert(c);
                                s.classes.insert(c, k);
                                bitmap::preload(cx, c);
                            }
                        }
                        Ok(None) => cx.trace(&format!("SymbolClass: no class {name}")),
                        Err(e) => report(cx, &e),
                    }
                }
            }
        }
    }
}
