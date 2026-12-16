// Flint browser loader: inspects SWF FileAttributes on the fly to pick
// flint-avm1.wasm or flint.wasm, compiles WASM by stream while the SWF
// downloads, imports existing WAFlash saves once, and mounts the 55GMS shell.

import { createShell, injectStyles } from "./shell.js";
import { importWaflashSaves } from "./waflash-import.js";

export const version = "1.0.2";

// Replaced at build time by loader/build.mjs with minified loader/shell.css.
const INLINE_CSS = /* __FLINT_SHELL_CSS__ */ "";

const engineCache = new Map();

function concatBytes(chunks, limit) {
  let len = 0;
  for (const c of chunks) {
    len += c.byteLength;
    if (limit && len >= limit) {
      len = limit;
      break;
    }
  }
  const out = new Uint8Array(len);
  let off = 0;
  for (const c of chunks) {
    const n = Math.min(c.byteLength, len - off);
    out.set(c.subarray(0, n), off);
    off += n;
    if (off >= len) break;
  }
  return out;
}

// Reads enough decompressed bytes from a zlib (CWS) prefix to inspect RECT + first tag.
async function inflatePrefix(compressed, wantBytes = 64) {
  if (typeof DecompressionStream === "undefined") return null;
  const ds = new DecompressionStream("deflate");
  const writer = ds.writable.getWriter();
  const reader = ds.readable.getReader();
  const parts = [];
  let total = 0;
  const writePromise = writer.write(compressed).catch(() => {});
  try {
    while (total < wantBytes) {
      const { value, done } = await reader.read();
      if (value && value.byteLength) {
        parts.push(value);
        total += value.byteLength;
      }
      if (done) break;
    }
  } catch {
    // Expected if the prefix ends mid-block; we may already have enough bytes.
  } finally {
    reader.cancel().catch(() => {});
    writer.abort().catch(() => {});
    await writePromise;
  }
  return total > 0 ? concatBytes(parts) : null;
}

// Inspects SWF body (starting at RECT) to check FileAttributes's AS3 flag (bit 3).
// Returns: true (AS3), false (AVM1), or null (need more bytes).
function parseFirstTagAs3(versionByte, body) {
  if (versionByte < 9) return false;
  if (!body || body.byteLength < 1) return null;
  const nbits = body[0] >> 3;
  const rectBytes = Math.ceil((5 + 4 * nbits) / 8);
  const tagOff = rectBytes + 4; // frameRate (2) + frameCount (2)
  if (body.byteLength < tagOff + 2) return null;
  const hdr = body[tagOff] | (body[tagOff + 1] << 8);
  const code = hdr >> 6;
  const shortLen = hdr & 0x3f;
  const bodyOff = tagOff + 2 + (shortLen === 0x3f ? 4 : 0);
  if (code !== 69) return false; // FileAttributes must be the first tag in SWF >= 8
  if (body.byteLength < bodyOff + 1) return null;
  return (body[bodyOff] & 0x08) !== 0;
}

// Decides engine ("full" vs "avm1") + header uncompressed length from prefix chunks.
async function sniffSwf(chunks) {
  const head = concatBytes(chunks, 4096);
  if (head.byteLength < 8) return { engine: null, headerLen: 0 };
  const sig = String.fromCharCode(head[0], head[1], head[2]);
  const swfVer = head[3];
  const headerLen =
    (head[4] | (head[5] << 8) | (head[6] << 16) | (head[7] << 24)) >>> 0;

  if (sig === "ZWS") {
    return { engine: "full", headerLen };
  }
  if (sig !== "FWS" && sig !== "CWS") {
    return { engine: "full", headerLen: 0 };
  }
  if (swfVer < 9) {
    return { engine: "avm1", headerLen };
  }

  let body;
  if (sig === "FWS") {
    body = head.subarray(8);
  } else {
    if (head.byteLength < 24) return { engine: null, headerLen };
    body = await inflatePrefix(head.subarray(8), 64);
    if (!body) return { engine: null, headerLen };
  }
  const isAs3 = parseFirstTagAs3(swfVer, body);
  if (isAs3 === null) return { engine: null, headerLen };
  return { engine: isAs3 ? "full" : "avm1", headerLen };
}

