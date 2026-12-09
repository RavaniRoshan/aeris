//! Flexbox layout (CSS Flexible Box Layout 1). Placeholder until the flex slice lands: flex
//! containers are laid out as block containers (reported as unsupported).
use crate::boxtree::BoxId;
use crate::flow::Engine;
use crate::{Fragment, Level};

impl Engine<'_> {
    pub fn layout_flex(
        &mut self,
        b: BoxId,
        border_w: f32,
        cbh: Option<f32>,
        stretch_h: Option<f32>,
        level: Level,
    ) -> Fragment {
        self.note("flex layout (laid out as block)");
        self.layout_flow_root(b, border_w, cbh, stretch_h, level)
    }
    pub fn flex_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let kids = self.t.get(b).children.clone();
        let (mut mn, mut mx) = (0.0f32, 0.0f32);
        for k in kids {
            let (a, z) = self.intrinsic_outer(k);
            mn = mn.max(a);
            mx = mx.max(z);
        }
        (mn, mx)
    }
}
