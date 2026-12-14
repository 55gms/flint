// Measures time to first frame, average & 1%-low FPS, peak memory and bytes
// before first frame for Flint and reference players under normal and
// Chromebook profiles (Plan 6 Task 1).
//
//   node tools/bench/perf.mjs --game <id,id|all> --player flint|ref|flint,ref \
//     --profile normal|chromebook|normal,chromebook [--runs 3] [--out bench/perf]
//     [--idle 10] [--shots dir] [--resume] [--angle metal|swiftshader|gl]
//
// The reference is the player the live page uses: WAFlash, the pinned Ruffle,
// or for the shared Flash page the npm Ruffle. A game with a recorded script
// replays all of it in real time; one without runs untouched for --idle
// seconds. --shots keeps a picture of where each run ended. Everything comes from one local server: the references' CDN files
// are kept in bench/.cdn/, and a run that had to fetch or compress a file for
// the first time is thrown away and repeated. --resume skips finished games.
//
// FPS is the share of the movie's own frame rate the page kept up with (see
// computeFps).
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { fitSize } from "./fit.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const probeSource = fs.readFileSync(path.join(root, "tools/bench/probe.js"), "utf8");

function arg(name, def) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : def;
}

const gameArg = arg("game", "all");
const playersArg = arg("player", "flint,ref").split(",");
const profilesArg = arg("profile", "normal,chromebook").split(",");
const runsCount = Math.max(1, Number(arg("runs", "3")));
const outBase = path.resolve(root, arg("out", "bench/perf"));
const scriptsDir = path.resolve(root, arg("scripts", "tools/bench/scripts"));
const angle = arg("angle", process.platform === "darwin" ? "metal" : "swiftshader");
const idleMs = Number(arg("idle", "10")) * 1000;
const shotsDir = arg("shots", null);
const resume = process.argv.includes("--resume");
const READY_TIMEOUT = 60000;
const cdnDir = path.join(root, "bench/.cdn");
const PORT = Number(arg("port", "8799"));

const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
const census = JSON.parse(fs.readFileSync(path.join(root, "census/census.json"), "utf8"));
const info = new Map(census.games.map((g) => [g.id, g]));
const okGames = manifest.filter((g) => g.status === "ok");
const picked =
  gameArg === "all"
    ? okGames
    : okGames.filter((g) => gameArg.split(",").includes(g.id));

if (!picked.length) {
  console.error("perf.mjs: no matching games");
  process.exit(2);
}

const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".wasm": "application/wasm",
  ".swf": "application/x-shockwave-flash",
  ".ttf": "font/ttf",
  ".png": "image/png",
  ".jpg": "image/jpeg",
};
const COMPRESSIBLE = new Set([".wasm", ".js", ".mjs", ".swf", ".css"]);

// Files read from upstream or compressed for the first time, ever increasing.
let coldFiles = 0;

// A reference player's file, from bench/.cdn/ or fetched into it.
async function cdnFile(rel) {
  if (!/^gh\/55gms\/assets@[0-9a-f]{40}\/misc\/flash\/[\w./-]+$/.test(rel) || rel.includes("..")) return null;
  const file = path.join(cdnDir, rel);
  if (!fs.existsSync(file)) {
    coldFiles++;
    const r = await fetch(`https://cdn.jsdelivr.net/${rel}`).catch(() => null);
    if (!r?.ok) return null;
    const body = Buffer.from(await r.arrayBuffer());
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, body);
  }
  return file;
}

// Serves repo files locally with on-the-fly brotli compression for .wasm/.js/.swf.
function startBrotliServer(port) {
  const cache = new Map();
  const server = http.createServer(async (req, res) => {
    let rel;
    try {
      rel = decodeURIComponent(new URL(req.url, "http://x").pathname);
    } catch {
      res.writeHead(400).end();
      return;
    }
    if (rel.endsWith("/")) rel += "index.html";
    let file = path.join(root, rel);
    if (rel.startsWith("/cdn/")) {
      file = await cdnFile(rel.slice(5));
      if (!file) {
        res.writeHead(404).end("not found");
        return;
      }
    }
    if (!file.startsWith(root + path.sep) || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
      res.writeHead(404).end("not found");
      return;
    }
    const ext = path.extname(file).toLowerCase();
    const ct = TYPES[ext] || "application/octet-stream";
    const acceptBr = (req.headers["accept-encoding"] || "").includes("br");
    if (acceptBr && COMPRESSIBLE.has(ext)) {
      let br = cache.get(file);
      if (!br) {
        coldFiles++;
        br = zlib.brotliCompressSync(fs.readFileSync(file), {
          params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 5 },
        });
        cache.set(file, br);
      }
      res.writeHead(200, {
        "Content-Type": ct,
        "Content-Encoding": "br",
        "Content-Length": br.length,
        "Cache-Control": "no-store",
      });
      res.end(br);
      return;
    }
    let raw = fs.readFileSync(file);
    if (ext === ".html") raw = Buffer.from(raw.toString("utf8").replaceAll("https://cdn.jsdelivr.net/", "/cdn/"));
    res.writeHead(200, {
      "Content-Type": ct,
      "Content-Length": raw.length,
      "Cache-Control": "no-store",
    });
    res.end(raw);
  });
  return new Promise((resolve) => server.listen(port, "127.0.0.1", () => resolve(server)));
}

