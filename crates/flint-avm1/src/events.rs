//! Host events to queued actions, timers and the questions the player asks
//! between frames (does this clip take mouse input?).

use crate::object::Kind;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Broadcaster, HostEvent, Queued, Timer};

/// Handler names that make a clip act as a button.
pub const BUTTON_HANDLERS: [&str; 7] = ["onPress", "onRelease", "onReleaseOutside", "onRollOver", "onRollOut", "onDragOver", "onDragOut"];

impl Avm1 {
    /// Moves the host's pending events into the action queues.
    pub fn pull(&mut self, host: &mut dyn Avm1Host) {
        let events = host.take_events();
        for e in events {
            self.event(host, e);
        }
    }

    fn event(&mut self, host: &mut dyn Avm1Host, e: HostEvent) {
        match e {
            HostEvent::Created { clip, init, construct } => {
                let _ = self.clip_object(host, clip);
                for b in init {
                    self.construct_queue.push_back(Queued::Block { clip, block: b, unload: false });
                }
                let ctor = host.symbol_name(clip).and_then(|n| self.registered_class(&n, host.version_of(clip)));
                self.construct_queue.push_back(Queued::Construct { clip, ctor, events: construct });
            }
            HostEvent::InitAction { clip, block } => {
                self.construct_queue.push_back(Queued::Block { clip, block, unload: false });
            }
            HostEvent::Blocks { clip, blocks, unload } => {
                for b in blocks {
                    self.queue.push_back(Queued::Block { clip, block: b, unload });
                }
            }
            HostEvent::Method { clip, name, args, unload } => {
                let name = self.intern(name);
                self.queue.push_back(Queued::Method { clip, name, args, unload });
            }
            HostEvent::Broadcast { to, name, args } => {
                let o = match to {
                    Broadcaster::Key => self.key,
                    Broadcaster::Mouse => self.mouse,
                    Broadcaster::Stage => self.stage,
                    Broadcaster::Selection => self.selection,
                };
                let mut all = vec![Value::str(name)];
                all.extend(args);
                if let Ok(f) = self.get_str(host, o, "broadcastMessage") {
                    self.queue.push_back(Queued::Call { f, this: Value::Object(o), args: all });
                }
            }
        }
    }

    /// Runs everything queued (host events included) to completion.
    pub fn run_all(&mut self, host: &mut dyn Avm1Host) {
        self.run_queue(host);
    }

    /// True when the clip's object (or its class) defines a button handler
    /// and `enabled` is not false: the clip then takes mouse focus like a
    /// button.
    pub fn clip_is_button(&mut self, d: crate::DisplayId) -> bool {
        let Some(&o) = self.clip_objects.get(&d) else {
            return false;
        };
        let mut any = false;
        for n in BUTTON_HANDLERS {
            let a = self.intern(n);
            if let Ok(Some(v)) = self.get_opt_quiet(o, a) {
                if self.is_function(&v) {
                    any = true;
                    break;
                }
            }
        }
        if !any {
            return false;
        }
        let a = self.intern("enabled");
        !matches!(self.get_opt_quiet(o, a), Ok(Some(Value::Bool(false))))
    }

    /// The clip a clip's `hitArea` property names, if it names one.
    pub fn clip_hit_area(&mut self, d: crate::DisplayId) -> Option<crate::DisplayId> {
        match self.clip_prop(d, "hitArea")? {
            Value::Object(o) => self.clip_id(o),
            _ => None,
        }
    }

    /// A property of a clip's object, if the object exists.
    pub fn clip_prop(&mut self, d: crate::DisplayId, name: &str) -> Option<Value> {
        let o = *self.clip_objects.get(&d)?;
        let a = self.intern(name);
        self.get_opt_quiet(o, a).ok().flatten()
    }

    /// A property lookup that never runs getters (safe between frames).
    fn get_opt_quiet(&mut self, obj: flint_heap::ObjRef, a: flint_heap::Atom) -> crate::Res<Option<Value>> {
        let ci = self.ci();
        let mut cur = Some(obj);
        let mut n = 0;
        while let Some(c) = cur {
            n += 1;
            if n > 256 {
                break;
            }
            let o = self.heap.get(c);
            if let Some(i) = o.props.find(&self.shapes, &self.atoms, a, ci) {
                let p = o.props.slot(i).unwrap();
                if p.accessor.is_some() {
                    return Ok(None);
                }
                return Ok(Some(p.value.clone()));
            }
            cur = o.proto;
        }
        Ok(None)
    }

    /// Fires due setInterval/setTimeout callbacks once each, in creation
    /// order (missed ticks are skipped, as in Flash Player).
    pub fn run_timers(&mut self, host: &mut dyn Avm1Host) {
        if self.timers.is_empty() {
            return;
        }
        let now = host.now_ms();
        let mut due: Vec<u32> = self.timers.iter().filter(|t| t.next <= now).map(|t| t.id).collect();
        due.sort_unstable();
        for id in due {
            let Some(t) = self.timers.iter().find(|t| t.id == id) else {
                continue;
            };
            let (f, this, method, args, once) = (t.f.clone(), t.this.clone(), t.method, t.args.clone(), t.once);
            if let Some(m) = method {
                // A method timer on a removed clip cancels itself.
                if let Value::Object(o) = &this {
                    if let Kind::Clip(d) = self.heap.get(*o).kind {
                        if !host.alive(d) {
                            self.timers.retain(|t| t.id != id);
                            continue;
                        }
                    }
                    let o = *o;
                    self.call_handler(host, o, m, &args);
                }
            } else {
                let root = host.root_clip();
                let _ = root;
                self.call_top(host, f, Value::Undefined, &args);
            }
            self.run_queue(host);
            if once {
                self.timers.retain(|t| t.id != id);
            } else if let Some(t) = self.timers.iter_mut().find(|t| t.id == id) {
                let next = t.next + t.interval;
                t.next = if next < now { now + t.interval } else { next };
            }
        }
    }

    /// onSoundComplete for the Sound objects whose instances ended.
    pub fn run_sound_complete(&mut self, host: &mut dyn Avm1Host) {
        let done = host.finished_sounds();
        if done.is_empty() {
            return;
        }
        let name = self.intern("onSoundComplete");
        for id in done {
            let Some(o) = self.sounds.remove(&id) else {
                continue;
            };
            self.call_handler(host, o, name, &[]);
            self.run_queue(host);
        }
    }

    /// Adds a timer; returns its id.
    pub fn add_timer(&mut self, mut t: Timer) -> u32 {
        t.id = self.next_timer;
        self.next_timer += 1;
        let id = t.id;
        self.timers.push(t);
        id
    }
}
