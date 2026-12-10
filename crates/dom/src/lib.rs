//! Arena DOM (ADR 0002) and a tree-construction subset. See docs/implementation-status.md.
#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId {
    pub index: u32,
    pub generation: u32,
}

/// Element namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ns {
    Html,
    Svg,
    MathMl,
    /// Any other namespace (XML documents); such elements get no HTML semantics.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeData {
    Document,
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
    Element {
        name: String,
        attrs: Vec<(String, String)>,
        ns: Ns,
    },
    /// Template contents (WHATWG: a separate DocumentFragment). Stored as the only child of
    /// its `template` element; DOM APIs must not expose it as a child.
    DocumentFragment,
    Text(String),
    Comment(String),
    ProcessingInstruction {
        target: String,
        data: String,
    },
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
    /// Incremented by every mutation (style/layout invalidation, stale-reference checks).
    pub epoch: u64,
    pub mode: QuirksMode,
    /// Interaction state (not part of the tree): focused and hovered elements, and form
    /// control state (HTML "value" and "checkedness", distinct from the content attributes).
    pub focused: Option<NodeId>,
    pub hovered: Option<NodeId>,
    values: std::collections::HashMap<NodeId, String>,
    checked: std::collections::HashMap<NodeId, bool>,
}

/// Document mode (DOM "mode"), set by the parser from the DOCTYPE (HTML 13.2.6.4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuirksMode {
    #[default]
    NoQuirks,
    Quirks,
    LimitedQuirks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomError {
    HierarchyRequest,
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Unsupported(&'static str),
    LimitExceeded(&'static str),
    /// XML well-formedness error (fatal by definition).
    Xml(String),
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
            epoch: 0,
            mode: QuirksMode::NoQuirks,
            focused: None,
            hovered: None,
            values: Default::default(),
            checked: Default::default(),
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
            ns: Ns::Html,
            name: name.into(),
            attrs: vec![],
        })
    }

    /// `document.createElementNS(namespace, name)` (DOM): the qualified name is
    /// stored verbatim; SVG/MathML/HTML namespaces map to the typed variants,
    /// anything else is `Other`. An empty namespace means null (HTML namespace
    /// for elements in HTML documents per spec adjusted-name rules; we store
    /// Html, matching the HTML-documents createElementNS behavior).
    pub fn create_element_ns(&mut self, namespace: Option<&str>, name: &str) -> NodeId {
        let ns = match namespace {
            None | Some("") | Some("http://www.w3.org/1999/xhtml") => Ns::Html,
            Some("http://www.w3.org/2000/svg") => Ns::Svg,
            Some("http://www.w3.org/1998/Math/MathML") => Ns::MathMl,
            Some(_) => Ns::Other,
        };
        self.new_node(NodeData::Element {
            ns,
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
    pub fn ns(&self, id: NodeId) -> Option<Ns> {
        match &self.node(id)?.data {
            NodeData::Element { ns, .. } => Some(*ns),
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
    pub fn find_first(&self, name: &str) -> Option<NodeId> {
        self.descendants(self.root)
            .into_iter()
            .find(|n| self.name(*n) == Some(name))
    }

    /// Descendants of `id` in tree order (excluding `id`).
    pub fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = vec![];
        let mut stack: Vec<NodeId> = self
            .node(id)
            .map(|n| n.children.iter().rev().copied().collect())
            .unwrap_or_default();
        while let Some(n) = stack.pop() {
            let Some(node) = self.node(n) else { continue };
            // Template contents are not descendants of the template element.
            if node.data == NodeData::DocumentFragment {
                continue;
            }
            out.push(n);
            stack.extend(node.children.iter().rev());
        }
        out
    }

    pub fn is_inclusive_ancestor(&self, a: NodeId, mut b: NodeId) -> bool {
        loop {
            if a == b {
                return true;
            }
            match self.node(b).and_then(|n| n.parent) {
                Some(p) => b = p,
                None => return false,
            }
        }
    }

    /// DOM "pre-insert" subset: hierarchy and reference checks, then insertion.
    pub fn insert_before(
        &mut self,
        parent: NodeId,
        child: NodeId,
        reference: Option<NodeId>,
    ) -> Result<(), DomError> {
        let ok_parent = matches!(
            self.node(parent).map(|n| &n.data),
            Some(NodeData::Element { .. } | NodeData::Document | NodeData::DocumentFragment)
        );
        if !ok_parent || self.node(child).is_none() || self.is_inclusive_ancestor(child, parent) {
            return Err(DomError::HierarchyRequest);
        }
        if matches!(self.node(child).unwrap().data, NodeData::Document) {
            return Err(DomError::HierarchyRequest);
        }
        if let Some(r) = reference {
            if self.node(r).and_then(|n| n.parent) != Some(parent) {
                return Err(DomError::NotFound);
            }
        }
        if reference == Some(child) {
            return Ok(());
        }
        self.detach(child);
        let pos = match reference {
            Some(r) => self
                .node(parent)
                .unwrap()
                .children
                .iter()
                .position(|c| *c == r)
                .unwrap(),
            None => self.node(parent).unwrap().children.len(),
        };
        self.node_mut(child).unwrap().parent = Some(parent);
        self.node_mut(parent).unwrap().children.insert(pos, child);
        self.epoch += 1;
        Ok(())
    }

    pub fn remove_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), DomError> {
        if self.node(child).and_then(|n| n.parent) != Some(parent) {
            return Err(DomError::NotFound);
        }
        self.detach(child);
        self.epoch += 1;
        Ok(())
    }

    pub fn attr(&self, id: NodeId, k: &str) -> Option<&str> {
        match &self.node(id)?.data {
            NodeData::Element { attrs, .. } => {
                attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
            }
            _ => None,
        }
    }

    /// All attributes of an element as (name, value) pairs, in document order.
    pub fn attrs(&self, id: NodeId) -> Vec<(String, String)> {
        match &self.node(id).map(|n| &n.data) {
            Some(NodeData::Element { attrs, .. }) => attrs.clone(),
            _ => vec![],
        }
    }

    pub fn set_attr(&mut self, id: NodeId, k: &str, v: &str) {
        if let Some(Node {
            data: NodeData::Element { attrs, .. },
            ..
        }) = self.node_mut(id)
        {
            match attrs.iter_mut().find(|(a, _)| a == k) {
                Some(e) => e.1 = v.to_string(),
                None => attrs.push((k.to_string(), v.to_string())),
            }
            self.epoch += 1;
        }
    }

    pub fn remove_attr(&mut self, id: NodeId, k: &str) {
        if let Some(Node {
            data: NodeData::Element { attrs, .. },
            ..
        }) = self.node_mut(id)
        {
            attrs.retain(|(a, _)| a != k);
            self.epoch += 1;
        }
    }

    /// Set character data of a Text/Comment node.
    pub fn set_data(&mut self, id: NodeId, v: &str) {
        if let Some(n) = self.node_mut(id) {
            match &mut n.data {
                NodeData::Text(t) | NodeData::Comment(t) => *t = v.to_string(),
                _ => return,
            }
            self.epoch += 1;
        }
    }

    /// Current value of a form control: the dirty value if set, otherwise the default
    /// (textarea: its text content; others: the `value` attribute).
    pub fn control_value(&self, id: NodeId) -> String {
        if let Some(v) = self.values.get(&id) {
            return v.clone();
        }
        match self.name(id) {
            Some("textarea") => self.text_content(id),
            Some("select") => {
                // The first selected option, or the first option.
                let opts: Vec<NodeId> = self
                    .descendants(id)
                    .into_iter()
                    .filter(|n| self.name(*n) == Some("option"))
                    .collect();
                let pick = opts
                    .iter()
                    .copied()
                    .find(|o| self.attr(*o, "selected").is_some())
                    .or(opts.first().copied());
                pick.map(|o| {
                    self.attr(o, "value")
                        .map(String::from)
                        .unwrap_or_else(|| self.text_content(o).trim().to_string())
                })
                .unwrap_or_default()
            }
            _ => self.attr(id, "value").unwrap_or("").to_string(),
        }
    }
    pub fn set_control_value(&mut self, id: NodeId, v: String) {
        self.values.insert(id, v);
        self.epoch += 1;
    }
    /// Checkedness of a checkbox/radio (default: the `checked` attribute).
    pub fn checkedness(&self, id: NodeId) -> bool {
        self.checked
            .get(&id)
            .copied()
            .unwrap_or_else(|| self.attr(id, "checked").is_some())
    }
    pub fn set_checkedness(&mut self, id: NodeId, v: bool) {
        self.checked.insert(id, v);
        self.epoch += 1;
    }
    pub fn set_focused(&mut self, id: Option<NodeId>) {
        if self.focused != id {
            self.focused = id;
            self.epoch += 1;
        }
    }
    pub fn set_hovered(&mut self, id: Option<NodeId>) {
        if self.hovered != id {
            self.hovered = id;
            self.epoch += 1;
        }
    }

    pub fn text_content(&self, id: NodeId) -> String {
        match self.node(id).map(|n| &n.data) {
            Some(NodeData::Text(t)) | Some(NodeData::Comment(t)) => t.clone(),
            Some(NodeData::ProcessingInstruction { data, .. }) => data.clone(),
            Some(NodeData::Document) | Some(NodeData::Doctype { .. }) | None => String::new(),
            Some(NodeData::Element { .. }) | Some(NodeData::DocumentFragment) => self
                .descendants(id)
                .into_iter()
                .filter_map(|n| match &self.node(n).unwrap().data {
                    NodeData::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect(),
        }
    }

    /// Replace all children with a single text node (or nothing for "").
    pub fn set_text_content(&mut self, id: NodeId, v: &str) {
        match self.node(id).map(|n| &n.data) {
            Some(NodeData::Text(_)) | Some(NodeData::Comment(_)) => self.set_data(id, v),
            Some(NodeData::Element { .. }) => {
                for c in self.node(id).unwrap().children.clone() {
                    self.detach(c);
                }
                if !v.is_empty() {
                    let t = self.new_node(NodeData::Text(v.to_string()));
                    self.append(id, t);
                }
                self.epoch += 1;
            }
            _ => {}
        }
    }

    /// HTML fragment serialization (WHATWG 13.3) of `id`'s children, HTML namespace only.
    pub fn inner_html(&self, id: NodeId) -> String {
        let mut out = String::new();
        let raw = matches!(
            self.name(id),
            Some("style" | "script" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext")
        );
        for c in self
            .node(id)
            .map(|n| n.children.clone())
            .unwrap_or_default()
        {
            self.serialize(c, raw, &mut out);
        }
        out
    }

    fn serialize(&self, id: NodeId, raw_parent: bool, out: &mut String) {
        const VOID: &[&str] = &[
            "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img",
            "input", "keygen", "link", "meta", "param", "source", "track", "wbr",
        ];
        let Some(n) = self.node(id) else { return };
        match &n.data {
            NodeData::Text(t) if raw_parent => out.push_str(t),
            NodeData::DocumentFragment => out.push_str(&self.inner_html(id)),
            NodeData::ProcessingInstruction { target, data } => {
                out.push_str("<?");
                out.push_str(target);
                out.push(' ');
                out.push_str(data);
                out.push('>');
            }
            NodeData::Text(t) => {
                for ch in t.chars() {
                    match ch {
                        '&' => out.push_str("&amp;"),
                        '\u{a0}' => out.push_str("&nbsp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        c => out.push(c),
                    }
                }
            }
            NodeData::Comment(c) => {
                out.push_str("<!--");
                out.push_str(c);
                out.push_str("-->");
            }
            NodeData::Doctype { name: d, .. } => {
                out.push_str("<!DOCTYPE ");
                out.push_str(d);
                out.push('>');
            }
            NodeData::Document => out.push_str(&self.inner_html(id)),
            NodeData::Element { name, attrs, .. } => {
                out.push('<');
                out.push_str(name);
                for (k, v) in attrs {
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    for ch in v.chars() {
                        match ch {
                            '&' => out.push_str("&amp;"),
                            '\u{a0}' => out.push_str("&nbsp;"),
                            '"' => out.push_str("&quot;"),
                            c => out.push(c),
                        }
                    }
                    out.push('"');
                }
                out.push('>');
                if VOID.contains(&name.as_str()) {
                    return;
                }
                out.push_str(&self.inner_html(id));
                out.push_str("</");
                out.push_str(name);
                out.push('>');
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
                NodeData::DocumentFragment => out.push_str("#template-content"),
                NodeData::Doctype { name, .. } => out.push_str(&format!("<!DOCTYPE {name}>")),
                NodeData::ProcessingInstruction { target, data } => {
                    out.push_str(&format!("<?{target} {data}>"))
                }
                NodeData::Element { name, attrs, .. } => {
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
pub use builder::{parse, parse_fragment, parse_with, ParseOptions, FOREIGN_ATTRS};
mod xml;
pub use xml::{parse_xml, MATHML_NS, SVG_NS, XHTML_NS};

#[cfg(test)]
mod tests;
