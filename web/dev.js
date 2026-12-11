// Dev viewer: pick a corpus game, play, pause, step, change quality, and
// watch the player's stats. The stage box can be resized by its corner.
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
  player = new FlintPlayer(canvas);
  player.set_quality(Number($("quality").value));
  $("play").textContent = "Pause";
}

function load(id) {
  fresh();
  $("status").textContent = "loading…";
  player.load(`/corpus/${id}.swf`);
  history.replaceState(null, "", `?game=${encodeURIComponent(id)}`);
  window.__player = player;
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
$("game").onchange = () => load($("game").value);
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