const refPlayer = (p) => (p === "waflash" ? "waflash" : "ruffle");

function median(vals) {
  const arr = vals.filter((v) => typeof v === "number" && Number.isFinite(v)).sort((a, b) => a - b);
  if (!arr.length) return null;
  const mid = Math.floor(arr.length / 2);
  return arr.length % 2 ? arr[mid] : (arr[mid - 1] + arr[mid]) / 2;
}

// `ticks` are the times of the page's animation frames and `rate` is the movie's
// frame rate. Players differ in when they draw (Ruffle skips frames that look the
// same, Flint and WAFlash redraw every vsync), but all run on the main thread, so a
// movie frame is late exactly when the page's own frame loop stalls past it.
function computeFps(ticks, firstFrameMs, rate) {
  if (firstFrameMs == null) return { avg: null, p1: null };
  const times = ticks.filter((t) => t >= firstFrameMs);
  if (times.length < 2) return { avg: 0, p1: 0 };
  const ideal = 1000 / rate;
  const late = [];
  for (let i = 1; i < times.length; i++) {
    const dt = times[i] - times[i - 1];
    if (dt > ideal + 17) late.push(dt); // one vsync of slack
  }
  const total = times[times.length - 1] - times[0];
  const lateMs = late.reduce((a, b) => a + b, 0);
  const onTime = Math.round((total - lateMs) / ideal);
  const count = onTime + late.length;
  const tail = Math.max(1, Math.ceil(count * 0.01));
  late.sort((a, b) => b - a);
  const worst = late.slice(0, tail);
  const slowMean = (worst.reduce((a, b) => a + b, 0) + (tail - worst.length) * ideal) / tail;
  return { avg: Number(Math.min(rate, (count * 1000) / total).toFixed(2)), p1: Number((1000 / slowMean).toFixed(2)) };
}

