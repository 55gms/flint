# flint-avm2

The ActionScript 3 virtual machine.

- **Linking** (`link.rs`, `domain.rs`): ABC pools are interned and classes are built the first time something needs them, in application domains.
- **Verifying and compiling** (`verify.rs`, `lower.rs`, `ir.rs`): each method is run abstractly to find the type of every local and stack slot, then compiled to a register IR in which `int`, `Number` and `Boolean` are unboxed and typed slot access is a direct index. Untyped code falls back to lookup by name.
- **Interpreting** (`interp.rs`): calls between AS3 functions stay in one loop.
- **Native classes** (`natives.rs`): declared in a small text format and bound to Rust functions by name. This crate has those that need no display list, in `builtins/`: `Object`, `Array`, `Vector`, `String`, `Number`, `Date`, `RegExp`, `JSON`, `XML` (E4X), `ByteArray`, AMF, `Dictionary`, `Proxy` and reflection. `flint-core` adds `flash.display`, `flash.events`, `flash.net` and the rest through the `Host` trait.

No part of the standard library is ActionScript interpreted at start-up.

[`COVERAGE.md`](COVERAGE.md) lists every top-level and `flash.*` class the hosted AS3 games name, with the members they use. `flint-census coverage` checks it against the native tables.
