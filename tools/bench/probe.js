// Shared frame, first-frame and memory probe injected identically into Flint,
// Ruffle and WAFlash via page.addInitScript (Plan 6 Task 1).
(() => {
  if (window.__flintProbe) return;

  const t0 = performance.now();
  let drewThisRaf = false;
  let primaryCanvas = null;
  let firstFrameMs = null;
  const frames = [];
  const wasmMemories = new Set();

  // Track every WebAssembly.Memory created directly or exported from an instance.
  const OrigMemory = WebAssembly.Memory;
  function TrackedMemory(desc) {
    const m = new OrigMemory(desc);
    wasmMemories.add(m);
    return m;
  }
  TrackedMemory.prototype = OrigMemory.prototype;
  Object.setPrototypeOf(TrackedMemory, OrigMemory);
  WebAssembly.Memory = TrackedMemory;

  function recordInstance(inst) {
    const exp = inst?.exports;
    if (!exp) return;
    for (const k of Object.keys(exp)) {
      if (exp[k] instanceof OrigMemory) wasmMemories.add(exp[k]);
    }
  }

  const origInst = WebAssembly.instantiate.bind(WebAssembly);
  WebAssembly.instantiate = (...args) =>
    origInst(...args).then((res) => {
      recordInstance(res?.instance || res);
      return res;
    });

  if (WebAssembly.instantiateStreaming) {
    const origStream = WebAssembly.instantiateStreaming.bind(WebAssembly);
    WebAssembly.instantiateStreaming = (...args) =>
      origStream(...args).then((res) => {
        recordInstance(res?.instance || res);
        return res;
      });
  }

  // Wrap canvas draw calls to observe real frame draws without relying on player stats.
  const DRAW_METHODS = ["drawArrays", "drawElements", "drawImage", "putImageData"];
  const wrappedCtx = new WeakSet();
  const origGetContext = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (type, attrs) {
    const ctx = origGetContext.call(this, type, attrs);
    if (ctx && !wrappedCtx.has(ctx)) {
      wrappedCtx.add(ctx);
      if (this.width >= 64 || this.height >= 64 || !primaryCanvas) {
        primaryCanvas = this;
      }
      for (const name of DRAW_METHODS) {
        if (typeof ctx[name] === "function") {
          const orig = ctx[name];
          ctx[name] = function (...a) {
            drewThisRaf = true;
            if (!primaryCanvas || (this.canvas && this.canvas.width * this.canvas.height > primaryCanvas.width * primaryCanvas.height)) {
              primaryCanvas = this.canvas || primaryCanvas;
            }
            return orig.apply(this, a);
          };
        }
      }
    }
    return ctx;
  };

  // Sample 32x32 via an offscreen 2D canvas to detect the first non-solid frame.
  let sampleCanvas = null;
  let sampleCtx = null;
  function isNonSolid(canvas) {
    if (!canvas || !canvas.width || !canvas.height) return false;
    try {
      if (!sampleCanvas) {
        sampleCanvas = document.createElement("canvas");
        sampleCanvas.width = 32;
        sampleCanvas.height = 32;
        sampleCtx = origGetContext.call(sampleCanvas, "2d", { willReadFrequently: true });
      }
      if (!sampleCtx) return false;
      sampleCtx.clearRect(0, 0, 32, 32);
      sampleCtx.drawImage(canvas, 0, 0, 32, 32);
      const data = sampleCtx.getImageData(0, 0, 32, 32).data;
      const r0 = data[0], g0 = data[1], b0 = data[2], a0 = data[3];
      for (let i = 4; i < data.length; i += 4) {
        if (
          Math.abs(data[i] - r0) > 4 ||
          Math.abs(data[i + 1] - g0) > 4 ||
          Math.abs(data[i + 2] - b0) > 4 ||
          Math.abs(data[i + 3] - a0) > 4
        ) {
          return true;
        }
      }
    } catch {}
    return false;
  }

  let nonSolidSince = null;
  const origRaf = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = function (cb) {
    return origRaf((ts) => {
      drewThisRaf = false;
      const before = performance.now();
      try {
        cb(ts);
      } finally {
        const now = performance.now();
        const elapsed = now - t0;
        const drew = drewThisRaf;
        frames.push({ t: elapsed, dt: now - before, drew });
        if (firstFrameMs === null && drew) {
          const canvas = primaryCanvas || document.querySelector("canvas");
          if (isNonSolid(canvas)) {
            if (nonSolidSince === null) nonSolidSince = elapsed;
            if (elapsed - nonSolidSince >= 50) {
              firstFrameMs = elapsed;
            }
          } else {
            nonSolidSince = null;
          }
        }
      }
    });
  };

  function sampleMemory() {
    let wasm = 0;
    for (const m of wasmMemories) {
      try {
        wasm += m.buffer.byteLength;
      } catch {}
    }
    const js = performance.memory ? performance.memory.usedJSHeapSize : 0;
    return js + wasm;
  }

  let memPeakBytes = sampleMemory();
  const memSamples = [memPeakBytes];
  setInterval(() => {
    const cur = sampleMemory();
    memSamples.push(cur);
    if (cur > memPeakBytes) memPeakBytes = cur;
  }, 1000);

  window.__flintProbe = {
    snapshot() {
      const cur = sampleMemory();
      if (cur > memPeakBytes) memPeakBytes = cur;
      return {
        firstFrameMs,
        frames,
        memPeakBytes,
        memSamples,
      };
    },
  };
})();
