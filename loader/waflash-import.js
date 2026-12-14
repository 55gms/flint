// One-time non-destructive importer for WAFlash SharedObject saves into
// Flint's Ruffle-compatible localStorage format. See loader/WAFLASH-SAVES.md.

const IMPORT_PREFIX = "flint:imported:";
const WAFLASH_DB = "/waflashso";
const WAFLASH_STORE = "FILE_DATA";
const TCSO_SIG = [0x54, 0x43, 0x53, 0x4f, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00];

function bytesToBase64(bytes) {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(bin);
}

function base64ToBytes(b64) {
  try {
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  } catch {
    return null;
  }
}

function isTcso(bytes) {
  if (!bytes || bytes.length < 22) return false;
  if (bytes[0] !== 0x00 || bytes[1] !== 0xbf) return false;
  for (let i = 0; i < TCSO_SIG.length; i++) {
    if (bytes[6 + i] !== TCSO_SIG[i]) return false;
  }
  return true;
}

// Reads TCSO header + top-level numeric/shallow metrics for conflict comparison.
function parseTcso(bytes) {
  if (!isTcso(bytes)) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const dec = new TextDecoder();
  const nameLen = view.getUint16(16, false);
  const afterName = 18 + nameLen;
  if (afterName + 4 > bytes.length) return null;
  const name = dec.decode(bytes.subarray(18, afterName));
  const version = view.getUint32(afterName, false);
  const props = readShallowMetrics(bytes, afterName + 4, version, view, dec);
  return { name, version, props };
}

function readU29(bytes, st) {
  let acc = 0;
  for (let i = 0; i < 4; i++) {
    if (st.pos >= bytes.length) return null;
    const b = bytes[st.pos++];
    if (i < 3) {
      acc = (acc << 7) | (b & 0x7f);
      if ((b & 0x80) === 0) return acc;
    } else {
      return (acc << 8) | b;
    }
  }
  return acc;
}

function readAmf3Str(bytes, st, table, dec) {
  const u = readU29(bytes, st);
  if (u == null) return null;
  if ((u & 1) === 0) return table[u >> 1] ?? "";
  const len = u >> 1;
  if (len === 0) return "";
  if (st.pos + len > bytes.length) return null;
  const s = dec.decode(bytes.subarray(st.pos, st.pos + len));
  st.pos += len;
  table.push(s);
  return s;
}

// Extracts top-level numeric fields (and shallow slot numbers) without failing
// on complex nested AMF graphs.
function readShallowMetrics(bytes, start, version, view, dec) {
  const props = Object.create(null);
  const st = { pos: start };
  const strings = [];
  if (version === 0) {
    while (st.pos + 2 < bytes.length) {
      const klen = view.getUint16(st.pos, false);
      st.pos += 2;
      if (st.pos + klen + 1 > bytes.length) break;
      const key = dec.decode(bytes.subarray(st.pos, st.pos + klen));
      st.pos += klen;
      const tag = bytes[st.pos++];
      if (tag === 0x00 && st.pos + 8 <= bytes.length) {
        props[key] = view.getFloat64(st.pos, false);
        st.pos += 8;
      } else if (tag === 0x01 && st.pos < bytes.length) {
        props[key] = bytes[st.pos++] ? 1 : 0;
      } else if (tag === 0x02 && st.pos + 2 <= bytes.length) {
        const slen = view.getUint16(st.pos, false);
        st.pos += 2 + slen;
      } else if (tag === 0x05 || tag === 0x06) {
        // null / undefined
      } else {
        break;
      }
      if (st.pos < bytes.length && bytes[st.pos] === 0) st.pos++;
    }
  } else if (version === 3) {
    while (st.pos < bytes.length) {
      const key = readAmf3Str(bytes, st, strings, dec);
      if (key == null || st.pos >= bytes.length) break;
      const tag = bytes[st.pos++];
      if (tag === 0x04) {
        const u = readU29(bytes, st);
        if (u == null) break;
        props[key] = (u & 0x10000000) ? (u | 0xe0000000) : u;
      } else if (tag === 0x05 && st.pos + 8 <= bytes.length) {
        props[key] = view.getFloat64(st.pos, false);
        st.pos += 8;
      } else if (tag === 0x02 || tag === 0x03) {
        props[key] = tag === 0x03 ? 1 : 0;
      } else if (tag === 0x06) {
        if (readAmf3Str(bytes, st, strings, dec) == null) break;
      } else if (tag === 0x00 || tag === 0x01) {
        // undefined / null
      } else {
        break;
      }
      if (st.pos < bytes.length && bytes[st.pos] === 0) st.pos++;
    }
  }
  return props;
}

