//! ActionScript 3 inside the player.

use flint_avm2::Pack;

pub const DECLS: Pack = Pack { decls: include_str!("decls.txt"), fns: &[], allocs: &[] };
