//! Arena DOM (ADR 0002) and a tree-construction subset. See docs/implementation-status.md.
#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId {
    pub index: u32,
    pub generation: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeData {
    Document,
    Doctype(String),
    Element {
        name: String,
        attrs: Vec<(String, String)>,
    },
    Text(String),
    Comment(String),
}

#[derive(Debug)]
pub struct Node {
    pub data: NodeData,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
}

struct Slot {
    generation: u32,
    node: Option<Node>,
}

pub struct Document {
    slots: Vec<Slot>,
    free: Vec<u32>,
    pub root: NodeId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Unsupported(&'static str),
    LimitExceeded(&'static str),
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let mut d = Document {
            slots: vec![],
            free: vec![],
            root: NodeId {
                index: 0,
                generation: 0,
            },
        };
        d.root = d.new_node(NodeData::Document);
        d
    }
    pub fn new_node(&mut self, data: NodeData) -> NodeId {
        let node = Node {
            data,
            parent: None,
            children: vec![],
        };
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.node = Some(node);
            NodeId {
                index,
                generation: slot.generation,
            }
        } else {
            let index = u32::try_from(self.slots.len()).expect("node arena exceeds u32");
            self.slots.push(Slot {
                generation: 0,
                node: Some(node),
            });
            NodeId {
                index,
                generation: 0,
            }
        }
    }
    pub fn create_element(&mut self, name: &str) -> NodeId {
        self.new_node(NodeData::Element {
            name: name.into(),
            attrs: vec![],
        })
    }
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        let slot = self.slots.get(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_ref()
    }
    fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let slot = self.slots.get_mut(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_mut()
    }
    pub fn name(&self, id: NodeId) -> Option<&str> {
        match &self.node(id)?.data {
            NodeData::Element { name, .. } => Some(name),
            _ => None,
        }
    }
    /// Append `child` as last child of `parent`. Returns false for stale ids.
    pub fn append(&mut self, parent: NodeId, child: NodeId) -> bool {
        if self.node(parent).is_none() || self.node(child).is_none() {
            return false;
        }
        self.detach(child);
        self.node_mut(child).unwrap().parent = Some(parent);
        self.node_mut(parent).unwrap().children.push(child);
        true
    }
    pub fn detach(&mut self, id: NodeId) {
        let Some(p) = self.node(id).and_then(|n| n.parent) else {
            return;
        };
        if let Some(pn) = self.node_mut(p) {
            pn.children.retain(|c| *c != id);
        }
        if let Some(n) = self.node_mut(id) {
            n.parent = None;
        }
    }
    /// Detach and free `id` and its subtree. Old ids become stale.
    pub fn remove(&mut self, id: NodeId) {
        if self.node(id).is_none() || id == self.root {
            return;
        }
        self.detach(id);
        let mut stack = vec![id];
        while let Some(x) = stack.pop() {
            let slot = &mut self.slots[x.index as usize];
            if let Some(n) = slot.node.take() {
                stack.extend(n.children);
                slot.generation = slot.generation.wrapping_add(1);
                self.free.push(x.index);
            }
        }
    }
    pub fn live_nodes(&self) -> usize {
        self.slots.iter().filter(|s| s.node.is_some()).count()
    }
    /// Deterministic indented dump used by tests and the CLI.
    pub fn snapshot(&self) -> String {
        let mut out = String::new();
        let mut stack = vec![(self.root, 0usize)];
        while let Some((id, depth)) = stack.pop() {
            let Some(n) = self.node(id) else { continue };
            for _ in 0..depth {
                out.push_str("  ");
            }
            match &n.data {
                NodeData::Document => out.push_str("#document"),
                NodeData::Doctype(name) => out.push_str(&format!("<!DOCTYPE {name}>")),
                NodeData::Element { name, attrs } => {
                    out.push('<');
                    out.push_str(name);
                    for (k, v) in attrs {
                        out.push_str(&format!(" {k}=\"{}\"", v.replace('"', "&quot;")));
                    }
                    out.push('>');
                }
                NodeData::Text(t) => out.push_str(&format!("{t:?}")),
                NodeData::Comment(c) => out.push_str(&format!("<!-- {c} -->")),
            }
            out.push('\n');
            for c in n.children.iter().rev() {
                stack.push((*c, depth + 1));
            }
        }
        out
    }
}

mod builder;
pub use builder::parse;

#[cfg(test)]
mod tests;