// Progress adapters for WAFlash games, mirroring 55GMS utils/saveProgress.js
// dominance/lexicographic rules (never guesses; returns null if unreadable).
function finite(v) {
  const n = Number(v);
  return Number.isFinite(n) && n >= 0 ? n : null;
}

function readGameProgress(gameId, parsed) {
  if (!parsed) return null;
  const p = parsed.props || {};
  if (gameId.startsWith("papas-")) {
    const day = finite(p.day ?? p.curDay ?? p.daysPlayed ?? p.saveDay);
    const rank = finite(p.rank ?? p.curRank ?? p.rankLevel);
    const tips = finite(p.tips ?? p.totalTips ?? p.money);
    if (day === null && rank === null) return null;
    return { order: "dominance", metrics: [day ?? 0, rank ?? 0, tips ?? 0] };
  }
  if (gameId === "pvz") {
    const level = finite(p.level ?? p.curLevel ?? p.adventureLevel ?? p.stage);
    const money = finite(p.money ?? p.coins);
    if (level === null && money === null) return null;
    return { order: "dominance", metrics: [level ?? 0, money ?? 0] };
  }
  if (gameId === "learn-to-fly") {
    const day = finite(p.day ?? p.days);
    const money = finite(p.money ?? p.totalMoney ?? p.cash);
    if (day === null && money === null) return null;
    return { order: "dominance", metrics: [day ?? 0, money ?? 0] };
  }
  return null;
}

// 1 if a > b, -1 if b > a, 0 if equal, null if undecidable.
function compareProgress(a, b) {
  if (!a || !b || a.order !== b.order || a.metrics.length !== b.metrics.length) return null;
  let ahead = false;
  let behind = false;
  for (let i = 0; i < a.metrics.length; i++) {
    if (a.metrics[i] > b.metrics[i]) ahead = true;
    else if (a.metrics[i] < b.metrics[i]) behind = true;
  }
  if (ahead && behind) return null;
  return ahead ? 1 : behind ? -1 : 0;
}

