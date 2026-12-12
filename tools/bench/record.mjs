// Records a person playing a game, for play.mjs to replay.
//
//   node tools/bench/record.mjs --game <id> [--player ref|flint] [--force] [--out file]
//
// Opens the reference player (or Flint) in a headed browser at the size
// the bench uses. Mouse and key events on the player are recorded with
// their time from the player's `ready`. F9 marks a checkpoint (play.mjs
// captures the screen there; mark one after the game saves, where it
// does), F10 ends the session. Writes tools/bench/scripts/<id>.json:
//   { id, recorded, player, size, events: [{ t, type, x, y, code }],
//     checkpoints: [t, …], tolerance, notes }
// An existing script's tolerance and notes are kept; without --force an
// existing script is not overwritten. `--headless` runs a self-check
// (a click, a key, a checkpoint, the end) with no person.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { serve } from "./serve.mjs";
import { fitSize } from "./fit.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

function arg(name, def) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : def;
}

const id = arg("game");
const which = arg("player", "ref");
const force = process.argv.includes("--force");
const headless = process.argv.includes("--headless");
const PORT = Number(arg("port", "8796"));
const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
const census = JSON.parse(fs.readFileSync(path.join(root, "census/census.json"), "utf8"));
const g = manifest.find((m) => m.id === id && m.status === "ok");
if (!g) {
  console.error(`usage: record.mjs --game <id> [--player ref|flint] [--force]; no corpus game ${id}`);
  process.exit(2);
}
const file = arg("out") ? path.resolve(arg("out")) : path.join(root, "tools/bench/scripts", `${id}.json`);
const old = fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : null;
if (old && !force) {
  console.error(`${path.relative(root, file)} exists; pass --force to record over it`);
  process.exit(2);
}

const player = which === "flint" ? "flint" : g.player === "waflash" ? "waflash" : "ruffle";
const sel = { flint: "#canvas", ruffle: "#player", waflash: "#canvas" }[player];
const [w, h] = fitSize(census.games.find((c) => c.id === id)?.stage);

const server = await serve(PORT);
const browser = await chromium.launch({ headless, args: ["--autoplay-policy=no-user-gesture-required"] });
const page = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 1 });
const q = new URLSearchParams({ swf: `/corpus/${id}.swf`, w, h });
if (player === "flint") q.set("bench", "1");
await page.goto(`http://127.0.0.1:${PORT}/tools/bench/harness/${player}.html?${q}`);
await page.waitForFunction(() => window.__bench, null, { timeout: 60000 });
await page.evaluate(() => window.__bench.ready);
console.log(`recording ${id} on ${player} (${w}x${h}): F9 marks a checkpoint, F10 ends`);

// Listeners in the page: times are from here (the player is ready).
const done = page.evaluate(
  ({ sel }) =>
    new Promise((resolve) => {
      const t0 = performance.now();
      const el = document.querySelector(sel);
      const rec = { events: [], checkpoints: [] };
      const t = () => Math.round(performance.now() - t0);
      const xy = (e) => {
        const r = el.getBoundingClientRect();
        return { x: Math.round(e.clientX - r.left), y: Math.round(e.clientY - r.top) };
      };
      let lastMove = -1;
      window.addEventListener(
        "pointermove",
        (e) => {
          // At most one move per 16 ms keeps scripts small.
          const now = t();
          if (now - lastMove < 16) return;
          lastMove = now;
          rec.events.push({ t: now, type: "move", ...xy(e) });
        },
        true,
      );
      window.addEventListener("pointerdown", (e) => e.button === 0 && rec.events.push({ t: t(), type: "move", ...xy(e) }, { t: t(), type: "down" }), true);
      window.addEventListener("pointerup", (e) => e.button === 0 && rec.events.push({ t: t(), type: "move", ...xy(e) }, { t: t(), type: "up" }), true);
      window.addEventListener(
        "keydown",
        (e) => {
          if (e.code === "F9") {
            rec.checkpoints.push(t());
            e.preventDefault();
            return;
          }
          if (e.code === "F10") {
            e.preventDefault();
            resolve(rec);
            return;
          }
          if (!e.repeat) rec.events.push({ t: t(), type: "keydown", code: e.code });
        },
        true,
      );
      window.addEventListener("keyup", (e) => e.code !== "F9" && e.code !== "F10" && rec.events.push({ t: t(), type: "keyup", code: e.code }), true);
    }),
  { sel },
);
if (headless) {
  // Self-check without a person: a click, a key, a checkpoint, the end.
  await page.mouse.move(w / 2, h / 2);
  await page.mouse.down();
  await page.mouse.up();
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("F9");
  await page.keyboard.press("F10");
}
const rec = await done;
const script = {
  id,
  recorded: new Date().toISOString(),
  player,
  size: [w, h],
  events: rec.events,
  checkpoints: rec.checkpoints,
  tolerance: old?.tolerance ?? 2,
  notes: old?.notes ?? "",
};
fs.mkdirSync(path.dirname(file), { recursive: true });
fs.writeFileSync(file, JSON.stringify(script, null, 1) + "\n");
console.log(`wrote ${path.relative(root, file)}: ${rec.events.length} events, ${rec.checkpoints.length} checkpoints`);
await browser.close();
server.close();
