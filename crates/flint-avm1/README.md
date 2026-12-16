# flint-avm1

The ActionScript 1 and 2 virtual machine and its built-in objects.

An action block is compiled once into instructions (`compile.rs`): the constant pool is resolved, jumps become instruction indices, and each property read by a constant name gets an inline cache. The interpreter (`interp.rs`) keeps its own frame stack, so a script calling another script never recurses in Rust, and it enforces Flash's script timeout and recursion limit.

The VM knows nothing about the display list. It reaches clips, text fields, sounds and the network through the `Avm1Host` trait, which `flint-core` implements.

| Module | Contents |
| --- | --- |
| `compile.rs` | Action blocks to instructions |
| `interp.rs` | The interpreter: frames, scope chains, `with`/`try`, registers, limits |
| `ops.rs` | Property access, calls and conversions that may run scripts (getters, setters, `valueOf`) |
| `value.rs` | Values, and number formatting and parsing as Flash does them |
| `object.rs` | Heap objects |
| `events.rs` | Host events, timers and queued actions |
| `builtins/` | Global classes and functions: `MovieClip`, `TextField`, `Sound`, `Key`, `Mouse`, `XML`, `LoadVars`, `SharedObject`, `BitmapData`, `flash.geom`, … |