// Pure-JS fallback matching crates/flint-avm1/src/builtins/shared_object.rs.
function fallbackKey(movieUrl, name, localPath) {
  if (/[~%&\\;:"',<>?# ]/.test(name)) return null;
  let u;
  try {
    u = new URL(movieUrl);
  } catch {
    return null;
  }
  const host = u.protocol === "file:" ? "localhost" : u.hostname;
  let path = u.pathname.replace(/^\/+|\/+$/g, "");
  let local = path;
  if (localPath != null) {
    if (!localPath) return null;
    const lp = localPath.replace(/^\/+|\/+$/g, "");
    if (path === lp || lp === "" || path.startsWith(lp + "/")) {
      local = lp;
    } else {
      return null;
    }
  }
  const prefix = name.includes("/") ? "#" : "";
  const full = `${host}/${local}/${prefix}${name}`;
  if (full.split("/").some((s) => s.startsWith("."))) return null;
  return full;
}

function resolveKey(helpers, movieUrl, name, localPath) {
  if (helpers?.sharedObjectKey) {
    return helpers.sharedObjectKey(movieUrl, name, localPath ?? undefined) || null;
  }
  return fallbackKey(movieUrl, name, localPath);
}

// Reads all .sol files from WAFlash's IndexedDB ("/waflashso" / "FILE_DATA").
function readWaflashIdb() {
  if (typeof indexedDB === "undefined") return Promise.resolve([]);
  return new Promise((resolve) => {
    let req;
    try {
      req = indexedDB.open(WAFLASH_DB);
    } catch {
      resolve([]);
      return;
    }
    let created = false;
    req.onupgradeneeded = () => {
      // Database did not exist yet; abort so we never create an empty DB.
      created = true;
      try {
        req.transaction.abort();
      } catch {}
    };
    req.onerror = () => resolve([]);
    req.onsuccess = () => {
      const db = req.result;
      if (created || !db.objectStoreNames.contains(WAFLASH_STORE)) {
        db.close();
        resolve([]);
        return;
      }
      try {
        const tx = db.transaction([WAFLASH_STORE], "readonly");
        const store = tx.objectStore(WAFLASH_STORE);
        const entries = [];
        const cur = store.openCursor();
        cur.onsuccess = (e) => {
          const c = e.target.result;
          if (!c) {
            db.close();
            resolve(entries);
            return;
          }
          const rec = c.value;
          if (rec && rec.contents instanceof Uint8Array && rec.contents.length > 0) {
            entries.push({
              sourceKey: String(c.key),
              bytes: rec.contents,
              timestamp: rec.timestamp ? new Date(rec.timestamp).getTime() : 0,
            });
          }
          c.continue();
        };
        cur.onerror = () => {
          db.close();
          resolve(entries);
        };
      } catch {
        db.close();
        resolve([]);
      }
    };
  });
}

// Reads WAFlash localStorage byte-array entries without modifying them.
function readWaflashLocalStorage(storage) {
  const entries = [];
  for (let i = 0; i < storage.length; i++) {
    const k = storage.key(i);
    if (!k || k.startsWith(IMPORT_PREFIX)) continue;
    const raw = storage.getItem(k);
    if (!raw || raw[0] !== "[") continue;
    // Fast check before JSON.parse: TCSO byte arrays start with "[0,191,".
    if (!raw.startsWith("[0,191,")) continue;
    try {
      const arr = JSON.parse(raw);
      if (Array.isArray(arr) && arr.length >= 22) {
        const bytes = new Uint8Array(arr);
        if (isTcso(bytes)) {
          entries.push({ sourceKey: k, bytes, timestamp: 0 });
        }
      }
    } catch {}
  }
  return entries;
}

// Infers (name, localPath) from a WAFlash key/path + TCSO header for this movie.
function matchEntryToMovie(entry, movieUrl) {
  const parsed = parseTcso(entry.bytes);
  if (!parsed || !parsed.name) return null;
  let u;
  try {
    u = new URL(movieUrl);
  } catch {
    return null;
  }
  const swfPath = u.pathname.replace(/^\/+|\/+$/g, "");
  const swfName = swfPath.split("/").pop() || "";
  const stripped = entry.sourceKey
    .replace(/^\/waflashso\/?/, "")
    .replace(/\.sol$/i, "");

  // Determine whether the WAFlash entry targets root localPath ("/") or SWF path.
  const parts = stripped.split("/").filter(Boolean);
  let localPath = null;
  if (parts.length <= 1) {
    // Bare name ("foo" or "/waflashso/foo.sol"): matches this game's SWF path.
    localPath = null;
  } else if (parts.length === 2 && (parts[0] === u.hostname || parts[0] === "localhost")) {
    // Domain root ("<host>/<name>"): localPath = "/".
    localPath = "/";
  } else if (stripped.includes(swfName) || (swfPath && stripped.includes(swfPath))) {
    localPath = null;
  } else if (parts[0] === u.hostname || parts[0] === "localhost") {
    // Prefix path under host: check if it is a prefix of swfPath.
    const mid = parts.slice(1, -1).join("/");
    if (!mid) {
      localPath = "/";
    } else if (swfPath === mid || swfPath.startsWith(mid + "/")) {
      localPath = "/" + mid;
    } else {
      // Belongs to another SWF on the same host: skip.
      return null;
    }
  }
  return { name: parsed.name, localPath, parsed };
}

export async function importWaflashSaves(gameId, movieUrl, helpers = {}) {
  if (!gameId || !movieUrl) return { imported: 0, skipped: 0 };
  let storage;
  try {
    storage = window.localStorage;
    if (!storage) return { imported: 0, skipped: 0 };
  } catch {
    return { imported: 0, skipped: 0 };
  }

  const marker = IMPORT_PREFIX + gameId;
  if (storage.getItem(marker)) {
    return { imported: 0, skipped: 0 };
  }

  let imported = 0;
  let skipped = 0;

  try {
    const idbEntries = await readWaflashIdb();
    const lsEntries = readWaflashLocalStorage(storage);
    const all = [...idbEntries, ...lsEntries];

    for (const entry of all) {
      const matched = matchEntryToMovie(entry, movieUrl);
      if (!matched) continue;

      const targetKey = resolveKey(helpers, movieUrl, matched.name, matched.localPath);
      if (!targetKey) {
        skipped++;
        continue;
      }

      const existingB64 = storage.getItem(targetKey);
      if (existingB64 != null) {
        // Review Focus 1: never merge. Compare progress; tie-break by recency.
        const existingBytes = base64ToBytes(existingB64);
        const existingParsed = existingBytes ? parseTcso(existingBytes) : null;
        const cmp = compareProgress(
          readGameProgress(gameId, matched.parsed),
          readGameProgress(gameId, existingParsed)
        );
        // Only replace an existing Flint save if WAFlash is strictly ahead.
        if (cmp !== 1) {
          skipped++;
          continue;
        }
      }

      const encoded = bytesToBase64(entry.bytes);
      storage.setItem(targetKey, encoded);
      imported++;
    }

    storage.setItem(marker, new Date().toISOString());
  } catch {
    // Storage quota or restricted frame: never block game launch.
  }

  return { imported, skipped };
}
