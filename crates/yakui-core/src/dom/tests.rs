use super::*;

// State probes are ordinary widgets built through the actual DOM API. The
// expected identities below follow parent/key lifetimes, not candidate indexes.
#[derive(Debug)]
struct Counter(u64);
impl Widget for Counter {
    type Props<'a> = ();
    type Response = u64;
    fn new() -> Self {
        Self(0)
    }
    fn update(&mut self, _: ()) -> u64 {
        self.0 += 1;
        self.0
    }
}
#[derive(Debug)]
struct Other;
impl Widget for Other {
    type Props<'a> = ();
    type Response = ();
    fn new() -> Self {
        Self
    }
    fn update(&mut self, _: ()) {}
}
fn counter(dom: &Dom, key: u64) -> Response<u64> {
    dom.do_widget_keyed::<Counter>(key, ())
}
fn changed_callsite(dom: &Dom, key: u64) -> Response<u64> {
    dom.do_widget_keyed::<Counter>(key, ())
}
fn unkeyed(dom: &Dom) -> Response<u64> {
    dom.do_widget::<Counter>(())
}
fn parent(dom: &Dom, key: u64) -> Response<u64> {
    dom.begin_widget_keyed::<Counter>(key, ())
}

#[test]
fn mixed_siblings_use_independent_keyed_and_unkeyed_namespaces() {
    let dom = Dom::new();
    let frame = |keys: &[u64]| {
        dom.start();
        let a = unkeyed(&dom);
        let keyed: Vec<_> = keys.iter().map(|&key| counter(&dom, key)).collect();
        let b = unkeyed(&dom);
        dom.finish();
        (a, b, keyed)
    };
    let (a, b, keys) = frame(&[7, 8]);
    let (c, d, changed) = frame(&[9, 8, 7]);
    assert_eq!((a.id, b.id), (c.id, d.id));
    assert_eq!((c.into_inner(), d.into_inner()), (2, 2));
    assert_eq!(changed[1].id, keys[1].id);
    assert_eq!(changed[2].id, keys[0].id);
    assert_eq!(*changed[0], 1);
    assert!(dom.removed_nodes().is_empty());
}

#[test]
fn duplicate_keys_panic_before_aliasing_or_updating_first_widget() {
    let dom = Dom::new();
    dom.start();
    let a = counter(&dom, 7);
    let before = dom.len();
    let duplicate = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| counter(&dom, 7)));
    assert!(duplicate.is_err());
    assert_eq!(dom.len(), before);
    dom.finish();
    dom.start();
    let b = counter(&dom, 7);
    dom.finish();
    assert_eq!(a.id, b.id);
    assert_eq!(*b, 2);
}

#[test]
fn keyed_type_or_callsite_change_retires_entire_subtree() {
    for change_type in [true, false] {
        let dom = Dom::new();
        dom.start();
        let root = parent(&dom, 7);
        let nested = counter(&dom, 1);
        dom.end_widget::<Counter>(root.id);
        dom.finish();
        dom.start();
        let new_id = if change_type {
            dom.do_widget_keyed::<Other>(7, ()).id
        } else {
            changed_callsite(&dom, 7).id
        };
        dom.finish();
        assert_ne!(root.id, new_id);
        assert!(dom.get(root.id).is_none());
        assert!(dom.get(nested.id).is_none());
        assert_eq!(dom.removed_nodes().len(), 2);
        // Removal records are per-frame, not retained lifetime history.
        dom.start();
        dom.finish();
        assert_eq!(dom.removed_nodes().len(), 1);
        dom.start();
        dom.finish();
        assert!(dom.removed_nodes().is_empty());
    }
}

#[test]
fn nested_keys_are_parent_local_and_reparenting_starts_new_lifetime() {
    let dom = Dom::new();
    let frame = |child_at: u64| {
        dom.start();
        let mut result = None;
        for key in [10, 20] {
            let p = parent(&dom, key);
            if key == child_at {
                result = Some(counter(&dom, 1));
            }
            dom.end_widget::<Counter>(p.id);
        }
        dom.finish();
        result.unwrap()
    };
    let a = frame(10);
    let b = frame(20);
    assert_ne!(a.id, b.id);
    assert_eq!(*b, 1);
    assert!(dom.get(a.id).is_none());
    let c = frame(10);
    assert_ne!(a.id, c.id);
    assert_eq!(*c, 1);
    // Equal keys at different parents coexist.
    dom.start();
    let mut ids = Vec::new();
    for key in [10, 20] {
        let p = parent(&dom, key);
        ids.push(counter(&dom, 1).id);
        dom.end_widget::<Counter>(p.id);
    }
    dom.finish();
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn all_unkeyed_widgets_keep_positional_state_and_retire_suffix() {
    let dom = Dom::new();
    let frame = |n| {
        dom.start();
        let ids: Vec<_> = (0..n).map(|_| unkeyed(&dom)).collect();
        dom.finish();
        ids
    };
    let a = frame(3);
    let b = frame(2);
    assert_eq!(a[0].id, b[0].id);
    assert_eq!(a[1].id, b[1].id);
    assert_eq!(*b[0], 2);
    assert_eq!(*b[1], 2);
    assert!(dom.get(a[2].id).is_none());
    let c = frame(3);
    assert_ne!(a[2].id, c[2].id);
    assert_eq!(*c[2], 1);
}

#[test]
fn contexts_reject_foreign_handles_including_root() {
    let a = Dom::new();
    let b = Dom::new();
    a.start();
    let x = counter(&a, 1);
    a.finish();
    b.start();
    let y = counter(&b, 1);
    b.finish();
    assert_ne!(x.id, y.id);
    assert!(b.get(x.id).is_none());
    assert!(a.get_mut(y.id).is_none());
    assert!(a.get(b.root()).is_none());
}

#[test]
fn dom_globals_are_lazy_type_keyed_and_reused() {
    let dom = Dom::new();
    let calls = std::cell::Cell::new(0);

    assert_eq!(
        dom.get_global_or_init(|| {
            calls.set(calls.get() + 1);
            17_u32
        }),
        17
    );
    assert_eq!(
        dom.get_global_or_init(|| {
            calls.set(calls.get() + 1);
            99_u32
        }),
        17
    );
    assert_eq!(dom.get_global_or_init(|| 17_u64), 17_u64);
    assert_eq!(calls.get(), 1);
}

#[test]
fn dom_globals_are_independent_and_live_with_dom_clones() {
    let first = Dom::new();
    let first_clone = first.clone();
    let second = Dom::new();
    let first_global = first.get_global_or_init(|| std::rc::Rc::new(()));
    let weak = std::rc::Rc::downgrade(&first_global);
    let second_global = second.get_global_or_init(|| std::rc::Rc::new(()));

    assert!(!std::rc::Rc::ptr_eq(&first_global, &second_global));
    drop(first_global);
    drop(first);
    assert!(weak.upgrade().is_some());
    drop(first_clone);
    assert!(weak.upgrade().is_none());
}