function resolveEngineUrls(kind, engineBase) {
  const base = engineBase
    ? new URL(engineBase, document.baseURI).href
    : new URL("./", import.meta.url).href;
  const dir = base.endsWith("/") ? base : base + "/";
  if (typeof engineBase === "object" && engineBase) {
    const entry = engineBase[kind] || engineBase.full;
    return {
      glue: new URL(entry.glue, document.baseURI).href,
      wasm: new URL(entry.wasm, document.baseURI).href,
    };
  }
  if (kind === "avm1") {
    return { glue: dir + "flint-avm1.js", wasm: dir + "flint-avm1.wasm" };
  }
  return { glue: dir + "flint-full.js", wasm: dir + "flint.wasm" };
}

function loadEngine(kind, engineBase) {
  const { glue, wasm } = resolveEngineUrls(kind, engineBase);
  const cacheKey = glue + "|" + wasm;
  if (engineCache.has(cacheKey)) return engineCache.get(cacheKey);

  const promise = (async () => {
    const resp = await fetch(wasm);
    if (!resp.ok) {
      if (kind === "avm1" && resp.status === 404) {
        return loadEngine("full", engineBase);
      }
      throw new Error(`HTTP ${resp.status} loading ${wasm}`);
    }
    const modPromise = import(/* @vite-ignore */ glue);
    const wasmPromise = (async () => {
      if (WebAssembly.compileStreaming) {
        try {
          return await WebAssembly.compileStreaming(resp.clone());
        } catch {
          // Fall back if server omits application/wasm MIME type.
        }
      }
      return await WebAssembly.compile(await resp.arrayBuffer());
    })();
    const [mod, moduleObj] = await Promise.all([modPromise, wasmPromise]);
    const exports = await mod.default({ module_or_path: moduleObj });
    return { FlintPlayer: mod.FlintPlayer, memory: exports.memory };
  })();

  promise.catch(() => engineCache.delete(cacheKey));
  engineCache.set(cacheKey, promise);
  return promise;
}

function emit(target, name, detail) {
  target.dispatchEvent(new CustomEvent(name, { bubbles: true, detail }));
}

// Added to the address a game sees as its own, to skip an advert whose server
// is gone. After a `#`, so saves keep their keys and the movie its location.
const ADDRESS_SUFFIX = {
  // Learn to Fly 3 shows no advert where its maker tested it. Only the
  // preloader looks for this much of the path.
  "learn-to-fly": "#file:///E|/Flash/",
};

// An address that already has a fragment is left as it is.
function withAddressSuffix(url, gameId) {
  if (!Object.hasOwn(ADDRESS_SUFFIX, gameId) || url.includes("#")) return url;
  return url + ADDRESS_SUFFIX[gameId];
}

