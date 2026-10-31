//! Defines yakui's layout protocol and Layout DOM.

use std::collections::VecDeque;

use glam::Vec2;
use thunderdome::Arena;

use crate::dom::Dom;
use crate::event::EventInterest;
use crate::geometry::{Constraints, Rect};
use crate::id::WidgetId;
use crate::input::{InputState, MouseInterest};
use crate::paint::PaintDom;
use crate::widget::LayoutContext;

/// Contains information on how each widget in the DOM is laid out and what
/// events they're interested in.
#[derive(Debug)]
pub struct LayoutDom {
    nodes: Arena<LayoutDomNode>,
    owner: Option<u64>,
    clip_stack: Vec<WidgetId>,

    unscaled_viewport: Rect,
    scale_factor: f32,

    pub(crate) interest_mouse: MouseInterest,
}

/// A node in a [`LayoutDom`].
#[derive(Debug)]
pub struct LayoutDomNode {
    /// The bounding rectangle of the node in logical pixels.
    pub rect: Rect,

    /// This node will clip its descendants to its bounding rectangle.
    pub clipping_enabled: bool,

    /// This node is the beginning of a new layer, and all of its descendants
    /// should be hit tested and painted with higher priority.
    pub new_layer: bool,

    /// This node is clipped to the region defined by the given node.
    pub clipped_by: Option<WidgetId>,

    /// What events the widget reported interest in.
    pub event_interest: EventInterest,
}

impl LayoutDom {
    /// Create an empty `LayoutDom`.
    pub fn new() -> Self {
        Self {
            nodes: Arena::new(),
            owner: None,
            clip_stack: Vec::new(),

            unscaled_viewport: Rect::ONE,
            scale_factor: 1.0,

            interest_mouse: MouseInterest::new(),
        }
    }

    pub(crate) fn sync_removals(&mut self, removals: &[WidgetId]) {
        for id in removals {
            self.nodes.remove(id.index());
        }
    }

    /// Get a widget's layout information.
    pub fn get(&self, id: WidgetId) -> Option<&LayoutDomNode> {
        (self.owner == Some(id.owner))
            .then(|| self.nodes.get(id.index()))
            .flatten()
    }

    /// Get a mutable reference to a widget's layout information.
    pub fn get_mut(&mut self, id: WidgetId) -> Option<&mut LayoutDomNode> {
        if self.owner != Some(id.owner) {
            return None;
        }
        self.nodes.get_mut(id.index())
    }

    /// Set the viewport of the DOM in unscaled units.
    pub fn set_unscaled_viewport(&mut self, view: Rect) {
        self.unscaled_viewport = view;
    }

    /// Set the scale factor to use for layout.
    pub fn set_scale_factor(&mut self, scale: f32) {
        self.scale_factor = scale;
    }

    /// Get the currently active scale factor.
    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Get the viewport in scaled units.
    pub fn viewport(&self) -> Rect {
        Rect::from_pos_size(
            self.unscaled_viewport.pos() / self.scale_factor,
            self.unscaled_viewport.size() / self.scale_factor,
        )
    }

    /// Get the viewport in unscaled units.
    pub fn unscaled_viewport(&self) -> Rect {
        self.unscaled_viewport
    }

    /// Tells how many nodes are currently in the `LayoutDom`.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Tells whether the `LayoutDom` is currently empty.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Calculate the layout of all elements in the given DOM.
    pub fn calculate_all(&mut self, dom: &Dom, input: &InputState, paint: &PaintDom) {
        profiling::scope!("LayoutDom::calculate_all");
        log::debug!("LayoutDom::calculate_all()");

        if self.owner != Some(dom.root().owner) {
            self.nodes.clear();
            self.owner = Some(dom.root().owner);
        }
        self.clip_stack.clear();
        self.interest_mouse.clear();

        let constraints = Constraints::tight(self.viewport().size());

        self.calculate(dom, input, paint, dom.root(), constraints);
        self.resolve_positions(dom);
    }

    /// Calculate the layout of a specific widget.
    ///
    /// This function must only be called from
    /// [`Widget::layout`][crate::widget::Widget::layout] and should only be
    /// called once per widget per layout pass.
    ///
    /// # Panics
    /// Panics if `dom` is not the owner of this layout pass, or `id` does not
    /// identify a live widget in that DOM.
    pub fn calculate(
        &mut self,
        dom: &Dom,
        input: &InputState,
        paint: &PaintDom,
        id: WidgetId,
        constraints: Constraints,
    ) -> Vec2 {
        self.assert_dom_owner(dom);
        let dom_node = dom
            .get(id)
            .expect("Widget does not belong to the layout DOM");
        dom.enter(id);

        let context = LayoutContext {
            dom,
            input,
            layout: self,
            paint,
        };

        let size = dom_node.widget.layout(context, constraints);

        // If the widget called new_layer() during layout, it will be on top of
        // the mouse interest layer stack.
        let new_layer = self.interest_mouse.current_layer_root() == Some(id);

        // Mouse interest will be registered into the layout created by the
        // widget if there is one.
        let event_interest = dom_node.widget.event_interest();
        if event_interest.intersects(EventInterest::MOUSE_ALL) {
            self.interest_mouse.insert(id, event_interest);
        }

        // If the widget created a new layer, we're done with it now, so it's
        // time to clean it up.
        if new_layer {
            self.interest_mouse.pop_layer();
        }

        // If the widget called enable_clipping() during layout, it will be on
        // top of the clip stack at this point.
        let clipping_enabled = self.clip_stack.last() == Some(&id);

        // If this node enabled clipping, the next node under that is the node
        // that clips this one.
        let clipped_by = if clipping_enabled {
            self.clip_stack.iter().nth_back(2).copied()
        } else {
            self.clip_stack.last().copied()
        };

        self.nodes.insert_at(
            id.index(),
            LayoutDomNode {
                rect: Rect::from_pos_size(Vec2::ZERO, size),
                clipping_enabled,
                new_layer,
                clipped_by,
                event_interest,
            },
        );

        if clipping_enabled {
            self.clip_stack.pop();
        }

        dom.exit(id);
        size
    }

