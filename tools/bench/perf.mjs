// Measures time to first frame, average & 1%-low FPS, peak memory and bytes
// before first frame for Flint and reference players under normal and
// Chromebook profiles (Plan 6 Task 1).
//
//   node tools/bench/perf.mjs --game <id|all> --player flint|ref|flint,ref \
//     --profile normal|chromebook|normal,chromebook [--runs 3] [--out bench/perf]
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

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
const angle = arg("angle", "swiftshader");
const PORT = Number(arg("port", "8799"));

const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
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

// Serves repo files locally with on-the-fly brotli compression for .wasm/.js/.swf.
function startBrotliServer(port) {
  const cache = new Map();
  const server = http.createServer((req, res) => {
    let rel;
    try {
      rel = decodeURIComponent(new URL(req.url, "http://x").pathname);
    } catch {
      res.writeHead(400).end();
      return;
    }
    if (rel.endsWith("/")) rel += "index.html";
    const file = path.join(root, rel);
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
    const raw = fs.readFileSync(file);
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

function computeFps(frames, firstFrameMs) {
  const start = firstFrameMs ?? 0;
  const drew = frames.filter((f) => f.drew && f.t >= start);
  if (drew.length < 2) return { avg: 0, p1: 0 };
  const spanSec = (drew[drew.length - 1].t - drew[0].t) / 1000;
  const avg = spanSec > 0 ? (drew.length - 1) / spanSec : 0;
  const dts = [];
  for (let i = 1; i < drew.length; i++) {
    const dt = drew[i].t - drew[i - 1].t;
    if (dt > 0) dts.push(dt);
  }
  dts.sort((a, b) => b - a); // slowest frames first
  const tail = Math.max(1, Math.ceil(dts.length * 0.01));
  const slowMean = dts.slice(0, tail).reduce((a, b) => a + b, 0) / tail;
  const p1 = slowMean > 0 ? 1000 / slowMean : 0;
  return { avg: Number(avg.toFixed(2)), p1: Number(p1.toFixed(2)) };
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

    const finishedReqs = [];
    let navStartMono = null;
    cdp.on("Network.requestWillBeSent", (ev) => {
      if (navStartMono === null) navStartMono = ev.timestamp;
    });
    cdp.on("Network.loadingFinished", (ev) => {
      finishedReqs.push({
        tMs: navStartMono != null ? (ev.timestamp - navStartMono) * 1000 : 0,
        bytes: ev.encodedDataLength || 0,
      });
    });

    await page.addInitScript(probeSource);

    const harness =
      playerKind === "flint"
        ? "flint.html"
        : refPlayer(g.player) === "waflash"
          ? "waflash.html"
          : "ruffle.html";
    const swf = `/corpus/${path.basename(g.file)}`;
    const url = `http://127.0.0.1:${PORT}/tools/bench/harness/${harness}?swf=${encodeURIComponent(swf)}&w=800&h=600&bench=1&gameId=${encodeURIComponent(g.id)}`;
    await page.goto(url, { waitUntil: "domcontentloaded", timeout: 60000 });

    // Wait for player ready or up to 30s.
    await page.waitForFunction(() => Boolean(window.__bench?.ready), { timeout: 30000 }).catch(() => {});
    await page.evaluate(() => window.__bench?.ready).catch(() => {});

    // Replay recorded script if present, otherwise sample 5 seconds of live frames.
    const scriptPath = path.join(scriptsDir, `${g.id}.json`);
    if (fs.existsSync(scriptPath)) {
      const script = JSON.parse(fs.readFileSync(scriptPath, "utf8"));
      const events = (script.events || []).slice().sort((a, b) => a.t - b.t);
      const endT = Math.min(
        Math.max(5000, ...(script.checkpoints || [5000]), ...(events.map((e) => e.t) || [0])),
        30000
      );
      let prev = 0;
      for (const ev of events) {
        if (ev.t > endT) break;
        const wait = Math.max(0, ev.t - prev);
        if (wait > 0) await page.waitForTimeout(wait);
        prev = ev.t;
        if (ev.type === "move") await page.mouse.move(ev.x, ev.y);
        else if (ev.type === "down") await page.mouse.down();
        else if (ev.type === "up") await page.mouse.up();
        else if (ev.type === "keydown") await page.keyboard.down(ev.code);
        else if (ev.type === "keyup") await page.keyboard.up(ev.code);
      }
      if (endT > prev) await page.waitForTimeout(Math.min(5000, endT - prev));
    } else {
      await page.waitForTimeout(5000);
    }

    const snap = await page.evaluate(() => window.__flintProbe?.snapshot() || null);
    const ttff = snap?.firstFrameMs ?? null;
    const fps = computeFps(snap?.frames || [], ttff);
    const bytesBeforeFf = finishedReqs
      .filter((r) => ttff == null || r.tMs <= ttff + 50)
      .reduce((sum, r) => sum + r.bytes, 0);

    return {
      ttff_ms: ttff != null ? Math.round(ttff) : null,
      fps_avg: fps.avg,
      fps_p1: fps.p1,
      mem_peak_mb: Number(((snap?.memPeakBytes || 0) / (1024 * 1024)).toFixed(2)),
      bytes_before_ff: bytesBeforeFf,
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
        const runs = [];
        for (let r = 0; r < runsCount; r++) {
          const m = await runOnce(g, playerKind, profile);
          runs.push(m);
          console.log(`${profile}/${playerKind}/${g.id} run ${r + 1}/${runsCount}:`, JSON.stringify(m));
        }
        const summary = {
          ttff_ms: median(runs.map((r) => r.ttff_ms)),
          fps_avg: median(runs.map((r) => r.fps_avg)),
          fps_p1: median(runs.map((r) => r.fps_p1)),
          mem_peak_mb: median(runs.map((r) => r.mem_peak_mb)),
          bytes_before_ff: median(runs.map((r) => r.bytes_before_ff)),
          runs,
        };
        const dir = path.join(outBase, profile, playerKind);
        fs.mkdirSync(dir, { recursive: true });
        fs.writeFileSync(path.join(dir, `${g.id}.json`), JSON.stringify(summary, null, 2) + "\n");
      }
    }
  }
} finally {
  server.close();
}