export function mount(container, options = {}) {
  if (!container) throw new Error("Flint.mount: container is required");

  const q = new URLSearchParams(location.search);
  const bench = options.bench ?? q.get("bench") === "1";
  const pageClock = options.pageClock ?? q.get("clock") === "page";
  const plain = options.plain ?? q.get("plain") === "1";
  const gameId = options.gameId || "";
  const baseUrl = options.base || document.baseURI;
  const swfUrl = new URL(options.swf, baseUrl).href;
  const movieUrl = withAddressSuffix(options.movieUrl || swfUrl, gameId);
  const fontBase = options.fontBase
    ? new URL(options.fontBase, document.baseURI).href
    : new URL("./fonts/", import.meta.url).href;

  injectStyles(INLINE_CSS, INLINE_CSS ? null : new URL("./shell.css", import.meta.url).href);

  let destroyed = false;
  let player = null;
  // The player being made, so a retry meanwhile does not make another.
  let playerPromise = null;
  // Bytes received that no player has taken yet. They outlive a failed
  // download: the retry asks only for what comes after them.
  const pending = [];
  let wasmMemory = null;
  let activeAbort = null;
  let receivedBytes = 0;
  let totalBytes = 0;
  // totalBytes came from the SWF header, not the server: a guess for CWS/ZWS.
  let totalGuessed = false;
  // The whole file is here: a retry has only the engine left to fetch.
  let downloaded = false;
  let desiredMuted = false;
  let desiredQuality = 2;
  let resolveReady;
  let rejectReady;
  const ready = new Promise((res, rej) => {
    resolveReady = res;
    rejectReady = rej;
  });

  const shell = createShell(container, {
    gameId,
    version,
    bench,
    onQuality(val) {
      desiredQuality = val;
      if (player) player.set_quality(val);
    },
    onMute(val) {
      desiredMuted = val;
      if (player) player.set_muted(val);
    },
    onResumeAudio() {
      if (player) player.resume_audio();
    },
    onRetry() {
      startStream(receivedBytes > 0);
    },
  });

  shell.root.addEventListener("flint:firstframe", () => resolveReady(), { once: true });

  // WebGL2 gate (Global Constraints: no fallback renderer)
  if (typeof WebGL2RenderingContext === "undefined") {
    const msg = "Your browser can't run Flint: WebGL2 is off or unsupported.";
    shell.showError("webgl2", msg);
    emit(shell.root, "flint:error", { kind: "webgl2", message: msg });
    rejectReady(new Error(msg));
  } else {
    startStream(false);
  }

  function ensurePlayer(engineKind) {
    if (!playerPromise) {
      const made = createPlayer(engineKind);
      playerPromise = made;
      made.catch(() => {
        if (playerPromise === made) playerPromise = null;
      });
    }
    return playerPromise;
  }

  function feed() {
    while (player && !destroyed && pending.length) {
      const chunk = pending.shift();
      player.push_bytes(chunk);
      // Free it now; the garbage collector can leave a whole movie's worth.
      chunk.buffer.transfer?.(0);
    }
  }

  async function createPlayer(engineKind) {
    const { FlintPlayer, memory } = await loadEngine(engineKind, options.engineBase);
    if (destroyed) return null;
    wasmMemory = memory;
    if (gameId) {
      await importWaflashSaves(gameId, movieUrl, {
        sharedObjectKey: (u, n, p) => FlintPlayer.shared_object_key(u, n, p),
      });
    }
    if (destroyed) return null;
    try {
      player = new FlintPlayer(shell.canvas, {
        bench,
        pageClock,
        plain,
        fontBase,
        movieUrl,
        params: options.params,
        links: options.links,
      });
    } catch (err) {
      const msg = String(err?.message || err || "WebGL2 is not available");
      const kind = /webgl2/i.test(msg) ? "webgl2" : "error";
      shell.showError(kind, msg);
      emit(shell.root, "flint:error", { kind, message: msg });
      rejectReady(new Error(msg));
      return null;
    }
    player.set_quality(desiredQuality);
    player.set_muted(desiredMuted);
    player.begin_load(swfUrl);
    return player;
  }

  async function startStream(resume) {
    if (destroyed) return;
    shell.hideError();
    if (activeAbort) activeAbort.abort();
    const ac = new AbortController();
    activeAbort = ac;

    try {
      if (!downloaded) await download(resume, ac);
      if (destroyed || ac.signal.aborted) return;
      shell.setStarting();
      const p = await (playerPromise || ensurePlayer((await sniffSwf(pending)).engine || "full"));
      if (!p || destroyed || ac.signal.aborted) return;
      try {
        feed();
      } catch (err) {
        badMovie(err, true);
        return;
      }
      try {
        p.finish_load();
      } catch (err) {
        // finish_load has already put up the unsupported-swf error.
        badMovie(err, false);
        return;
      }
    } catch (err) {
      if (destroyed || ac.signal.aborted) return;
      const msg = String(err?.message || err || "Network error");
      shell.showError("network", msg);
      emit(shell.root, "flint:error", { kind: "network", message: msg });
      if (!player) rejectReady(new Error(msg));
    }
  }

  // The file itself is broken: fetching it again cannot help, so no Try again.
  function badMovie(err, announce) {
    const msg = String(err?.message || err || "This Flash file couldn't be loaded.");
    if (announce) {
      shell.showError("unsupported-swf", msg);
      emit(shell.root, "flint:error", { kind: "unsupported-swf", message: msg });
    }
    rejectReady(new Error(msg));
  }

  // Reads the movie (the rest of it, to resume) into `pending`, and starts the
  // player as soon as the file's start tells which engine it needs.
  async function download(resume, ac) {
    const headers = {};
    if (resume && receivedBytes > 0) {
      headers.Range = `bytes=${receivedBytes}-`;
    }
    const res = await fetch(swfUrl, { headers, signal: ac.signal });
    if (!res.ok) {
      throw new Error(`HTTP ${res.status}`);
    }

    // If server ignored Range and returned 200 OK while resuming, restart cleanly.
    if (resume && res.status === 200) {
      receivedBytes = 0;
      pending.length = 0;
      if (player) {
        player.destroy();
        player = null;
        playerPromise = null;
      }
    }

    const contentRange = res.headers.get("Content-Range");
    const contentLength = Number(res.headers.get("Content-Length") || 0);
    if (contentRange) {
      const m = /\/(\d+)$/.exec(contentRange);
      if (m) totalBytes = Number(m[1]);
    } else if (contentLength > 0) {
      totalBytes = contentLength;
    }

    const reader = res.body?.getReader();
    if (!reader) {
      // Fallback for environments without ReadableStream body
      const buf = new Uint8Array(await res.arrayBuffer());
      receivedBytes += buf.byteLength;
      pending.push(buf);
      shell.setProgress(receivedBytes, totalBytes || buf.byteLength);
      downloaded = true;
      return;
    }

    let chosen = Boolean(playerPromise);

    while (true) {
      const { value, done } = await reader.read();
      if (destroyed || ac.signal.aborted) {
        reader.cancel().catch(() => {});
        return;
      }
      if (value && value.byteLength) {
        receivedBytes += value.byteLength;
        pending.push(value);
        if (!chosen) {
          const sniff = await sniffSwf(pending);
          if (sniff.headerLen > 0 && totalBytes === 0) {
            totalBytes = sniff.headerLen;
            // Only an uncompressed (FWS) file is as long as its header says.
            totalGuessed = pending[0][0] !== 0x46;
          }
          if (sniff.engine) {
            chosen = true;
            ensurePlayer(sniff.engine).then(feed).catch(() => {});
          }
        }
        feed();
        shell.setProgress(receivedBytes, totalBytes, totalGuessed);
      }
      if (done) break;
    }

    downloaded = true;
  }

  return {
    ready,
    get player() {
      return player;
    },
    wasmBytes() {
      return wasmMemory ? wasmMemory.buffer.byteLength : 0;
    },
    setMuted(b) {
      desiredMuted = Boolean(b);
      shell.setMutedState(desiredMuted);
      if (player) player.set_muted(desiredMuted);
    },
    setQuality(q) {
      const n = typeof q === "string" ? ({ low: 0, medium: 1, high: 2 }[q.toLowerCase()] ?? 2) : q;
      desiredQuality = Math.max(0, Math.min(2, n | 0));
      shell.setQualityState(desiredQuality);
      if (player) player.set_quality(desiredQuality);
    },
    fullscreen() {
      return shell.toggleFullscreen();
    },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      if (activeAbort) activeAbort.abort();
      if (player) {
        player.destroy();
        player = null;
      }
      shell.destroy();
    },
  };
}

if (typeof window !== "undefined") {
  window.Flint = { mount, version };
}
