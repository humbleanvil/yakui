//! Real stock widgets, real DOM/layout/input; no parallel reconciliation model.
use std::collections::BTreeMap;
use yakui::{
    context,
    event::Event,
    input::{KeyCode, Modifiers, MouseButton},
    widgets, Constraints, Vec2, WidgetId, Yakui,
};

#[derive(Default)]
struct Row {
    container: Option<WidgetId>,
    button: Option<WidgetId>,
    editor: Option<WidgetId>,
    scroll: Option<WidgetId>,
    content: Option<WidgetId>,
    draft: String,
    active: bool,
}
struct Panel {
    ui: Yakui,
    rows: BTreeMap<u64, Row>,
    actions: Vec<u64>,
}
impl Panel {
    fn new() -> Self {
        let mut ui = Yakui::new();
        ui.set_surface_size(Vec2::new(800., 800.));
        Self {
            ui,
            rows: BTreeMap::new(),
            actions: Vec::new(),
        }
    }
    fn build(&mut self, order: &[u64]) {
        self.actions.clear();
        self.ui.start();
        yakui::column(|| {
            // Static/unkeyed siblings must not consume keyed candidate slots.
            yakui::label("static before");
            for &key in order {
                let row = self.rows.entry(key).or_default();
                let dom = context::dom();
                let scope =
                    dom.begin_widget_keyed::<widgets::ListWidget>(key, widgets::List::column());
                row.container = Some(scope.id);
                let response = yakui::button(format!("row {key}"));
                row.button = Some(response.id);
                if response.clicked {
                    self.actions.push(key);
                }
                let response = widgets::TextBox::new().show(row.draft.as_str());
                row.editor = Some(response.id);
                row.active = response.active;
                if let Some(text) = response.into_inner().text {
                    row.draft = text;
                }
                yakui::constrained(Constraints::tight(Vec2::new(300., 60.)), || {
                    row.scroll = Some(
                        widgets::Scrollable::vertical()
                            .show(|| {
                                row.content = Some(
                                    yakui::column(|| {
                                        for i in 0..12 {
                                            yakui::label(format!("{key}/{i}"));
                                        }
                                    })
                                    .id,
                                );
                            })
                            .id,
                    );
                });
                dom.end_widget::<widgets::ListWidget>(scope.id);
            }
            yakui::label("static after");
        });
        self.ui.finish();
    }
    fn point(&mut self, key: u64) {
        let id = self.rows[&key].button.unwrap();
        let p = self.ui.layout_dom().get(id).unwrap().rect.center();
        self.ui.handle_event(Event::CursorMoved(Some(p)));
    }
    fn mouse(&mut self, down: bool) {
        self.ui.handle_event(Event::MouseButtonChanged {
            button: MouseButton::One,
            down,
        });
    }
    fn key(&mut self, key: KeyCode, down: bool) {
        self.ui.handle_event(Event::KeyChanged {
            key,
            down,
            modifiers: None,
        });
    }
    fn tap(&mut self, key: KeyCode) {
        self.key(key, true);
        self.key(key, false);
    }
    fn scroll(&self, key: u64) -> f32 {
        let row = &self.rows[&key];
        let layout = self.ui.layout_dom();
        layout.get(row.content.unwrap()).unwrap().rect.pos().y
            - layout.get(row.scroll.unwrap()).unwrap().rect.pos().y
    }
}

