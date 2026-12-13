// Usage: node tools/fetch-corpus.mjs <path-to-55GMS>
// Builds corpus/*.swf and corpus/manifest.json from a 55GMS checkout.
import { readdirSync, readFileSync, writeFileSync, mkdirSync, statSync } from "node:fs";
import { join, relative, dirname } from "node:path";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";

const root = process.argv[2];
if (!root) {
  console.error("usage: node tools/fetch-corpus.mjs <path-to-55GMS>");
  process.exit(1);
}
const out = join(dirname(fileURLToPath(import.meta.url)), "..", "corpus");
mkdirSync(out, { recursive: true });
const FLASH_BASE =
  "https://cdn.jsdelivr.net/gh/55gms/assets@28f2cc395f1ef1e4b81711e0e99ceab58ce29bb1/misc/flash/swf/";

function* walk(dir) {
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) yield* walk(p);
    else if (n === "index.html") yield p;
  }
}

const entries = [];
const miscDir = join(root, "static/misc");
for (const file of walk(miscDir)) {
  const html = readFileSync(file, "utf8");
  if (!/ruffle|waflash/i.test(html)) continue;
  if (!/\.swf/i.test(html)) continue; // e.g. Hollow Knight ("ruffled")
  const rel = relative(miscDir, dirname(file));
  if (rel === "flash") continue; // the shared loader, covered by swf= entries
  const id = rel.split("/").join("-");
  const player = /waflash/i.test(html) ? "waflash" : "ruffle";
  const base = html.match(/<base[^>]*href=["']([^"']+)["']/i)?.[1] ?? null;
  const resolve = (u) => (base ? new URL(u, base).href : /^https?:/.test(u) ? u : null);
  let url = null;
  const cfg = html.match(/swfUrl\s*:\s*["']([^"']+)["']/);
  if (cfg) url = resolve(cfg[1]);
  if (!url) {
    const m = html.match(/new URL\(\s*["']([^"']+\.swf[^"']*)["']\s*,\s*document\.baseURI/);
    if (m) url = resolve(m[1]);
  }
  if (!url) {
    const m = html.match(/["']([^"'\s]+\.swf)["']/i);
    if (m) url = resolve(m[1]);
  }
  entries.push({ id, player, page: `misc/${rel}/index.html`, url });
}

const seen = new Set();
const jsonDir = join(root, "static/assets/json");
for (const f of walk2(jsonDir)) {
  const txt = readFileSync(f, "utf8");
  for (const m of txt.matchAll(/swf=([^"&'\s\\]+\.swf)/g)) seen.add(decodeURIComponent(m[1]));
}
function* walk2(dir) {
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) yield* walk2(p);
    else if (n.endsWith(".json")) yield p;
  }
}
for (const name of [...seen].sort()) {
  entries.push({
    id: `flash-${name.replace(/\.swf$/, "")}`,
    player: "flash-page",
    page: null,
    url: new URL(name, FLASH_BASE).href,
  });
}
entries.sort((a, b) => a.id.localeCompare(b.id));

function rawUrl(u) {
  const m = u.match(/^https:\/\/cdn\.jsdelivr\.net\/gh\/([^/]+)\/([^@/]+)@([^/]+)\/(.+)$/);
  return m ? `https://raw.githubusercontent.com/${m[1]}/${m[2]}/${m[3]}/${m[4]}` : null;
}

async function fetchOne(e) {
  const rec = { id: e.id, player: e.player, page: e.page, url: e.url, file: `corpus/${e.id}.swf`, sha256: "", bytes: 0, status: "ok" };
  if (!e.url) return { ...rec, url: "", status: "no-url" };
  const candidates = [e.url, rawUrl(e.url)].filter(Boolean);
  let status = "";
  for (const u of candidates) {
    try {
      const res = await fetch(u);
      if (!res.ok) { status ||= `http-${res.status}`; continue; }
      const buf = Buffer.from(await res.arrayBuffer());
      writeFileSync(join(out, `${e.id}.swf`), buf);
      rec.sha256 = createHash("sha256").update(buf).digest("hex");
      rec.bytes = buf.length;
      rec.fetched_from = u;
      return rec;
    } catch (err) {
      status ||= `error-${err.cause?.code ?? err.message}`;
    }
  }
  return { ...rec, status };
}

const results = new Array(entries.length);
let next = 0;
await Promise.all(
  Array.from({ length: 8 }, async () => {
    while (next < entries.length) {
      const i = next++;
      results[i] = await fetchOne(entries[i]);
    }
  }),
);
writeFileSync(join(out, "manifest.json"), JSON.stringify(results, null, 2) + "\n");
const counts = {};
for (const r of results) counts[r.status] = (counts[r.status] ?? 0) + 1;
console.log(`${results.length} entries`, counts);
for (const r of results) if (r.status !== "ok") console.log(r.status, r.id, r.url);

// This movie loads its art, text and soundtrack separately. Only download
// pinned assets named by the corpus movie, never arbitrary SWF requests.
if (results.some((e) => e.id === "pvz" && e.status === "ok")) {
  const hashes = JSON.parse(readFileSync(new URL("./bench/pvz-assets.json", import.meta.url), "utf8"));
  const dir = join(out, "net", "pvz");
  mkdirSync(dir, { recursive: true });
  const digest = (data) => createHash("sha256").update(data).digest("hex");
  for (const [name, expected] of Object.entries(hashes)) {
    const file = join(dir, name);
    try {
      if (digest(readFileSync(file)) === expected) continue;
    } catch (err) {
      if (err.code !== "ENOENT") throw err;
    }
    const strings = name === "externalStrings.txt";
    const rev = strings ? "a5decdbbb6f924242e5bfe6c27f029e5da6e59ec" : "675f681e73bd2226a28e5df10cdf58f6e45df221";
    const folder = strings ? "properties/" : name.endsWith(".mp3") ? "music/" : "";
    const url = `https://cdn.jsdelivr.net/gh/jackilyna/nakamalab@${rev}/data/modules/pvz/${folder}${name}`;
    let failure;
    for (const u of [url, rawUrl(url)]) {
      try {
        const res = await fetch(u, { signal: AbortSignal.timeout(60000) });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const data = Buffer.from(await res.arrayBuffer());
        if (digest(data) !== expected) throw new Error("SHA-256 mismatch");
        writeFileSync(file, data);
        failure = null;
        break;
      } catch (err) {
        failure = err;
      }
    }
    if (failure) {
      console.error(`pvz/${name} unavailable: ${failure.message}`);
      process.exitCode = 1;
    }
  }
}
