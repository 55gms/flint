# Render issues from the library contact sheets

Every shape, morph (ratios 0, 32768, 65535), bitmap and static text of the
62 corpus games, drawn at x0.25, x1 and x8 by Flint (`web/sheet.html`) and
by Ruffle (the page SWFs from `flint-census sheet`), compared cell by cell
with `node tools/bench/compare.mjs --sheet` (pixelmatch threshold 0.1,
a cell is flagged above 10% mismatched pixels).

Run of 2026-12-11: 875 pages, 631,401 cells, 844 flagged (0.13%). Every
flagged cell was looked at; none is a Flint drawing error. The list of wrong
characters is empty. What remains is listed under "Reference differences".

## Fixed

| game | character | what was wrong | fix |
| --- | --- | --- | --- |
| flash-duck-life-2 | 65, 1000 | gradient fill with a singular matrix drawn as nothing | `flint-render` tess: a singular gradient matrix paints the gradient's first colour (Ruffle) |
| flash-duck-life-3 | 2900 | gold and inner fills missing (all-zero gradient matrices) | same |
| papas-papas-freezeria | 447, 449 | singular gradient drawn in its last colour | same |
| flash-1on1soccer | 25 and 32 others | 1-twip outlines stayed hairlines when the shape is scaled up | scaling strokes are at least 20 twips in shape space; width 0 stays a 1 device px hairline |
| flash-gun-mayhem-3, flash-gmayhem2, deal-or-no-deal | many | 10-twip outlines half as thick as the reference | same |
| riddleschool, murder | morphs at ratio 32768 | mid-ratio morph one twip off | `flint-core` morph: interpolated points truncate toward zero, as the reference |

## Reference differences (not Flint errors)

| kind | examples | why Flint is kept as it is |
| --- | --- | --- |
| Strokes thinner than one device pixel | most flags: flash-hobo-5 (247), learn-to-fly shapes, riddle*, scooperia 15687, worlds-hardest-game-2 560, duck-life-4 868 | Flint draws every stroke at least 1 device pixel wide (Flash; plan 2 review focus 2). Ruffle lets them thin into faint anti-aliased lines, so small cells look lighter in Ruffle. At the games' own scale the two agree. |
| Ruffle flattens curves of tiny shapes | fancy-pants-adventure2 4244, henry-stickmin-escaping-the-prison 5095, riddle* morphs at ratio 0/65535 | Ruffle tessellates once at the shape's own size, so a 1-2 px shape loses its curves at x1/x8. Flint tessellates per scale bucket. |
| Seam between two touching fills | murder 427 and its neighbours | Ruffle's anti-aliased triangles leave a light line where fill0 meets fill1; Flash and Flint draw none. |
| Ruffle draws nothing or white | learn-to-fly DefineBitsJPEG3 2511-2541, 2971 (and shapes filled with them, e.g. 2526); learn-to-fly 84 (DefineBitsLossless2, 3467x1352); alien-hominid 262; duck-life-2 743 and similar (DefineShape4 gradient-filled strokes) | Flint draws plausible content. Not checked in-game yet; recheck when plan 3 frames are compared. |
