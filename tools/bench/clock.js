// A driven clock for replays, put in the page before anything else runs
// (play.mjs). Date, performance.now and requestAnimationFrame stand still
// until play.mjs advances them, so both players get the same time steps
// and, as the Ruffle the bench uses seeds its random numbers from Date,
// the same random numbers on every run. Timers (setTimeout) stay real:
// only page code uses them. Image and audio decoding also take real time;
// the clock waits for them.
(() => {
  const T0 = 1262304000000; // flint_core::BENCH_SEED
  const STEP = 1000 / 64; // an exact binary fraction, so sums do not drift
  const RealDate = Date;
  const realRaf = window.requestAnimationFrame.bind(window);
  let now = 0;
  let next = 1;
  let queue = new Map();
  let pending = 0;
  class FakeDate extends RealDate {
    constructor(...a) {
      if (a.length) super(...a);
      else super(T0 + now);
    }
    static now() {
      return Math.floor(T0 + now);
    }
  }
  window.Date = FakeDate;
  performance.now = () => now;
  window.requestAnimationFrame = (f) => {
    queue.set(next, f);
    return next++;
  };
  window.cancelAnimationFrame = (id) => queue.delete(id);
  const track = (p) => {
    pending++;
    const done = () => pending--;
    p.then(done, done);
    return p;
  };
  const bitmap = window.createImageBitmap.bind(window);
  window.createImageBitmap = (...a) => track(bitmap(...a));
  const proto = window.BaseAudioContext.prototype;
  const decode = proto.decodeAudioData;
  proto.decodeAudioData = function (...a) {
    return track(decode.apply(this, a));
  };
  const channel = new MessageChannel();
  let wake = null;
  channel.port1.onmessage = () => wake && wake();
  // A task boundary: decoded images, promises and messages get their turn.
  const yieldTask = () => new Promise((r) => ((wake = r), channel.port2.postMessage(0)));
  const settle = async () => {
    await yieldTask();
    while (pending > 0) await new Promise((r) => setTimeout(r, 1));
    await yieldTask();
  };
  const fire = () => {
    const q = queue;
    queue = new Map();
    for (const f of q.values()) f(now);
  };
  window.__clock = {
    now: () => now,
    // Runs callbacks without letting time pass, until `ready` holds.
    async idle(ready) {
      while (!(await ready())) {
        fire();
        await new Promise((r) => setTimeout(r, 5));
      }
      await settle();
    },
    // Jumps ahead in one step (Ruffle runs a movie's first frame one
    // frame's time after loading; Flint runs it at once).
    async skip(ms) {
      now += ms;
      fire();
      await settle();
    },
    // Advances to `t` ms after the start, a 64th of a second at a time.
    async to(t) {
      while (now + STEP <= t) {
        now += STEP;
        fire();
        await settle();
      }
    },
    // Lets the browser put the last frame on screen.
    present: () => new Promise((r) => realRaf(() => realRaf(() => setTimeout(r, 0)))),
  };
})();
