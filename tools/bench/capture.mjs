// Screenshots a player at fixed times after it is ready.
//
//   node tools/bench/capture.mjs --game <id|all> --player flint|ref --at <ms,...> [--out bench/out]
//
// Writes <out>/<player>/<id>/<ms>.png, where <player> is flint, ruffle or
// waflash: `ref` means the player the manifest names for the game
// (`flash-page` and `ruffle` -> ruffle, `waflash` -> waflash). Each game
// is shown at its stage's aspect ratio fitted inside 800x600, DPR 1, so
// no player letterboxes. A game that fails gets <ms>.error.txt instead.
//
//   node tools/bench/capture.mjs --sheet --game <id|all> --player flint|ref [--at 1000]
//
// captures library contact sheets instead, one shot per page, into
// <out>/sheet/<player>/<id>/<page>.png: Flint draws web/sheet.html, and the
// reference is always Ruffle, drawing the page SWFs `flint-census sheet`
// wrote to <out>/sheets/<id>/ (run that first).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { serve } from "./serve.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const PORT = Number(arg("port", "8797"));
const READY_TIMEOUT = 60000;
const JOBS = Number(arg("jobs", "3"));

function arg(name, def) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : def;
}

const game = arg("game", "all");
const resume = process.argv.includes("--resume");
const sheetMode = process.argv.includes("--sheet");
const which = arg("player");
const at = (arg("at", "1500") || "").split(",").map(Number).filter((n) => n >= 0).sort((a, b) => a - b);
const out = path.resolve(root, arg("out", "bench/out"));
if (!["flint", "ref"].includes(which) || !at.length) {
  console.error("usage: capture.mjs --game <id|all> --player flint|ref --at <ms,...> [--out bench/out]");
  process.exit(2);
}

const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
const census = JSON.parse(fs.readFileSync(path.join(root, "census/census.json"), "utf8"));
const stages = new Map(census.games.map((g) => [g.id, g.stage]));
const games = manifest.filter((g) => g.status === "ok" && (game === "all" || game.split(",").includes(g.id)));
if (!games.length) {
  console.error(`no corpus game ${game}`);
  process.exit(2);
}

const refPlayer = (p) => (p === "waflash" ? "waflash" : "ruffle");
const selector = { flint: "#canvas", ruffle: "#player", waflash: "#canvas" };

export function fitSize(stage) {
  const [sw, sh] = stage && stage[0] > 0 && stage[1] > 0 ? stage : [800, 600];
  const s = Math.min(800 / sw, 600 / sh);
  return [Math.max(1, Math.round(sw * s)), Math.max(1, Math.round(sh * s))];
}

async function captureSheet(browser, g) {
  const player = which === "flint" ? "flint" : "ruffle";
  const index = path.join(out, "sheets", g.id, "index.json");
  if (!fs.existsSync(index)) {
    console.log(`${g.id}: no ${path.relative(root, index)}; run flint-census sheet`);
    return;
  }
  const { width: w, height: h, pages } = JSON.parse(fs.readFileSync(index, "utf8"));
  const dir = path.join(out, "sheet", player, g.id);
  fs.mkdirSync(dir, { recursive: true });
  if (!resume) for (const f of fs.readdirSync(dir)) fs.rmSync(path.join(dir, f));
  const settle = at[0];
  for (let n = 0; n < pages.length; n++) {
    if (resume && fs.existsSync(path.join(dir, `${n}.png`))) continue;
    fs.rmSync(path.join(dir, `${n}.error.txt`), { force: true });
    if (!(await sheetPage(browser, player, g, n, w, h, dir, settle))) await sheetPage(browser, player, g, n, w, h, dir, settle);
  }
  console.log(`${player} ${g.id} ${pages.length} pages`);
}

/** One contact-sheet page; false (and <page>.error.txt) when it fails. */
async function sheetPage(browser, player, g, n, w, h, dir, settle) {
  {
    const page = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 1 });
    const errors = [];
    page.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`));
    const url =
      player === "flint"
        ? `/web/sheet.html?${new URLSearchParams({ game: g.id, page: n, bench: 1 })}`
        : `/tools/bench/harness/ruffle.html?${new URLSearchParams({ swf: `/bench/out/sheets/${g.id}/${n}.swf`, w, h })}`;
    try {
      await page.goto(`http://127.0.0.1:${PORT}${url}`);
      await page.waitForFunction(() => window.__bench, null, { timeout: READY_TIMEOUT });
      await page.evaluate((t) => Promise.race([window.__bench.ready, new Promise((_, r) => setTimeout(() => r(new Error("not ready")), t))]), READY_TIMEOUT);
      if (player !== "flint") await page.waitForTimeout(settle);
      const el = page.locator(player === "flint" ? "#wrap" : "#player").first();
      await el.screenshot({ path: path.join(dir, `${n}.png`), animations: "allow", timeout: 120000 });
      fs.rmSync(path.join(dir, `${n}.error.txt`), { force: true });
      return true;
    } catch (e) {
      fs.writeFileSync(path.join(dir, `${n}.error.txt`), [e.message, ...errors].join("\n") + "\n");
      console.log(`${player} ${g.id} page ${n} FAILED: ${e.message.split("\n")[0]}`);
      return false;
    } finally {
      await page.close();
    }
  }
}

async function captureOne(browser, g) {
  const player = which === "flint" ? "flint" : refPlayer(g.player);
  const dir = path.join(out, player, g.id);
  fs.mkdirSync(dir, { recursive: true });
  for (const f of fs.readdirSync(dir)) fs.rmSync(path.join(dir, f));
  const [w, h] = fitSize(stages.get(g.id));
  const page = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 1 });
  const errors = [];
  page.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`));
  page.on("console", (m) => m.type() === "error" && errors.push(`console: ${m.text().slice(0, 300)}`));
  const q = new URLSearchParams({ swf: `/corpus/${g.id}.swf`, w, h });
  if (player === "flint") q.set("bench", "1");
  try {
    await page.goto(`http://127.0.0.1:${PORT}/tools/bench/harness/${player}.html?${q}`);
    await page.waitForFunction(() => window.__bench, null, { timeout: READY_TIMEOUT });
    await page.evaluate((t) => Promise.race([window.__bench.ready, new Promise((_, r) => setTimeout(() => r(new Error("not ready")), t))]), READY_TIMEOUT);
    const t0 = Date.now();
    const el = page.locator(selector[player]).first();
    for (const ms of at) {
      const wait = t0 + ms - Date.now();
      if (wait > 0) await page.waitForTimeout(wait);
      await el.screenshot({ path: path.join(dir, `${ms}.png`), animations: "allow" });
    }
    const frame = await page.evaluate(() => window.__bench.frame());
    console.log(`${player} ${g.id} ${w}x${h} ok (frame ${frame})`);
  } catch (e) {
    const msg = [`${e.message}`, ...errors].join("\n");
    for (const ms of at) fs.writeFileSync(path.join(dir, `${ms}.error.txt`), msg + "\n");
    console.log(`${player} ${g.id} FAILED: ${e.message.split("\n")[0]}`);
  } finally {
    await page.close();
  }
}

const server = await serve(PORT);
const browser = await chromium.launch({
  args: [
    "--use-angle=swiftshader",
    "--enable-unsafe-swiftshader",
    "--ignore-gpu-blocklist",
    "--autoplay-policy=no-user-gesture-required",
  ],
});
const queue = [...games];
await Promise.all(
  Array.from({ length: Math.min(JOBS, queue.length) }, async () => {
    while (queue.length) await (sheetMode ? captureSheet : captureOne)(browser, queue.shift());
  }),
);
await browser.close();
server.close();
