use crate::dom::Dom;
use crate::event::{Event, EventResponse};
use crate::geometry::{Rect, Vec2};
use crate::id::ManagedTextureId;
use crate::input::{InputState, InvalidInputScope};
use crate::layout::LayoutDom;
use crate::paint::{PaintDom, PaintLimits, Texture};
use crate::{context, WidgetId};

/// The entrypoint for yakui.
#[derive(Debug)]
pub struct Yakui {
    dom: Dom,
    layout: LayoutDom,
    paint: PaintDom,
    input: InputState,
}

impl Yakui {
    /// Creates a new yakui State.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            dom: Dom::new(),
            layout: LayoutDom::new(),
            paint: PaintDom::new(),
            input: InputState::new(),
        }
    }

    /// Create a new `Yakui` that shares resources with this one.
    pub fn fork(&self) -> Self {
        Self {
            paint: self.paint.fork(),
            ..Self::new()
        }
    }

    /// Handles the given event. Returns `true` if the event was sunk by yakui
    /// and should not be processed by the application.
    pub fn handle_event(&mut self, event: Event) -> bool {
        log::debug!("State::handle_event({event:?})");

        context::bind_dom(&self.dom);
        self.dom.begin_input_phase();

        if let Event::ViewportChanged(viewport) = &event {
            self.layout.set_unscaled_viewport(*viewport);
        }

        let response = self.input.handle_event(&self.dom, &self.layout, event);

        self.dom.finish_input_phase();
        context::unbind_dom();
        response == EventResponse::Sink
    }

    /// Whether this key's original physical press still belongs to the current
    /// focus. See [`InputState::key_held`].
    pub fn key_held(&self, key: crate::input::KeyCode) -> bool {
        self.input.key_held(key)
    }

    /// The current focused widget. This is a local DOM handle, not application identity.
    pub fn focused_widget(&self) -> Option<WidgetId> {
        self.input.focus()
    }

    /// The exclusive input root, including a retired root that still blocks input.
    pub fn input_scope(&self) -> Option<WidgetId> {
        self.input.input_scope()
    }

    /// Restrict input and navigation to one live subtree, or explicitly clear it.
    ///
    /// Call between DOM builds. Changing the root cancels held gestures, repeats
    /// and queued activations and clears focus. A known pointer position survives
    /// the transition so a fresh press does not require pointer movement.
    /// Reapplying the same live root is inert. Invalid roots leave state unchanged.
    /// If the installed root is later removed, input stays blocked until an
    /// explicit clear or valid replacement. Clearing never restores focus or
    /// replays input; callers may request a still-live focus afterwards.
    /// Scoped input is consumed even outside the root's rectangle.
    pub fn set_input_scope(&mut self, root: Option<WidgetId>) -> Result<(), InvalidInputScope> {
        context::bind_dom(&self.dom);
        self.dom.begin_input_phase();
        let result = self.input.set_input_scope(&self.dom, &self.layout, root);
        self.dom.finish_input_phase();
        context::unbind_dom();
        result
    }

    /// Creates a texture for use within yakui.
    pub fn add_texture(&mut self, texture: Texture) -> ManagedTextureId {
        self.paint.add_texture(texture)
    }

    /// Set the size of the surface the yakui is being rendered onto.
    pub fn set_surface_size(&mut self, size: Vec2) {
        self.paint.set_surface_size(size);
    }

    /// Return the current size of the primary surface.
    pub fn surface_size(&self) -> Vec2 {
        self.paint.surface_size()
    }

    /// Set the size and position of the viewport in physical units.
    pub fn set_unscaled_viewport(&mut self, view: Rect) {
        self.layout.set_unscaled_viewport(view);
        self.paint.set_unscaled_viewport(view);
    }

    /// Retrieve the scale factor currently used by yakui.
    pub fn scale_factor(&self) -> f32 {
        self.layout.scale_factor()
    }

    /// Manually sets the scale factor used for laying out widgets.
    ///
    /// Platform integrations will usually do this automatically. If you'd like
    /// to override that value, like to enable the user to set their own UI
    /// scale, this is the method to use.
    pub fn set_scale_factor(&mut self, factor: f32) {
        self.layout.set_scale_factor(factor);
        self.paint.set_scale_factor(factor);
    }

    /// Starts building the DOM on this thread.
    ///
    /// Once this method is called, widgets can be created on this thread and
    /// they will automatically be linked to this State.
    ///
    /// When finished, call [`Dom::finish`].
    pub fn start(&mut self) {
        self.dom.start();
        self.dom.begin_input_phase();
        self.input.start(&self.dom, &self.layout);
        self.dom.finish_input_phase();
        self.dom.begin_widget_build();
        self.paint.start();

        context::bind_dom(&self.dom);
    }

    /// Finishes building the DOM. Must be called on a thread that previously
    /// called [`Dom::start`].
    ///
    /// This method will finalize the DOM for this frame and compute layouts.
    pub fn finish(&mut self) {
        context::unbind_dom();

        self.dom.finish();
        self.layout.sync_removals(&self.dom.removed_nodes());
        context::bind_dom(&self.dom);
        self.dom.begin_input_phase();
        self.input.sync_scope(&self.dom, &self.layout);
        self.dom.finish_input_phase();
        context::unbind_dom();
        self.layout
            .calculate_all(&self.dom, &self.input, &self.paint);
        context::bind_dom(&self.dom);
        self.dom.begin_input_phase();
        self.input.finish(&self.dom, &self.layout);
        self.dom.finish_input_phase();
        self.dom.finish_widget_build();
        context::unbind_dom();
    }

    /// Calculates the geometry needed to render the current state and gives
    /// access to the [`PaintDom`], which holds information about how to paint
    /// widgets.
    pub fn paint(&mut self) -> &PaintDom {
        self.paint.paint_all(&self.dom, &self.layout);
        &self.paint
    }

    /// Returns access to the state's DOM.
    pub fn dom(&self) -> &Dom {
        &self.dom
    }

    /// Returns access to the state's Layout DOM.
    pub fn layout_dom(&self) -> &LayoutDom {
        &self.layout
    }

    /// Returns access to the state's Paint DOM.
    pub fn paint_dom(&self) -> &PaintDom {
        &self.paint
    }

    /// Sets the paint limits, should be called once by rendering backends.
    pub fn set_paint_limit(&mut self, limits: PaintLimits) {
        self.paint.set_limit(limits)
    }

    /// Tells whether a widget is currently looking for text input, like a
    /// focused textbox.
    pub fn text_input_enabled(&self) -> bool {
        self.input.text_input_enabled()
    }

    /// Gets the text cursor, if any.
    pub fn get_text_cursor(&self) -> Option<(Rect, i32)> {
        self.input.get_text_cursor()
    }

    /// Requests focus of a specific widget, or clears focus if `None`.
    pub fn request_focus(&mut self, id: Option<WidgetId>) {
        self.handle_event(Event::RequestFocus(id));
    }
}
