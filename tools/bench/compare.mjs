// Compares Flint's captures with the reference player's.
//
//   node tools/bench/compare.mjs --at <ms> [--game <id>] [--tolerance 2] [--out bench/out]
//
// Runs pixelmatch (threshold 0.1) on <out>/flint/<id>/<ms>.png against the
// reference capture, writes <out>/diff/<id>/<ms>.png and the table
// <out>/compare.md: game, mismatched-pixel percentage, pass/fail.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import pixelmatch from "pixelmatch";
import { PNG } from "pngjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
function arg(name, def) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : def;
}
const at = arg("at", "1500");
const game = arg("game");
const tolerance = Number(arg("tolerance", "2"));
const out = path.resolve(root, arg("out", "bench/out"));

const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
const games = manifest.filter((g) => g.status === "ok" && (!game || g.id === game));
const refPlayer = (p) => (p === "waflash" ? "waflash" : "ruffle");

const read = (f) => (fs.existsSync(f) ? PNG.sync.read(fs.readFileSync(f)) : null);
const why = (f) => {
  const e = f.replace(/\.png$/, ".error.txt");
  return fs.existsSync(e) ? fs.readFileSync(e, "utf8").split("\n")[0] : "no capture";
};

const rows = [];
let pass = 0;
for (const g of games) {
  const ref = refPlayer(g.player);
  const fa = path.join(out, "flint", g.id, `${at}.png`);
  const fb = path.join(out, ref, g.id, `${at}.png`);
  const a = read(fa);
  const b = read(fb);
  let pct = null;
  let note = "";
  if (!a) note = `flint: ${why(fa)}`;
  else if (!b) note = `${ref}: ${why(fb)}`;
  else if (a.width !== b.width || a.height !== b.height) note = `size ${a.width}x${a.height} vs ${b.width}x${b.height}`;
  else {
    const diff = new PNG({ width: a.width, height: a.height });
    const n = pixelmatch(a.data, b.data, diff.data, a.width, a.height, { threshold: 0.1 });
    pct = (100 * n) / (a.width * a.height);
    fs.mkdirSync(path.join(out, "diff", g.id), { recursive: true });
    fs.writeFileSync(path.join(out, "diff", g.id, `${at}.png`), PNG.sync.write(diff));
  }
  const ok = pct !== null && pct <= tolerance;
  if (ok) pass++;
  rows.push(`| ${g.id} | ${ref} | ${pct === null ? "-" : pct.toFixed(2)} | ${ok ? "pass" : "fail"} | ${note.replace(/\|/g, "\\|")} |`);
}

const md = [
  `# Flint vs reference at ${at} ms`,
  "",
  `${pass} of ${games.length} pass at ${tolerance}% mismatched pixels (pixelmatch threshold 0.1).`,
  "",
  "| game | reference | mismatch % | result | note |",
  "| --- | --- | --- | --- | --- |",
  ...rows,
  "",
].join("\n");
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, "compare.md"), md);
console.log(`${pass}/${games.length} pass; wrote ${path.relative(root, path.join(out, "compare.md"))}`);
