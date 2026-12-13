// Replays a recorded input script and captures the player at each
// checkpoint.
//
//   node tools/bench/play.mjs --game <id|avm1|avm2|all> --player flint|ref [--out bench/out] [--jobs 2] [--realtime] [--scripts dir] [--angle swiftshader] [--filters]
//
// Reads tools/bench/scripts/<id>.json:
//   { id, events: [{ t, type, x, y, code }], checkpoints: [t, …],
//     tolerance?, notes? }
// `t` is milliseconds from the player's `ready`; x and y are pixels of the
// player element, which is the game's stage fitted inside 800x600 (as
// capture.mjs sizes it); type is move, down, up, keydown or keyup, and
// `code` a KeyboardEvent.code; `player` optionally names the reference to
// use instead of the manifest's (notes say why).
//
// Events replay on a driven clock (clock.js): both players get the same
// time steps, Flint's bench mode draws the same random numbers as the
// Ruffle build, and a slow machine does not change what a game does.
// `--realtime` replays against the wall clock instead. Requests to other
// servers are blocked (the games' own are gone), except for the reference
// player's files. Offline GET responses come from corpus/net/<id>/.
// memory.json records JS heap and Flint wasm bytes at one minute and at the end.
//
// The Ruffle build the reference harness loads draws no filters or blend
// modes, so Flint leaves them out when compared with it (`--filters` draws
// them; frame captures against WAFlash cover them).
//
// Writes <out>/<player>/<id>/cp<n>.png (n from 1) and
// <out>/<player>/<id>/errors.json: the flint:error events, page errors and
// console errors of the run. <player> is flint, ruffle or waflash (`ref` is
// the player the manifest names for the game).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { serve } from "./serve.mjs";
import { fitSize } from "./fit.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const READY_TIMEOUT = 60000;

function arg(name, def) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : def;
}

const game = arg("game", "avm1");
const which = arg("player");
const out = path.resolve(root, arg("out", "bench/out"));
const filters = process.argv.includes("--filters");
const realtime = process.argv.includes("--realtime");
// swiftshader draws the same on every machine; a GPU (metal, gl) is faster.
const angle = arg("angle", "swiftshader");
const JOBS = Number(arg("jobs", "2"));
const PORT = Number(arg("port", "8798"));
if (!["flint", "ref"].includes(which)) {
  console.error("usage: play.mjs --game <id|avm1|avm2|all> --player flint|ref [--out bench/out]");
  process.exit(2);
}

const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
const census = JSON.parse(fs.readFileSync(path.join(root, "census/census.json"), "utf8"));
const info = new Map(census.games.map((g) => [g.id, g]));
const scriptsDir = path.resolve(root, arg("scripts", "tools/bench/scripts"));
const picked = manifest.filter((g) => {
  if (g.status !== "ok") return false;
  if (game === "all") return true;
  if (game === "avm1" || game === "avm2") return info.get(g.id)?.avm === game;
  return game.split(",").includes(g.id);
});
const games = picked.filter((g) => fs.existsSync(path.join(scriptsDir, `${g.id}.json`)));
for (const g of picked) if (!games.includes(g)) console.log(`${g.id}: no script`);
if (!games.length) {
  console.error("no game with a script");
  process.exit(2);
}

const PLAYER_FILES = /^https:\/\/cdn\.jsdelivr\.net\/gh\/55gms\/assets@[0-9a-f]+\/misc\/flash\/(?!swf\/)/;
const refPlayer = (p) => (p === "waflash" ? "waflash" : "ruffle");
const selector = { flint: "#canvas", ruffle: "#player", waflash: "#canvas" };

