//! Application domains: where a name's definition is looked up.

use flint_heap::ObjRef;

use crate::Avm2;
use crate::names::{Atom, FxMap, NsId, QName};
use crate::object::Prop;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DomainId(pub u32);

/// The player's own domain, parent of every movie's.
pub const PLAYER: DomainId = DomainId(0);

pub const MIN_DOMAIN_MEMORY_LENGTH: usize = 1024;

#[derive(Default)]
pub struct Domain {
    pub parent: Option<DomainId>,
    /// Definitions by name: the script that makes each.
    pub defs: FxMap<QName, u32>,
    /// The ByteArray `li8` and friends address.
    pub memory: Option<ObjRef>,
    /// Alchemy opcodes can use scratch memory even while the public
    /// domainMemory property is null. Allocate it on first use per domain.
    pub(crate) scratch: Option<Box<[u8; MIN_DOMAIN_MEMORY_LENGTH]>>,
}

impl Avm2 {
    pub fn new_domain(&mut self, parent: Option<DomainId>) -> DomainId {
        self.domains.push(Domain { parent, ..Domain::default() });
        DomainId(self.domains.len() as u32 - 1)
    }

    /// The script defining a name, parents first (a child domain cannot
    /// replace its parent's classes), and the property of its global.
    pub fn find_def(&self, domain: DomainId, name: Atom, nss: &[NsId]) -> Option<(u32, Prop)> {
        let d = &self.domains[domain.0 as usize];
        if let Some(p) = d.parent {
            if let Some(r) = self.find_def(p, name, nss) {
                return Some(r);
            }
        }
        for ns in nss {
            if let Some(s) = d.defs.get(&QName { ns: *ns, name }) {
                let g = self.scripts[*s as usize].class;
                return Some((*s, self.classes[g.0 as usize].find(name, &[*ns])?));
            }
        }
        None
    }
}
