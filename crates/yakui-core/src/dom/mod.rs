//! Defines yakui's DOM, which holds the hierarchy of widgets and their
//! implementation details.

mod debug;
mod dummy;
mod dynamic_scope;
mod root;

use std::any::{type_name, Any, TypeId};
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::{hash_map::Entry, HashMap, VecDeque};
use std::mem::replace;
use std::panic::Location;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use thunderdome::Arena;

use crate::id::WidgetId;
use crate::response::Response;
use crate::widget::{ErasedWidget, Widget};

use self::dummy::DummyWidget;
use self::dynamic_scope::DynamicScope;
use self::root::RootWidget;

/// The DOM that contains the tree of active widgets.
pub struct Dom {
    inner: Rc<DomInner>,
}

struct DomInner {
    nodes: RefCell<Arena<DomNode>>,
    stack: RefCell<Vec<WidgetId>>,
    removed_nodes: RefCell<Vec<WidgetId>>,
    root: WidgetId,
    builds: RefCell<Vec<ChildBuild>>,
    globals: RefCell<HashMap<TypeId, Box<dyn Any>>>,
    dynamic_scope: DynamicScope,
    build_epoch: Cell<u64>,
    widget_phase: Cell<bool>,
    input_phase_depth: Cell<u32>,
}

/// A node in the [`Dom`].
pub struct DomNode {
    /// The widget implementation. Only a subset of the methods from [`Widget`]
    /// are available without downcasting the widget first.
    pub widget: Box<dyn ErasedWidget>,

    /// The parent of this node, if it has one.
    pub parent: Option<WidgetId>,

    /// All of this node's children.
    pub children: Vec<WidgetId>,

    /// Which set of dynamically scoped variables this node is bound to.
    pub dynamic_scope_index: Option<usize>,

    // Keys are local to the parent and this DOM, not application identities.
    key: Option<u64>,

    /// The callsite that called this Widget. Mark functions that create multiple widgets with `#[track_caller]` if you want them to be 'treated' as a single widget.
    /// I.e. all the widgets under that function will share the same callsite (aka that which called said function).
    callsite: &'static Location<'static>,
}

impl Dom {
    /// Create a new, empty DOM.
    pub fn new() -> Self {
        Self {
            inner: Rc::new(DomInner::new()),
        }
    }

