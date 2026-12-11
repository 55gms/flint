# Flint

Flint is a from-scratch Flash player written in Rust and compiled to WebAssembly, built for the 55GMS games site to replace Ruffle and WAFlash. It parses SWF files as a stream, then runs AVM1 and AVM2 content in the browser. The design is in docs/superpowers/specs/2026-12-10-flint-flash-player-design.md in the 55GMS repo.
