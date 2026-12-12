// The size a game is shown at on the bench: its stage's aspect ratio
// fitted inside 800x600, so no player letterboxes.
export function fitSize(stage) {
  const [sw, sh] = stage && stage[0] > 0 && stage[1] > 0 ? stage : [800, 600];
  const s = Math.min(800 / sw, 600 / sh);
  return [Math.max(1, Math.round(sw * s)), Math.max(1, Math.round(sh * s))];
}
