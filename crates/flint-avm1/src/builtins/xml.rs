//! XML (filled in by a later task).

use flint_heap::ObjRef;

use crate::Avm1;

/// An XML node's tree links.
#[derive(Default)]
pub struct XmlNode {
    pub parent: Option<ObjRef>,
    pub children: Vec<ObjRef>,
}

impl XmlNode {
    pub fn trace(&self, out: &mut Vec<ObjRef>) {
        out.extend(self.parent);
        out.extend(self.children.iter().copied());
    }
}

pub fn init(_avm: &mut Avm1) {}
