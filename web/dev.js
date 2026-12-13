// Dev viewer: pick a corpus game, play, pause, step, change quality, and
// watch the player's stats. The stage box can be resized by its corner.
//
// Options in the query string:
//   ?game=<id>         the corpus game to load
//   ?movieUrl=<url>    the URL `_url` and SharedObject keys use (the URL
//                      Ruffle was given on the old page, so saves match)
//   ?seed=<json>       {"<localStorage key>": "<value>", …} written before
//                      the first load (imports saves captured from Ruffle)
import init, { FlintPlayer } from "./pkg/flint_web.js";

const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
let player = null;
let canvas = $("canvas");

function fresh() {
  if (player) player.destroy();
  const c = document.createElement("canvas");
  c.id = "canvas";
  canvas.replaceWith(c);
  canvas = c;
  canvas.addEventListener("flint:firstframe", (e) => ($("status").textContent = `first frame ${e.detail.ms.toFixed(0)} ms`));
  canvas.addEventListener("flint:loaded", () => ($("status").textContent += " · loaded"));
  canvas.addEventListener("flint:error", (e) => ($("status").textContent = `error: ${e.detail.message}`));
  const opts = {};
  if (params.get("movieUrl")) opts.movieUrl = params.get("movieUrl");
  if (params.get("bench")) opts.bench = true;
  player = new FlintPlayer(canvas, opts);
  $("methods").replaceChildren();
  $("profile").hidden = typeof player.profile !== "function";
  player.set_quality(Number($("quality").value));
  $("play").textContent = "Pause";
}

function load(id) {
  fresh();
  $("status").textContent = "loading…";
  player.load(`/corpus/${id}.swf`);
  const q = new URLSearchParams(params);
  q.set("game", id);
  q.delete("seed");
  history.replaceState(null, "", `?${q}`);
  window.__player = player;
}

const seed = params.get("seed");
if (seed) {
  for (const [k, v] of Object.entries(JSON.parse(seed))) localStorage.setItem(k, String(v));
}

await init();
const games = (await (await fetch("/corpus/manifest.json")).json()).filter((g) => g.status === "ok");
for (const g of games) {
  const o = document.createElement("option");
  o.value = g.id;
  o.textContent = `${g.id} (${g.player})`;
  $("game").append(o);
}
$("game").value = params.get("game") || games[0].id;
$("game").onchange = () => {
  params.delete("movieUrl");
  load($("game").value);
};
$("play").onclick = () => {
  if ($("play").textContent === "Pause") {
    player.pause();
    $("play").textContent = "Play";
  } else {
    player.play();
    $("play").textContent = "Pause";
  }
};
$("step").onclick = () => {
  player.pause();
  $("play").textContent = "Play";
  player.step();
};
$("quality").onchange = () => player.set_quality(Number($("quality").value));
setInterval(() => {
  if (player) $("stats").textContent = JSON.stringify(player.stats(), null, 1);
}, 250);
load($("game").value);


// Enabled in AVM2 debug builds, or with --features profiler on a release build.
// Closing the panel also stops the interpreter taking timestamps.
const profiler = $("profile");
function refreshProfile() {
  if (profiler.hidden || !player) return;
  const rows = player.profile(profiler.open);
  if (!profiler.open || !rows?.length) return;
  $("methods").replaceChildren(...rows.map(({ method, ms, calls, typed, cached, dynamic }) => {
    const tr = document.createElement("tr");
    if (dynamic * 10 > typed + cached + dynamic) tr.className = "hot";
    for (const value of [method, ms.toFixed(2), calls, typed, cached, dynamic]) {
      tr.insertCell().textContent = value;
    }
    return tr;
  }));
}
profiler.ontoggle = refreshProfile;
setInterval(() => {
  if (profiler.open) refreshProfile();
}, 1000);
