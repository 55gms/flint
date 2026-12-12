// Replays a recorded input script and captures the player at each
// checkpoint.
//
//   node tools/bench/play.mjs --game <id|avm1|all> --player flint|ref [--out bench/out] [--jobs 2]
//
// Reads tools/bench/scripts/<id>.json:
//   { id, events: [{ t, type, x, y, code }], checkpoints: [t, …],
//     tolerance?, notes? }
// `t` is milliseconds from the player's `ready`; x and y are pixels of the
// player element, which is the game's stage fitted inside 800x600 (as
// capture.mjs sizes it); type is move, down, up, keydown or keyup, and
// `code` a KeyboardEvent.code. Events replay against the wall clock on
// both players. Flint runs in bench mode (seeded random, fixed clock).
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
const JOBS = Number(arg("jobs", "2"));
const PORT = Number(arg("port", "8798"));
if (!["flint", "ref"].includes(which)) {
  console.error("usage: play.mjs --game <id|avm1|all> --player flint|ref [--out bench/out]");
  process.exit(2);
}

const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
const census = JSON.parse(fs.readFileSync(path.join(root, "census/census.json"), "utf8"));
const info = new Map(census.games.map((g) => [g.id, g]));
const scriptsDir = path.join(root, "tools/bench/scripts");
const picked = manifest.filter((g) => {
  if (g.status !== "ok") return false;
  if (game === "all") return true;
  if (game === "avm1") return info.get(g.id)?.avm === "avm1";
  return game.split(",").includes(g.id);
});
const games = picked.filter((g) => fs.existsSync(path.join(scriptsDir, `${g.id}.json`)));
for (const g of picked) if (!games.includes(g)) console.log(`${g.id}: no script`);
if (!games.length) {
  console.error("no game with a script");
  process.exit(2);
}

const refPlayer = (p) => (p === "waflash" ? "waflash" : "ruffle");
const selector = { flint: "#canvas", ruffle: "#player", waflash: "#canvas" };

async function playOne(browser, g) {
  const script = JSON.parse(fs.readFileSync(path.join(scriptsDir, `${g.id}.json`), "utf8"));
  const player = which === "flint" ? "flint" : refPlayer(g.player);
  const dir = path.join(out, player, g.id);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  const [w, h] = fitSize(info.get(g.id)?.stage);
  const page = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 1 });
  const errors = { flint: [], page: [], console: [] };
  page.on("pageerror", (e) => errors.page.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.console.push(m.text().slice(0, 300)));
  await page.exposeFunction("__flintError", (d) => errors.flint.push(d));
  await page.addInitScript(() => {
    document.addEventListener("DOMContentLoaded", () => {
      const c = document.getElementById("canvas");
      if (c) c.addEventListener("flint:error", (e) => window.__flintError(e.detail));
    });
  });
  const q = new URLSearchParams({ swf: `/corpus/${g.id}.swf`, w, h });
  if (player === "flint") q.set("bench", "1");
  const steps = [
    ...script.events.map((e) => ({ t: e.t, e })),
    ...script.checkpoints.map((t, i) => ({ t, cp: i + 1 })),
  ].sort((a, b) => a.t - b.t || (a.cp ? 1 : 0) - (b.cp ? 1 : 0));
  try {
    await page.goto(`http://127.0.0.1:${PORT}/tools/bench/harness/${player}.html?${q}`);
    await page.waitForFunction(() => window.__bench, null, { timeout: READY_TIMEOUT });
    await page.evaluate((t) => Promise.race([window.__bench.ready, new Promise((_, r) => setTimeout(() => r(new Error("not ready")), t))]), READY_TIMEOUT);
    const t0 = Date.now();
    const el = page.locator(selector[player]).first();
    const box = await el.boundingBox();
    let late = 0;
    for (const s of steps) {
      const wait = t0 + s.t - Date.now();
      if (wait > 0) await page.waitForTimeout(wait);
      else late = Math.max(late, -wait);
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
    console.log(`${player} ${g.id}: ${script.checkpoints.length} checkpoints, ${script.events.length} events, at most ${late} ms late`);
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
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist", "--autoplay-policy=no-user-gesture-required"],
});
const queue = [...games];
await Promise.all(
  Array.from({ length: Math.min(JOBS, queue.length) }, async () => {
    while (queue.length) await playOne(browser, queue.shift());
  }),
);
await browser.close();
server.close();