    /// Enables clipping for the currently active widget.
    ///
    /// # Panics
    /// Panics if `dom` is not the owner of this layout pass.
    pub fn enable_clipping(&mut self, dom: &Dom) {
        self.assert_dom_owner(dom);
        self.clip_stack.push(dom.current());
    }

    /// Put this widget and its children into a new layer.
    ///
    /// # Panics
    /// Panics if `dom` is not the owner of this layout pass.
    pub fn new_layer(&mut self, dom: &Dom) {
        self.assert_dom_owner(dom);
        self.interest_mouse.push_layer(dom.current());
    }

    /// Set the position of a widget. Stale or foreign DOM handles are ignored.
    pub fn set_pos(&mut self, id: WidgetId, pos: Vec2) {
        if let Some(node) = self.get_mut(id) {
            node.rect.set_pos(pos);
        }
    }

    fn assert_dom_owner(&self, dom: &Dom) {
        assert_eq!(
            self.owner,
            Some(dom.root().owner),
            "Foreign DOM in layout pass"
        );
    }

    fn resolve_positions(&mut self, dom: &Dom) {
        let mut queue = VecDeque::new();

        queue.push_back((dom.root(), Vec2::ZERO));

        while let Some((id, parent_pos)) = queue.pop_front() {
            if let Some(layout_node) = self.nodes.get_mut(id.index()) {
                let node = dom.get(id).unwrap();
                layout_node
                    .rect
                    .set_pos(layout_node.rect.pos() + parent_pos);

                queue.extend(node.children.iter().map(|&id| (id, layout_node.rect.pos())));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::Widget;

    #[derive(Debug)]
    struct Leaf;

    impl Widget for Leaf {
        type Props<'a> = ();
        type Response = ();

        fn new() -> Self {
            Self
        }
        fn update(&mut self, _: ()) {}
    }

    fn fixture() -> (Dom, WidgetId, LayoutDom) {
        let dom = Dom::new();
        dom.start();
        let id = dom.do_widget::<Leaf>(()).id;
        dom.finish();
        let mut layout = LayoutDom::new();
        layout.calculate_all(&dom, &InputState::new(), &PaintDom::new());
        (dom, id, layout)
    }

    #[test]
    fn set_pos_rejects_foreign_handles_but_positions_local_widgets() {
        let (_a, foreign, a_layout) = fixture();
        let (_b, local, mut b_layout) = fixture();
        assert_eq!(
            foreign.index(),
            local.index(),
            "exercise matching arena slots"
        );
        assert_ne!(foreign.owner, local.owner);
        let original_a = a_layout.get(foreign).unwrap().rect;
        let original_b = b_layout.get(local).unwrap().rect;

        b_layout.set_pos(foreign, Vec2::new(12., 34.));
        assert_eq!(b_layout.get(local).unwrap().rect, original_b);
        assert_eq!(a_layout.get(foreign).unwrap().rect, original_a);

        let position = Vec2::new(56., 78.);
        b_layout.set_pos(local, position);
        assert_eq!(b_layout.get(local).unwrap().rect.pos(), position);
        assert_eq!(b_layout.get(local).unwrap().rect.size(), original_b.size());
    }

    #[test]
    fn foreign_dom_cannot_mutate_layout_pass_state() {
        let (a, foreign, _) = fixture();
        let (b, local, mut layout) = fixture();
        let original = layout.get(local).unwrap().rect;
        for operation in 0..4 {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match operation {
                    0 => {
                        layout.calculate(
                            &a,
                            &InputState::new(),
                            &PaintDom::new(),
                            foreign,
                            Constraints::none(),
                        );
                    }
                    1 => layout.enable_clipping(&a),
                    2 => layout.new_layer(&a),
                    3 => {
                        layout.calculate(
                            &b,
                            &InputState::new(),
                            &PaintDom::new(),
                            foreign,
                            Constraints::none(),
                        );
                    }
                    _ => unreachable!(),
                }));
            assert!(result.is_err(), "foreign DOM operation {operation}");
            assert_eq!(layout.get(local).unwrap().rect, original);
            assert!(layout.clip_stack.is_empty());
            assert!(layout.interest_mouse.current_layer_root().is_none());
            assert_eq!(a.current(), a.root(), "no foreign traversal was entered");
            assert_eq!(
                b.current(),
                b.root(),
                "invalid handles cannot enter traversal"
            );
        }
    }
}