#[test]
fn nested_editor_focus_cursor_selection_and_scroll_follow_key() {
    let mut p = Panel::new();
    p.rows.entry(1).or_default().draft = "alpha".into();
    p.rows.entry(2).or_default().draft = "bravo".into();
    p.build(&[1, 2]);
    let editor = p.rows[&1].editor.unwrap();
    let scroll = p.rows[&1].scroll.unwrap();
    p.ui.request_focus(Some(editor));
    p.tap(KeyCode::Home);
    p.tap(KeyCode::ArrowRight);
    p.ui.handle_event(Event::KeyChanged {
        key: KeyCode::ArrowRight,
        down: true,
        modifiers: Some(Modifiers::SHIFT),
    });
    p.key(KeyCode::ArrowRight, false);
    let pos = p.ui.layout_dom().get(scroll).unwrap().rect.center();
    p.ui.handle_event(Event::CursorMoved(Some(pos)));
    p.ui.handle_event(Event::MouseScroll {
        delta: Vec2::new(0., 40.),
    });
    p.build(&[1, 2]);
    assert_eq!(p.scroll(1), -40.);
    p.build(&[2, 1]);
    assert_eq!(p.rows[&1].editor, Some(editor));
    assert_eq!(p.rows[&1].scroll, Some(scroll));
    assert_eq!(p.scroll(1), -40.);
    assert_eq!(p.scroll(2), 0.);
    assert!(p.rows[&1].active);
    p.ui.handle_event(Event::TextInput('X'));
    p.build(&[2, 1]);
    assert_eq!(
        p.rows[&1].draft, "aXpha",
        "cursor and selection stayed in editor A"
    );
    assert_eq!(p.rows[&2].draft, "bravo");
}

#[test]
fn stationary_pointer_reorder_cannot_release_another_rows_press() {
    let mut p = Panel::new();
    p.build(&[1, 2]);
    p.point(1);
    p.mouse(true);
    let ids = [p.rows[&1].button, p.rows[&2].button];
    p.build(&[2, 1]);
    assert_eq!(ids, [p.rows[&1].button, p.rows[&2].button]);
    // No CursorMoved: the new layout itself must refresh intersections.
    p.mouse(false);
    p.build(&[2, 1]);
    assert!(p.actions.is_empty());
    p.point(2);
    p.mouse(true);
    p.mouse(false);
    p.build(&[2, 1]);
    assert_eq!(p.actions, [2]);
}

#[test]
fn moved_target_may_activate_only_when_released_over_original_key() {
    let mut p = Panel::new();
    p.build(&[1, 2]);
    p.point(1);
    p.mouse(true);
    p.build(&[2, 1]);
    p.point(1);
    p.mouse(false);
    p.build(&[2, 1]);
    assert_eq!(p.actions, [1]);
    p.point(1);
    p.mouse(true);
    p.ui.handle_event(Event::CursorMoved(Some(Vec2::new(799., 799.))));
    p.mouse(false);
    p.build(&[2, 1]);
    assert!(p.actions.is_empty());
}

#[test]
fn removed_subtree_cannot_receive_late_events_or_reuse_state() {
    let mut p = Panel::new();
    p.build(&[1, 2]);
    let editor = p.rows[&1].editor.unwrap();
    let button = p.rows[&1].button.unwrap();
    p.point(1);
    p.mouse(true);
    p.ui.request_focus(Some(editor));
    p.build(&[2]);
    assert!(p.ui.dom().get(editor).is_none());
    assert!(p.ui.layout_dom().get(editor).is_none());
    assert!(!p.ui.text_input_enabled());
    p.ui.handle_event(Event::TextInput('X'));
    p.mouse(false);
    p.build(&[2, 1]);
    assert_ne!(p.rows[&1].editor, Some(editor));
    assert_ne!(p.rows[&1].button, Some(button));
    assert!(!p.rows[&1].active);
    assert!(p.rows[&1].draft.is_empty());
    assert!(p.actions.is_empty());
}

#[test]
fn queued_response_stays_with_survivor_and_is_discarded_on_removal_or_cancel() {
    for remove in [false, true] {
        let mut p = Panel::new();
        p.build(&[1, 2]);
        p.point(1);
        p.mouse(true);
        p.mouse(false);
        p.build(if remove { &[2] } else { &[2, 1] });
        assert_eq!(p.actions, if remove { vec![] } else { vec![1] });
    }
    let mut p = Panel::new();
    p.build(&[1, 2]);
    p.point(1);
    p.mouse(true);
    p.mouse(false);
    p.ui.handle_event(Event::CancelInput);
    p.build(&[2, 1]);
    assert!(p.actions.is_empty());
}

