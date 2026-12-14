//! An AVM1Movie is opaque to AS3. Its clips live in the same display tree
//! and use the same renderer, but the AVM1 host sees the loaded movie as
//! _level0, with its own VM, execution order, input state and load queue.

use super::Swf;
use crate::Player;
use crate::avm::Loads;
use crate::display::{NodeId, NodeKind};
use crate::events::Drag;
use crate::frame::InitActions;
use crate::library::Character;
use flint_avm1::Avm1;
use flint_swf::Header;
use std::mem::{swap, take};
use std::rc::Rc;

pub(crate) struct Movie {
    vm: Option<Box<Avm1>>,
    header: Option<Header>,
    exec: Vec<NodeId>,
    pub init: InitActions,
    pub loads: Loads,
    hover: Option<NodeId>,
    pressed: Option<NodeId>,
    focus: Option<NodeId>,
    selecting: bool,
    drag: Option<Drag>,
    pub complete: bool,
}

impl Movie {
    pub fn new(header: Header) -> Self {
        Self {
            vm: Some(Box::new(Avm1::new())),
            header: Some(header),
            exec: Vec::new(),
            init: InitActions::default(),
            loads: Loads::default(),
            hover: None,
            pressed: None,
            focus: None,
            selecting: false,
            drag: None,
            complete: false,
        }
    }

    fn exchange(&mut self, p: &mut Player) {
        swap(&mut self.vm, &mut p.avm);
        swap(&mut self.header, &mut p.header);
        swap(&mut self.exec, &mut p.exec);
        swap(&mut self.init, &mut p.init);
        swap(&mut self.loads, &mut p.loads);
        swap(&mut self.hover, &mut p.hover);
        swap(&mut self.pressed, &mut p.pressed);
        swap(&mut self.focus, &mut p.focus);
        swap(&mut self.selecting, &mut p.selecting);
        swap(&mut self.drag, &mut p.drag);
        swap(&mut self.complete, &mut p.complete);
    }
}

/// AVM1 calls are synchronous. Restore the stage before dispatching any AS3
/// event, including LoaderInfo.init and the next frame broadcast.
fn run(p: &mut Player, i: usize, f: impl FnOnce(&mut Player)) {
    let Some(root) = p.as3.as_ref().and_then(|s| s.swfs.get(i)).and_then(|w| w.root) else {
        return;
    };
    let Some(NodeKind::Clip(c)) = p.tree.get(root).map(|n| n.kind) else {
        return;
    };
    let base = (i as u32) << 16;
    if c.sprite != base {
        return;
    }
    let Some(mut timeline) = p.library.take_sprite(base) else {
        return;
    };
    let mut state = p.as3.take().expect("AS3 host");
    let Swf {
        legacy,
        url,
        bytes_loaded,
        ..
    } = &mut state.swfs[i];
    p.legacy_bytes = Some(*bytes_loaded as usize);
    let child = legacy.as_mut().expect("AVM1 movie");
    let stage_mouse = p.mouse;
    if let Some(inv) = p
        .tree
        .get(root)
        .and_then(|n| n.parent)
        .and_then(|id| p.world_matrix(id).invert())
    {
        let (x, y) = inv.apply(stage_mouse.0 * 20., stage_mouse.1 * 20.);
        p.mouse = (x / 20., y / 20.);
    }
    let node = p.tree.get_mut(root).expect("loaded clip");
    let parent = node.parent.take();
    if let NodeKind::Clip(c) = &mut node.kind {
        c.sprite = 0;
    }
    let stage = p.tree.replace_root(root);
    let events = take(&mut p.script_events);
    let old_base = std::mem::replace(&mut p.library.base, base);
    let old_url = std::mem::replace(&mut p.config.movie_url, url.clone());
    swap(Rc::make_mut(&mut timeline), &mut p.root);
    child.exchange(p);
    // Request numbers are shared with the enclosing page.
    p.loads.next = state.net.next.wrapping_add(1);
    f(p);
    state.net.next = p.loads.next.wrapping_sub(1);
    child.exchange(p);
    swap(Rc::make_mut(&mut timeline), &mut p.root);
    p.legacy_bytes = None;
    p.config.movie_url = old_url;
    p.mouse = stage_mouse;
    p.library.base = old_base;
    p.library.insert(base, Character::Sprite(timeline));
    p.script_events = events;
    p.tree.replace_root(stage);
    if let Some(node) = p.tree.get_mut(root) {
        node.parent = parent;
        if let NodeKind::Clip(c) = &mut node.kind {
            c.sprite = base;
        }
    }
    p.tree.mark_dirty(root);
    if let Some(q) = parent {
        p.tree.unsettle(q);
    }
    p.as3 = Some(state);
}

pub fn flush(p: &mut Player, id: NodeId) {
    let i = p.swf_of(id);
    if p.as3.as_ref().is_some_and(|s| s.swfs[i].legacy.is_some()) {
        run(p, i, Player::flush_shared_objects);
    }
}

pub fn frame(p: &mut Player, id: NodeId) {
    let i = p.swf_of(id);
    if !p.as3.as_ref().is_some_and(|s| s.swfs[i].legacy.is_some()) {
        return;
    }
    run(p, i, |p| {
        if p.exec.is_empty() {
            p.start();
        } else {
            p.run_frame();
        }
    });
}

/// Sound instance numbers are shared by the player. AVM1 must not consume
/// another movie's onSoundComplete or an AS3 channel's soundComplete.
pub fn timers(p: &mut Player) {
    let Some(vm) = p.avm.as_ref() else { return };
    let (ours, mut others): (Vec<_>, Vec<_>) = take(&mut p.audio.finished)
        .into_iter()
        .partition(|id| vm.sounds.contains_key(id));
    p.audio.finished = ours;
    p.run_timers();
    others.append(&mut p.audio.finished);
    p.audio.finished = others;
}

pub fn each(p: &mut Player, f: impl Fn(&mut Player)) {
    let Some(s) = p.as3.as_ref() else { return };
    let movies: Vec<_> = s
        .swfs
        .iter()
        .enumerate()
        .filter_map(|(i, w)| (w.legacy.is_some() && w.root.is_some_and(|r| p.on_stage(r))).then_some(i))
        .collect();
    for i in movies {
        run(p, i, &f);
    }
}