    pub(crate) fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }

    /// Start the build phase for the DOM and bind it to the current thread.
    pub fn start(&self) {
        log::debug!("Dom::start()");

        self.inner.dynamic_scope.clear();

        self.inner.removed_nodes.borrow_mut().clear();
        assert!(
            self.inner.builds.borrow().is_empty(),
            "Previous DOM build unfinished"
        );
        self.start_children(self.inner.root);
    }

    /// Marks the point after queued input where the next widget build may
    /// observe staged context resources.
    pub(crate) fn begin_widget_build(&self) {
        self.inner.build_epoch.set(
            self.inner
                .build_epoch
                .get()
                .checked_add(1)
                .expect("DOM build epoch exhausted"),
        );
        self.inner.widget_phase.set(true);
    }

    pub(crate) fn finish_widget_build(&self) {
        self.inner.widget_phase.set(false);
    }

    /// Returns the epoch of the most recently started widget build.
    pub fn build_epoch(&self) -> u64 {
        self.inner.build_epoch.get()
    }

    /// Tells whether widgets are currently being constructed for this DOM.
    pub fn is_building(&self) -> bool {
        self.inner.widget_phase.get() && self.inner.input_phase_depth.get() == 0
    }

    pub(crate) fn begin_input_phase(&self) {
        self.inner.input_phase_depth.set(
            self.inner
                .input_phase_depth
                .get()
                .checked_add(1)
                .expect("DOM input phase depth exhausted"),
        );
    }

    pub(crate) fn finish_input_phase(&self) {
        self.inner.input_phase_depth.set(
            self.inner
                .input_phase_depth
                .get()
                .checked_sub(1)
                .expect("DOM input phase was not active"),
        );
    }

    /// End the DOM's build phase.
    pub fn finish(&self) {
        log::debug!("Dom::finish()");

        self.finish_children(self.inner.root);
        assert!(
            self.inner.builds.borrow().is_empty(),
            "Unclosed widget build"
        );
    }

    /// Tells how many nodes are currently in the DOM.
    pub fn len(&self) -> usize {
        self.inner.nodes.borrow().len()
    }

    /// Tells whether the DOM is empty.
    pub fn is_empty(&self) -> bool {
        self.inner.nodes.borrow().is_empty()
    }

    /// Gives the root widget in the DOM. This widget will always exist.
    pub fn root(&self) -> WidgetId {
        self.inner.root
    }

    /// Gives a list of all of the nodes that were removed in the last update.
    /// This is used for synchronizing state with the primary DOM storage.
    pub(crate) fn removed_nodes(&self) -> Ref<'_, [WidgetId]> {
        let vec = self.inner.removed_nodes.borrow();
        Ref::map(vec, AsRef::as_ref)
    }

    /// Enter the context of the given widget, pushing it onto the stack so that
    /// [`Dom::current`] will report the correct widget.
    pub(crate) fn enter(&self, id: WidgetId) {
        self.inner.stack.borrow_mut().push(id);
    }

    /// Pop the given widget off of the traversal stack. Panics if the widget on
    /// top of the stack is not the one with the given ID.
    pub(crate) fn exit(&self, id: WidgetId) {
        assert_eq!(self.inner.stack.borrow_mut().pop(), Some(id));
    }

    /// If the DOM is being built, tells which widget is currently being built.
    ///
    /// This method only gives valid results when called from inside a
    /// [`Widget`] lifecycle method.
    pub fn current(&self) -> WidgetId {
        let stack = self.inner.stack.borrow();
        stack.last().copied().unwrap_or(self.inner.root)
    }

    /// Returns a reference to the current DOM node. See [`Dom::current`].
    pub fn get_current(&self) -> Ref<'_, DomNode> {
        let nodes = self.inner.nodes.borrow();
        let index = self.current().index();

        Ref::map(nodes, |nodes| nodes.get(index).unwrap())
    }

    /// Get the node with the given widget ID.
    pub fn get(&self, id: WidgetId) -> Option<Ref<'_, DomNode>> {
        let nodes = self.inner.nodes.borrow();
        let index = id.index();

        if id.owner == self.inner.root.owner && nodes.contains(index) {
            Some(Ref::map(nodes, |nodes| nodes.get(index).unwrap()))
        } else {
            None
        }
    }

    /// Get a mutable reference to the node with the given widget ID.
    pub fn get_mut(&self, id: WidgetId) -> Option<RefMut<'_, DomNode>> {
        let nodes = self.inner.nodes.borrow_mut();
        let index = id.index();

        if id.owner == self.inner.root.owner && nodes.contains(index) {
            Some(RefMut::map(nodes, |nodes| nodes.get_mut(index).unwrap()))
        } else {
            None
        }
    }

    /// Get a piece of DOM-global state or initialize it with the given
    /// function.
    ///
    /// This is intended for any state that is global. It's not a perfect fit
    /// for scoped state like themes.
    pub fn get_global_or_init<T, F>(&self, init: F) -> T
    where
        T: 'static + Clone,
        F: FnOnce() -> T,
    {
        let mut globals = self.inner.globals.borrow_mut();
        globals
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(init()))
            .downcast_ref::<T>()
            .expect("DOM global TypeId must match its stored value")
            .clone()
    }

    /// Convenience method for calling [`Dom::begin_widget`] immediately
    /// followed by [`Dom::end_widget`].
    #[track_caller]
    pub fn do_widget<T: Widget>(&self, props: T::Props<'_>) -> Response<T::Response> {
        let response = self.begin_widget::<T>(props);
        self.end_widget::<T>(response.id);
        response
    }

    /// Begin building a widget with the given type and props.
    ///
    /// After calling this method, children can be added to this widget.
    #[track_caller]
    pub fn begin_widget<T: Widget>(&self, props: T::Props<'_>) -> Response<T::Response> {
        self.begin_widget_inner::<T>(None, props)
    }

    /// Begin a widget whose state follows `key` through sibling reordering.
    ///
    /// Keys must be unique among this parent's keyed children in a build.
    /// Identity also includes widget type and callsite; changing either retires
    /// the entire old subtree. Removing a key for a build retires its state;
    /// reinsertion, reparenting and a new DOM create independent lifetimes.
    /// Unkeyed siblings match by their ordinal among unkeyed children.
    /// Keys and WidgetIds are ephemeral and scoped to this DOM.
    ///
    /// # Panics
    /// Panics on duplicate sibling keys, before building the duplicate widget.
    #[track_caller]
    pub fn begin_widget_keyed<T: Widget>(
        &self,
        key: u64,
        props: T::Props<'_>,
    ) -> Response<T::Response> {
        self.begin_widget_inner::<T>(Some(key), props)
    }

    /// Keyed counterpart of [`Dom::do_widget`]. See [`Dom::begin_widget_keyed`].
    #[track_caller]
    pub fn do_widget_keyed<T: Widget>(
        &self,
        key: u64,
        props: T::Props<'_>,
    ) -> Response<T::Response> {
        let response = self.begin_widget_keyed::<T>(key, props);
        self.end_widget::<T>(response.id);
        response
    }

    #[track_caller]
    fn begin_widget_inner<T: Widget>(
        &self,
        key: Option<u64>,
        props: T::Props<'_>,
    ) -> Response<T::Response> {
        let caller = Location::caller();
        log::trace!("begin_widget::<{}>({props:#?}", type_name::<T>());

        let (id, mut widget, callsite) = {
            let mut nodes = self.inner.nodes.borrow_mut();
            let mut builds = self.inner.builds.borrow_mut();
            let build = builds.last_mut().expect("Widget outside DOM build");
            assert_eq!(build.parent, self.current());
            let candidate = if let Some(key) = key {
                let keyed = build.keyed.get_or_insert_with(HashMap::new);
                match keyed.entry(key) {
                    Entry::Occupied(mut entry) => Some(
                        entry
                            .get_mut()
                            .take()
                            .unwrap_or_else(|| panic!("Duplicate sibling widget key {key}")),
                    ),
                    Entry::Vacant(entry) => {
                        entry.insert(None);
                        None
                    }
                }
            } else {
                build.unkeyed.pop_front()
            };
            let candidate = candidate.filter(|&id| {
                let node = nodes.get(id.index()).unwrap();
                if key.is_some()
                    && (node.widget.as_ref().type_id() != TypeId::of::<T>()
                        || node.callsite != caller)
                {
                    remove_subtrees(&mut nodes, &mut self.inner.removed_nodes.borrow_mut(), [id]);
                    false
                } else {
                    true
                }
            });
            let id = candidate.unwrap_or_else(|| {
                WidgetId::new(
                    nodes.insert(DomNode {
                        widget: Box::new(DummyWidget),
                        parent: Some(self.current()),
                        children: Vec::new(),
                        key,
                        dynamic_scope_index: None,
                        callsite: caller,
                    }),
                    self.inner.root.owner,
                )
            });
            nodes
                .get_mut(self.current().index())
                .unwrap()
                .children
                .push(id);
            self.inner.stack.borrow_mut().push(id);

            // Component::update needs mutable access to both the widget and the
            // DOM, so we need to rip the widget out of the tree so we can
            // release our lock.
            let node = nodes.get_mut(id.index()).unwrap();
            let widget = replace(&mut node.widget, Box::new(DummyWidget));

            node.dynamic_scope_index = self.inner.dynamic_scope.current_scope();
            (id, widget, node.callsite)
        };

        self.start_children(id);

        // Potentially recreate the widget, then update it.
        let response = {
            let is_type_different = widget.as_ref().type_id() != TypeId::of::<T>();
            let is_callsite_different = callsite != caller;

            if is_callsite_different || is_type_different {
                widget = Box::new(T::new());
            }

            let widget = widget.as_any_mut().downcast_mut::<T>().unwrap();

            widget.update(props)
        };

        // Quick! Put the widget back, before anyone notices!
        {
            let mut nodes = self.inner.nodes.borrow_mut();
            let node = nodes.get_mut(id.index()).unwrap();
            node.widget = widget;
            node.callsite = caller;
        }

        Response::new(id, response)
    }

    /// Finish building the widget with the given ID. Must be the top of the
    /// stack, with no other widgets pending.
    pub fn end_widget<T: Widget>(&self, id: WidgetId) {
        log::trace!("end_widget::<{}>({id:?})", type_name::<T>());

        let old_top = self.inner.stack.borrow_mut().pop().unwrap_or_else(|| {
            panic!("Cannot end_widget without an in-progress widget.");
        });

        assert!(
            id == old_top,
            "Dom::end_widget did not match the input widget."
        );

        self.finish_children(id);
    }

    fn start_children(&self, id: WidgetId) {
        let mut nodes = self.inner.nodes.borrow_mut();
        let mut old = std::mem::take(&mut nodes.get_mut(id.index()).unwrap().children);
        let mut build = ChildBuild {
            parent: id,
            unkeyed: VecDeque::new(),
            keyed: None,
        };
        for child in old.drain(..) {
            if let Some(key) = nodes.get(child.index()).unwrap().key {
                build
                    .keyed
                    .get_or_insert_with(HashMap::new)
                    .insert(key, Some(child));
            } else {
                build.unkeyed.push_back(child);
            }
        }
        nodes.get_mut(id.index()).unwrap().children = old;
        self.inner.builds.borrow_mut().push(build);
    }

    fn finish_children(&self, id: WidgetId) {
        let build = self
            .inner
            .builds
            .borrow_mut()
            .pop()
            .expect("No widget build");
        assert_eq!(build.parent, id);
        remove_subtrees(
            &mut self.inner.nodes.borrow_mut(),
            &mut self.inner.removed_nodes.borrow_mut(),
            build.unkeyed.into_iter().chain(
                build
                    .keyed
                    .into_iter()
                    .flat_map(|keyed| keyed.into_values().flatten()),
            ),
        );
    }

    /// Returns access to the DOM's dynamic scope container.
    pub fn dynamic_scope(&self) -> &DynamicScope {
        &self.inner.dynamic_scope
    }
}