#[test]
fn cancellation_lost_release_repeat_and_first_fresh_press() {
    let mut p = Panel::new();
    p.build(&[1, 2]);
    p.point(1);
    p.mouse(true);
    p.ui.handle_event(Event::CancelInput);
    p.build(&[2, 1]);
    // OS swallowed the release. A genuinely fresh down/up works immediately.
    p.point(2);
    p.mouse(true);
    p.mouse(false);
    p.build(&[2, 1]);
    assert_eq!(p.actions, [2]);
    p.ui.request_focus(p.rows[&2].button);
    p.key(KeyCode::Enter, true);
    p.build(&[2, 1]);
    assert_eq!(p.actions, [2]);
    p.ui.handle_event(Event::CancelInput);
    p.build(&[2, 1]);
    p.ui.request_focus(p.rows[&1].button);
    p.ui.handle_event(Event::KeyRepeated {
        key: KeyCode::Enter,
        modifiers: None,
    });
    p.build(&[2, 1]);
    assert!(p.actions.is_empty());
    p.key(KeyCode::Enter, true);
    p.build(&[2, 1]);
    assert_eq!(p.actions, [1]);
    p.key(KeyCode::Enter, true);
    p.ui.handle_event(Event::KeyRepeated {
        key: KeyCode::Enter,
        modifiers: None,
    });
    p.build(&[2, 1]);
    assert!(p.actions.is_empty());
    p.key(KeyCode::Enter, false);
    p.tap(KeyCode::Enter);
    p.build(&[2, 1]);
    assert_eq!(p.actions, [1]);
}

#[test]
fn keyboard_focus_follows_survivor_and_tab_uses_new_visual_order() {
    let mut p = Panel::new();
    p.build(&[1, 2]);
    p.ui.request_focus(p.rows[&1].button);
    p.build(&[2, 1]);
    p.tap(KeyCode::Enter);
    p.build(&[2, 1]);
    assert_eq!(p.actions, [1]);
    p.ui.request_focus(None);
    p.tap(KeyCode::Tab);
    p.build(&[2, 1]);
    p.tap(KeyCode::Enter);
    p.build(&[2, 1]);
    assert_eq!(p.actions, [2]);
}

#[test]
fn independent_contexts_and_repeated_remount_do_not_share_state() {
    let mut a = Panel::new();
    let mut b = Panel::new();
    a.build(&[1, 2]);
    b.build(&[1, 2]);
    let id = a.rows[&1].editor.unwrap();
    assert!(b.ui.dom().get(id).is_none());
    a.ui.request_focus(Some(id));
    a.ui.handle_event(Event::TextInput('A'));
    a.build(&[2, 1]);
    b.build(&[2, 1]);
    assert_eq!(a.rows[&1].draft, "A");
    assert!(b.rows[&1].draft.is_empty());
    for _ in 0..32 {
        let mut c = Panel::new();
        c.build(&[1, 2]);
        assert!(c.ui.dom().get(id).is_none());
    }
    assert!(a.rows[&1].active);
}

#[test]
fn churn_and_retirement_bound_dom_layout_and_key_storage() {
    let mut p = Panel::new();
    let mut order: Vec<_> = (0..64).collect();
    p.build(&order);
    let count = p.ui.dom().len();
    for i in 0..100 {
        order.rotate_left(17);
        order.pop();
        order.insert(0, 1000 + i);
        p.build(&order);
        assert_eq!(p.ui.dom().len(), count);
        assert_eq!(p.ui.layout_dom().len(), count);
    }
    p.build(&[]);
    assert!(p.ui.dom().len() < 10);
    assert_eq!(p.ui.layout_dom().len(), p.ui.dom().len());
}

#[test]
fn foreign_focus_and_layout_handles_are_rejected() {
    let mut a = Panel::new();
    let mut b = Panel::new();
    a.build(&[1]);
    b.build(&[1]);
    let foreign = a.rows[&1].editor.unwrap();
    assert!(b.ui.layout_dom().get(foreign).is_none());
    b.ui.request_focus(Some(foreign));
    b.ui.handle_event(Event::TextInput('X'));
    b.build(&[1]);
    assert!(!b.rows[&1].active);
    assert!(b.rows[&1].draft.is_empty());
}