async function playOne(browser, g) {
  const script = JSON.parse(fs.readFileSync(path.join(scriptsDir, `${g.id}.json`), "utf8"));
  const player = which === "flint" ? "flint" : refPlayer(script.player ?? g.player);
  const dir = path.join(out, player, g.id);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  const [w, h] = fitSize(info.get(g.id)?.stage);
  const page = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 1 });
  const errors = { flint: [], page: [], console: [] };
  page.on("pageerror", (e) => errors.page.push(e.message));
  const own = (url) => url.startsWith(`http://127.0.0.1:${PORT}/`);
  page.on("console", (m) => {
    // A blocked or missing server of the game's is not the player's error.
    const at = m.location().url;
    const gone = at && (!own(at) || (at.includes("/corpus/") && !at.includes(`/${g.id}.swf`)));
    if (m.type() === "error" && !(m.text().startsWith("Failed to load resource") && gone)) errors.console.push(m.text().slice(0, 300));
  });
  const cache = path.join(root, "corpus/net", g.id);
  const cached = new Set(fs.existsSync(cache) ? fs.readdirSync(cache, { withFileTypes: true }).filter((f) => f.isFile()).map((f) => f.name) : []);
  await page.route(
    (url) => !own(url.href) && !PLAYER_FILES.test(url.href) && url.protocol.startsWith("http"),
    (r) => {
      const request = r.request();
      const name = new URL(request.url()).pathname.split("/").pop();
      if (request.method() !== "GET" || !cached.has(name)) return r.abort();
      return r.fulfill({ path: path.join(cache, name), headers: { "access-control-allow-origin": "*" } });
    },
  );
  if (!realtime) await page.addInitScript({ path: path.join(root, "tools/bench/clock.js") });
  await page.exposeFunction("__flintError", (d) => errors.flint.push(d));
  await page.addInitScript(() => {
    document.addEventListener("DOMContentLoaded", () => {
      const c = document.getElementById("canvas");
      if (c) c.addEventListener("flint:error", (e) => window.__flintError(e.detail));
    });
  });
  const q = new URLSearchParams({ swf: `/corpus/${g.id}.swf`, w, h });
  const modern = info.get(g.id)?.avm === "avm2" && (script.player ?? g.player) === "flash-page";
  if (modern) q.set("bundle", "npm");
  if (player === "flint") {
    q.set("bench", "1");
    if (!realtime) q.set("clock", "page");
    if (!filters && refPlayer(script.player ?? g.player) === "ruffle") q.set("plain", "1");
  }
  const size = fs.statSync(path.join(root, "corpus", `${g.id}.swf`)).size;
  const steps = [
    ...script.events.map((e) => ({ t: e.t, e })),
    ...script.checkpoints.map((t, i) => ({ t, cp: i + 1 })),
  ].sort((a, b) => a.t - b.t || (a.cp ? 1 : 0) - (b.cp ? 1 : 0));
  const end = steps.at(-1)?.t ?? 0;
  if (end >= 60000) steps.splice(steps.findIndex((s) => s.t >= 60000), 0, { t: 60000, sample: "minute" });
  steps.push({ t: end, sample: "end" });
  const memory = {};
  const cdp = await page.context().newCDPSession(page);
  try {
    await page.goto(`http://127.0.0.1:${PORT}/tools/bench/harness/${player}.html?${q}`);
    await page.waitForFunction(() => window.__bench, null, { timeout: READY_TIMEOUT });
    if (realtime) {
      await page.evaluate((t) => Promise.race([window.__bench.ready, new Promise((_, r) => setTimeout(() => r(new Error("not ready")), t))]), READY_TIMEOUT);
    } else {
      // Time starts once the whole movie is in and its sounds are decoded.
      await page.evaluate(
        async ({ t, size }) => {
          let ok = false;
          let err = null;
          window.__bench.ready.then(() => (ok = true), (e) => (err = e));
          const real = setTimeout(() => (err = new Error("not ready")), t);
          await window.__clock.idle(() => {
            if (err) throw err;
            return ok && (!window.__player || window.__player.stats().bytesIn >= size);
          });
          clearTimeout(real);
        },
        { t: READY_TIMEOUT, size },
      );
      const rate = player === "flint" ? 0 : info.get(g.id)?.frame_rate;
      if (rate) await page.evaluate((ms) => window.__clock.skip(ms), 1000 / rate);
    }
    const lead = realtime ? 0 : await page.evaluate(() => window.__clock.now());
    const t0 = Date.now();
    const el = page.locator(selector[player]).first();
    const box = await el.boundingBox();
    let late = 0;
    for (const s of steps) {
      if (!realtime) {
        await page.evaluate((t) => window.__clock.to(t), s.t + lead);
        if (s.cp) await page.evaluate(() => window.__clock.present());
      } else {
        const wait = t0 + s.t - Date.now();
        if (wait > 0) await page.waitForTimeout(wait);
        else late = Math.max(late, -wait);
      }
      if (s.sample) {
        // Sample both the instantaneous heap and retained JS. A collection
        // at each boundary avoids comparing different points in V8's GC cycle.
        const before = await cdp.send("Runtime.getHeapUsage");
        await cdp.send("HeapProfiler.collectGarbage");
        const after = await cdp.send("Runtime.getHeapUsage");
        memory[s.sample] = {
          t: s.t,
          jsHeapBeforeGcBytes: before.usedSize,
          jsHeapBytes: after.usedSize,
          wasmBytes: await page.evaluate(() => window.__bench.wasmBytes?.() ?? null),
        };
        fs.writeFileSync(path.join(dir, "memory.json"), JSON.stringify(memory, null, 1) + "\n");
        continue;
      }
      if (s.cp) {
        await el.screenshot({ path: path.join(dir, `cp${s.cp}.png`), animations: "allow" });
        continue;
      }
      const e = s.e;
      if (e.type === "move") await page.mouse.move(box.x + e.x, box.y + e.y);
      else if (e.type === "down") await page.mouse.down();
      else if (e.type === "up") await page.mouse.up();
      else if (e.type === "keydown") await page.keyboard.down(e.code);
      else if (e.type === "keyup") await page.keyboard.up(e.code);
    }
    fs.writeFileSync(path.join(dir, "errors.json"), JSON.stringify(errors, null, 1) + "\n");
    console.log(`${player} ${g.id}: ${script.checkpoints.length} checkpoints, ${script.events.length} events, ${realtime ? `at most ${late} ms late` : `${((Date.now() - t0) / 1000).toFixed(0)} s`}`);
  } catch (err) {
    errors.page.push(`play: ${err.message.split("\n")[0]}`);
    fs.writeFileSync(path.join(dir, "errors.json"), JSON.stringify(errors, null, 1) + "\n");
    console.log(`${player} ${g.id} FAILED: ${err.message.split("\n")[0]}`);
  } finally {
    await page.close();
  }
}

const server = await serve(PORT);
const browser = await chromium.launch({
  args: [...(angle === "swiftshader" ? ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] : [`--use-angle=${angle}`]), "--ignore-gpu-blocklist", "--autoplay-policy=no-user-gesture-required"],
});
const queue = [...games];
await Promise.all(
  Array.from({ length: Math.min(JOBS, queue.length) }, async () => {
    while (queue.length) await playOne(browser, queue.shift());
  }),
);
await browser.close();
server.close();