async function runOnce(g, playerKind, profile) {
  const isChromebook = profile === "chromebook";
  const dpr = isChromebook ? 2 : 1;
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), "flint-perf-"));
  const context = await chromium.launchPersistentContext(userDataDir, {
    headless: true,
    viewport: { width: 800, height: 600 },
    deviceScaleFactor: dpr,
    args: [
      "--enable-precise-memory-info",
      "--use-gl=angle",
      `--use-angle=${angle}`,
      "--enable-unsafe-swiftshader",
      "--autoplay-policy=no-user-gesture-required",
      // No other server is reachable: the games' own are gone or vary.
      "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
    ],
  });

  try {
    const page = context.pages()[0] || (await context.newPage());
    const cdp = await context.newCDPSession(page);
    await cdp.send("Network.enable");
    await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });

    if (isChromebook) {
      await cdp.send("Emulation.setCPUThrottlingRate", { rate: 4 });
      await cdp.send("Network.emulateNetworkConditions", {
        offline: false,
        latency: 40,
        downloadThroughput: (20 * 1000 * 1000) / 8,
        uploadThroughput: (5 * 1000 * 1000) / 8,
      });
    }

    const received = [];
    let navStartMono = null;
    cdp.on("Network.requestWillBeSent", (ev) => {
      if (navStartMono === null) navStartMono = ev.timestamp;
    });
    // Counted as they arrive, so a movie that starts before its download ends
    // is charged for what it had read by then.
    cdp.on("Network.dataReceived", (ev) => {
      received.push({ tMs: (ev.timestamp - navStartMono) * 1000, bytes: ev.encodedDataLength || 0 });
    });

    await page.addInitScript(probeSource);

    // Plants vs. Zombies downloads its resources; both players get the cached copies.
    const net = path.join(root, "corpus/net", g.id);
    if (fs.existsSync(net)) {
      const names = new Set(fs.readdirSync(net));
      const nameOf = (u) => u.pathname.split("/").pop();
      await page.route(
        (u) => u.hostname !== "127.0.0.1" && names.has(nameOf(u)),
        (r) => r.fulfill({ path: path.join(net, nameOf(new URL(r.request().url()))), headers: { "access-control-allow-origin": "*" } })
      );
    }

    const harness =
      playerKind === "flint"
        ? "flint.html"
        : refPlayer(g.player) === "waflash"
          ? "waflash.html"
          : "ruffle.html";
    const swf = `/corpus/${path.basename(g.file)}`;
    // Scripts record positions inside the stage fitted into 800x600, so every
    // player gets exactly that box.
    const [w, h] = fitSize(info.get(g.id)?.stage);
    const q = new URLSearchParams({ swf, w, h, bench: "1" });
    if (g.player === "flash-page" && playerKind !== "flint") q.set("bundle", "npm");
    const url = `http://127.0.0.1:${PORT}/tools/bench/harness/${harness}?${q}`;
    await page.goto(url, { waitUntil: "domcontentloaded", timeout: 60000 });

    await page.waitForFunction(() => Boolean(window.__bench?.ready), null, { timeout: READY_TIMEOUT });
    await page.evaluate(
      (ms) => Promise.race([window.__bench.ready, new Promise((_, no) => setTimeout(() => no(new Error("not ready")), ms))]).then(() => {}),
      READY_TIMEOUT
    );

    const scriptPath = path.join(scriptsDir, `${g.id}.json`);
    const scripted = fs.existsSync(scriptPath);
    if (scripted) {
      const script = JSON.parse(fs.readFileSync(scriptPath, "utf8"));
      const events = script.events.slice().sort((a, b) => a.t - b.t);
      const endT = Math.max(5000, ...script.checkpoints, ...events.map((e) => e.t));
      const t0 = Date.now();
      const until = async (t) => {
        const wait = t0 + t - Date.now();
        if (wait > 0) await page.waitForTimeout(wait);
      };
      for (const ev of events) {
        await until(ev.t);
        if (ev.type === "move") await page.mouse.move(ev.x, ev.y);
        else if (ev.type === "down") await page.mouse.down();
        else if (ev.type === "up") await page.mouse.up();
        else if (ev.type === "keydown") await page.keyboard.down(ev.code);
        else if (ev.type === "keyup") await page.keyboard.up(ev.code);
      }
      await until(endT);
    } else {
      await page.waitForTimeout(idleMs);
    }

    const snap = await page.evaluate(() => window.__flintProbe?.snapshot() || null);
    if (shotsDir) {
      const name = `${g.id}-${profile}-${playerKind}.png`;
      await page.screenshot({ path: path.join(path.resolve(root, shotsDir), name) }).catch(() => {});
    }
    const ttff = snap?.firstFrameMs ?? null;
    const fps = computeFps(snap?.ticks || [], ttff, info.get(g.id)?.frame_rate || 60);
    const bytesBeforeFf =
      ttff == null ? null : received.filter((r) => r.tMs <= ttff).reduce((sum, r) => sum + r.bytes, 0);

    return {
      ttff_ms: ttff != null ? Math.round(ttff) : null,
      fps_avg: fps.avg,
      fps_p1: fps.p1,
      mem_peak_mb: Number(((snap?.memPeakBytes || 0) / (1024 * 1024)).toFixed(2)),
      bytes_before_ff: bytesBeforeFf,
      scripted,
    };
  } finally {
    await context.close();
    fs.rmSync(userDataDir, { recursive: true, force: true });
  }
}

const server = await startBrotliServer(PORT);
try {
  for (const profile of profilesArg) {
    for (const playerKind of playersArg) {
      for (const g of picked) {
        const dir = path.join(outBase, profile, playerKind);
        const file = path.join(dir, `${g.id}.json`);
        if (resume && fs.existsSync(file)) continue;
        const runs = [];
        for (let r = 0; r < runsCount; r++) {
          let m;
          for (let tries = 0; tries < 4; tries++) {
            const before = coldFiles;
            m = await runOnce(g, playerKind, profile).catch((e) => ({ error: e.message.split("\n")[0] }));
            if (coldFiles === before) break;
          }
          runs.push(m);
          console.log(`${profile}/${playerKind}/${g.id} run ${r + 1}/${runsCount}:`, JSON.stringify(m));
        }
        const failed = runs.filter((r) => r.error || r.ttff_ms == null).length;
        const summary = {
          failed,
          ttff_ms: median(runs.map((r) => r.ttff_ms)),
          fps_avg: median(runs.map((r) => r.fps_avg)),
          fps_p1: median(runs.map((r) => r.fps_p1)),
          mem_peak_mb: median(runs.map((r) => r.mem_peak_mb)),
          bytes_before_ff: median(runs.map((r) => r.bytes_before_ff)),
          runs,
        };
        fs.mkdirSync(dir, { recursive: true });
        fs.writeFileSync(file, JSON.stringify(summary, null, 2) + "\n");
      }
    }
  }
} finally {
  server.close();
}
