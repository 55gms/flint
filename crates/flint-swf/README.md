# flint-swf

The SWF parser. It reads a SWF as a stream, chunk by chunk as bytes arrive, so playback can start before the download ends.

- Header, zlib (`CWS`) and LZMA (`ZWS`) compression, inflated on the way in.
- Every tag the hosted games use, parsed into a typed `Tag`. Bitmap, sound and video payloads stay as borrowed slices; decoding them is a later stage's job.
- AVM1 action records and ABC files (ActionScript 3 bytecode).

Bad input is always an `Err`, never a panic. `flint-census check` holds every corpus SWF to that, chunked in different ways, cut short and with flipped bytes.

| Module | Contents |
| --- | --- |
| `stream.rs` | The streaming decoder: signature, header and raw tag records |
| `tag.rs` | The tag catalogue: `Tag`, `parse_tag`, `tag_name` |
| `tags/` | Tag body parsers by family: shapes and morphs, bitmaps, text and fonts, buttons, display list, sound and video, control |
| `types.rs` | Shared records: rectangles, matrices, colours, gradients, blend modes, filters |
| `avm1.rs` | AVM1 action records |
| `abc/` | ABC files and AVM2 opcodes |
| `read.rs` | Byte and bit readers |

Layouts follow the SWF File Format Specification v19 and the AVM2 Overview.
