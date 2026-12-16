# flint-heap

The script heap both virtual machines use.

- An arena of objects addressed by `ObjRef`, with a mark-sweep collector.
- Interned names (`Atom`). Each has a case-folded twin, because names in SWF 6 and older ignore case.
- Hidden classes (`shape.rs`): objects given the same properties in the same order share a shape mapping each name to a slot, so reading a property by a known name is an index. An object with very many names, or one that has had a property deleted, switches to a dictionary of its own (`props.rs`).