impl DomInner {
    fn new() -> Self {
        static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("Yakui DOM identity exhausted");
        let mut nodes = Arena::new();
        let root = nodes.insert(DomNode {
            widget: Box::new(RootWidget),
            parent: None,
            children: Vec::new(),
            key: None,
            dynamic_scope_index: None,
            callsite: Location::caller(),
        });

        Self {
            globals: RefCell::new(HashMap::new()),
            nodes: RefCell::new(nodes),
            removed_nodes: RefCell::new(Vec::new()),
            stack: RefCell::new(Vec::new()),
            root: WidgetId::new(root, owner),
            builds: RefCell::new(Vec::new()),
            dynamic_scope: DynamicScope::new(),
            build_epoch: Cell::new(0),
            widget_phase: Cell::new(false),
            input_phase_depth: Cell::new(0),
        }
    }
}

// One candidate index per active parent, and ordered output in DomNode::children.
// Every prior child is indexed/matched/retired once. No sibling scans or inserts.
struct ChildBuild {
    parent: WidgetId,
    unkeyed: VecDeque<WidgetId>,
    // Some(id): previous candidate; None: key claimed in the current build.
    // The same index detects duplicates without a second set of keys.
    keyed: Option<HashMap<u64, Option<WidgetId>>>,
}

fn remove_subtrees(
    nodes: &mut Arena<DomNode>,
    removed_nodes: &mut Vec<WidgetId>,
    roots: impl IntoIterator<Item = WidgetId>,
) {
    let mut queue: VecDeque<_> = roots.into_iter().collect();
    while let Some(id) = queue.pop_front() {
        let node = nodes.remove(id.index()).unwrap();
        removed_nodes.push(id);
        queue.extend(node.children);
    }
}

#[cfg(test)]
mod tests;