#[test]
fn repeating_editor_keys_are_kept_on_same_focus_and_cancelled_on_focus_transfer() {
    let mut p = Panel::new();
    p.rows.entry(1).or_default().draft = "abcdef".into();
    p.build(&[1, 2]);
    p.ui.request_focus(p.rows[&1].editor);
    p.tap(KeyCode::End);
    p.key(KeyCode::Backspace, true);
    p.ui.handle_event(Event::KeyRepeated {
        key: KeyCode::Backspace,
        modifiers: None,
    });
    p.build(&[2, 1]);
    assert_eq!(p.rows[&1].draft, "abcd");
    p.ui.request_focus(p.rows[&2].editor);
    assert!(!p.ui.key_held(KeyCode::Backspace));
    p.ui.handle_event(Event::KeyRepeated {
        key: KeyCode::Backspace,
        modifiers: None,
    });
    p.build(&[2, 1]);
    assert_eq!(p.rows[&1].draft, "abcd");
    assert!(p.rows[&2].draft.is_empty());
}

#[test]
fn unkeyed_stock_controls_receive_cancellation_without_confirming_actions() {
    let mut ui = Yakui::new();
    ui.set_surface_size(Vec2::new(800., 600.));
    let build = |ui: &mut Yakui| {
        ui.start();
        let mut result = None;
        yakui::column(|| {
            let c = yakui::checkbox(false);
            let d = yakui::draggable(|| {
                yakui::button("drag");
            });
            let s = widgets::Slider::new(0.5, 0., 1.).show();
            result = Some((c, d, s));
        });
        ui.finish();
        result.unwrap()
    };
    let (c, _, s) = build(&mut ui);
    ui.request_focus(Some(c.id));
    ui.handle_event(Event::KeyChanged {
        key: KeyCode::Enter,
        down: true,
        modifiers: None,
    });
    ui.handle_event(Event::CancelInput);
    let (c, _, _) = build(&mut ui);
    assert!(!c.checked);
    ui.request_focus(Some(s.id));
    ui.handle_event(Event::KeyChanged {
        key: KeyCode::ArrowRight,
        down: true,
        modifiers: None,
    });
    ui.handle_event(Event::CancelInput);
    let (_, d, s) = build(&mut ui);
    assert!(s.value.is_none());
    assert!(!s.confirmed);
    assert!(d.dragging.is_none());
}

#[test]
fn input_ownership_change_to_overlay_cancels_original_press() {
    fn frame(ui: &mut Yakui, overlay: bool) -> [(WidgetId, bool); 2] {
        ui.start();
        let mut result = Vec::new();
        // The first button's ID stays mounted while the second covers it.
        let a = context::dom()
            .do_widget_keyed::<widgets::ButtonWidget>(1, widgets::Button::styled("A"));
        result.push((a.id, a.clicked));
        if overlay {
            widgets::Layer::new().show(|| {
                let b = yakui::button("B");
                result.push((b.id, b.clicked));
            });
        } else {
            result.push((a.id, false));
        }
        ui.finish();
        result.try_into().unwrap()
    }
    let mut ui = Yakui::new();
    ui.set_surface_size(Vec2::new(800., 600.));
    let ids = frame(&mut ui, false);
    let pos = ui.layout_dom().get(ids[0].0).unwrap().rect.center();
    ui.handle_event(Event::CursorMoved(Some(pos)));
    ui.handle_event(Event::MouseButtonChanged {
        button: MouseButton::One,
        down: true,
    });
    // A modal/input-owner change is explicit application policy. A visual
    // layer alone is not a focus/input trap in Yakui.
    ui.handle_event(Event::CancelInput);
    frame(&mut ui, true);
    // Release over B must not revive either the old press or a new one.
    ui.handle_event(Event::MouseButtonChanged {
        button: MouseButton::One,
        down: false,
    });
    let responses = frame(&mut ui, true);
    assert!(responses.iter().all(|(_, clicked)| !clicked));
    frame(&mut ui, false);
    // A fresh press away from A, followed by release over A, must not revive it.
    ui.handle_event(Event::CursorMoved(Some(Vec2::new(799., 599.))));
    ui.handle_event(Event::MouseButtonChanged {
        button: MouseButton::One,
        down: true,
    });
    ui.handle_event(Event::CursorMoved(Some(pos)));
    ui.handle_event(Event::MouseButtonChanged {
        button: MouseButton::One,
        down: false,
    });
    assert!(!frame(&mut ui, false)[0].1);
}
