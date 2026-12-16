# flint-audio

Sound for the player, without the browser.

- `decode.rs`: the codecs decoded in Rust: uncompressed PCM, ADPCM and Nellymoser (`nellymoser.rs`, adapted from Ruffle's nellymoser-rs; see `NOTICE`). MP3 is left to the page's `decodeAudioData`.
- `stream.rs`: timeline streams. A timeline's `SoundStreamBlock`s are joined into one sound, and each frame remembers where in it the frame starts.
- `lib.rs`: the backend trait the page implements (WebAudio in `flint-web`).

The player keeps all timing (which sounds play, their positions, when they end) on its own clock, so scripts see the same results with or without a backend.
