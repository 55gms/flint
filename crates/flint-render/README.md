# flint-render

The renderer: `flint-core`'s `RenderBackend` on WebGL2, through `glow`. There is no other backend.

| Module | Contents |
| --- | --- |
| `lib.rs` | The backend: draws a frame's `CommandList` |
| `tess.rs` | Shape tessellation with `lyon`, once per scale bucket, kept on the GPU |
| `mask.rs` | Nested masks with the stencil buffer |
| `blend.rs` | Blend modes, by GL blend equation where possible and by shader otherwise |
| `filters.rs`, `shaders/` | Blur, drop shadow, glow, bevel and their gradient forms, colour matrix, convolution, as shader passes between render targets |
| `cache.rs` | Render targets, gradient ramps, and cached layers (`cacheAsBitmap`, filtered subtrees) |
| `bitmap.rs` | `BitmapData` surfaces |
| `later.rs` | Deferred `BitmapData.draw`, so a level that paints many pictures at once does not freeze |

The `avm2` feature adds `bitmap.rs` and `later.rs`, which only ActionScript 3 content needs.
