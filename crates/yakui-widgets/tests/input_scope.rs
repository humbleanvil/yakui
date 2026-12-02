//! Real widget trees and the toolkit's actual dispatcher/navigation.
use std::{cell::RefCell, rc::Rc};
use yakui::{
    context,
    event::{Event, EventInterest, EventResponse, WidgetEvent},
    input::{KeyCode, Modifiers, MouseButton},
    widget::{EventContext, Widget},
    widgets, Alignment, Constraints, Vec2, WidgetId, Yakui,
};

struct Ui {
    ui: Yakui,
    background: String,
    modal: String,
    background_button: Option<WidgetId>,
    background_editor: Option<WidgetId>,
    root: Option<WidgetId>,
    button: Option<WidgetId>,
    editor: Option<WidgetId>,
    background_clicked: bool,
    clicked: bool,
}
impl Ui {
    fn new() -> Self {
        let mut ui = Yakui::new();
        ui.set_surface_size(Vec2::new(800., 600.));
        ui.set_unscaled_viewport(yakui::Rect::from_pos_size(
            Vec2::ZERO,
            Vec2::new(800., 600.),
        ));
        Self {
            ui,
            background: "alpha".into(),
            modal: String::new(),
            background_button: None,
            background_editor: None,
            root: None,
            button: None,
            editor: None,
            background_clicked: false,
            clicked: false,
        }
    }
    fn build(&mut self, modal: bool, children: bool) {
        self.ui.start();
        yakui::align(Alignment::TOP_LEFT, || {
            yakui::column(|| {
                let r = yakui::button("background");
                self.background_button = Some(r.id);
                self.background_clicked = r.clicked;
                let r = widgets::TextBox::new().show(self.background.as_str());
                self.background_editor = Some(r.id);
                if let Some(text) = r.into_inner().text {
                    self.background = text;
                }
            });
        });
        self.root = None;
        self.button = None;
        self.editor = None;
        self.clicked = false;
        if modal {
            widgets::Layer::new().show(|| {
                yakui::center(|| {
                    self.root = Some(
                        yakui::constrained(Constraints::tight(Vec2::new(240., 140.)), || {
                            yakui::column(|| {
                                if children {
                                    let r = yakui::button("modal");
                                    self.button = Some(r.id);
                                    self.clicked = r.clicked;
                                    let r = widgets::TextBox::new().show(self.modal.as_str());
                                    self.editor = Some(r.id);
                                    if let Some(text) = r.into_inner().text {
                                        self.modal = text;
                                    }
                                }
                            });
                        })
                        .id,
                    );
                });
            });
        }
        self.ui.finish();
    }
    fn scope(&mut self) {
        self.ui.set_input_scope(self.root).unwrap();
    }
    fn event(&mut self, event: Event) -> bool {
        self.ui.handle_event(event)
    }
    fn key(&mut self, key: KeyCode, modifiers: Option<Modifiers>) {
        for down in [true, false] {
            self.event(Event::KeyChanged {
                key,
                down,
                modifiers,
            });
        }
    }
    fn point(&mut self, id: WidgetId) {
        let pos = self.ui.layout_dom().get(id).unwrap().rect.center();
        self.event(Event::CursorMoved(Some(pos)));
    }
    fn mouse(&mut self, down: bool) {
        self.event(Event::MouseButtonChanged {
            button: MouseButton::One,
            down,
        });
    }
}

#[test]
fn tab_shift_tab_and_directional_navigation_start_and_end_inside_scope() {
    for modifiers in [None, Some(Modifiers::SHIFT)] {
        let mut p = Ui::new();
        p.build(true, true);
        p.scope();
        p.key(KeyCode::Tab, modifiers);
        p.build(true, true);
        let expected = if modifiers.is_some() {
            p.editor
        } else {
            p.button
        };
        assert_eq!(p.ui.focused_widget(), expected);
        for key in [
            KeyCode::ArrowDown,
            KeyCode::ArrowUp,
            KeyCode::Tab,
            KeyCode::Tab,
            KeyCode::Tab,
        ] {
            p.key(key, None);
            p.build(true, true);
            assert!([p.button, p.editor].contains(&p.ui.focused_widget()));
        }
        p.ui.request_focus(p.button);
        p.key(KeyCode::Enter, None);
        p.build(true, true);
        assert!(p.clicked);
        assert!(!p.background_clicked);
    }
}

#[test]
fn empty_scope_and_removed_focused_child_never_start_background_navigation() {
    let mut p = Ui::new();
    p.build(true, true);
    p.scope();
    p.ui.request_focus(p.editor);
    let root = p.root;
    p.build(true, false);
    assert_eq!(p.root, root);
    assert_eq!(p.ui.focused_widget(), None);
    for modifiers in [None, Some(Modifiers::SHIFT)] {
        p.key(KeyCode::Tab, modifiers);
        p.build(true, false);
        p.key(KeyCode::Enter, None);
        p.event(Event::TextInput('X'));
        p.event(Event::TextPreedit("x".into(), Some((0, 1))));
        p.event(Event::TextCommit("X".into()));
        p.build(true, false);
        assert_eq!(p.ui.focused_widget(), None);
        assert!(!p.background_clicked);
        assert_eq!(p.background, "alpha");
    }
}

#[test]
fn changing_scope_cancels_held_and_queued_actions_without_losing_first_fresh_press() {
    let mut p = Ui::new();
    p.build(true, true);
    p.point(p.background_button.unwrap());
    p.mouse(true);
    p.scope();
    p.mouse(false); // old release at the same pixel behind the modal
    p.build(true, true);
    assert!(!p.background_clicked);
    p.point(p.button.unwrap());
    p.mouse(true);
    p.mouse(false);
    // A completed click queued before an ownership change is cancelled too.
    p.ui.set_input_scope(None).unwrap();
    p.build(true, true);
    assert!(!p.clicked);
    // No move and no old physical release: accept the next fresh down.
    p.scope();
    p.mouse(true);
    p.build(true, true);
    p.mouse(false);
    p.build(true, true);
    assert!(p.clicked);
    assert!(!p.background_clicked);
}

#[test]
fn removed_root_stays_closed_and_foreign_or_retired_replacements_are_atomic_errors() {
    let mut a = Ui::new();
    let mut b = Ui::new();
    a.build(true, true);
    b.build(true, true);
    a.scope();
    a.ui.request_focus(a.editor);
    assert!(a.ui.set_input_scope(b.root).is_err());
    assert_eq!(a.ui.focused_widget(), a.editor);
    let old = a.root;
    a.build(false, false);
    assert_eq!(a.ui.input_scope(), old);
    assert!(a.ui.set_input_scope(old).is_err());
    assert!(a.event(Event::CursorMoved(Some(Vec2::new(4., 4.)))));
    a.key(KeyCode::Tab, None);
    a.build(false, false);
    assert_eq!(a.ui.focused_widget(), None);
    a.build(true, true);
    assert_ne!(a.root, old);
    a.scope();
    a.ui.request_focus(a.editor);
    a.event(Event::TextInput('A'));
    a.build(true, true);
    b.ui.request_focus(b.background_editor);
    b.event(Event::TextInput('B'));
    b.build(true, true);
    assert_eq!(a.modal, "A");
    assert_eq!(b.background, "alphaB");
    assert_eq!(b.ui.input_scope(), None);
    for _ in 0..32 {
        a.build(false, false);
        a.build(true, true);
        a.scope();
    }
    assert_eq!(a.ui.dom().len(), b.ui.dom().len());
}

#[test]
fn same_scope_is_inert_and_clearing_restores_only_explicit_safe_focus() {
    let mut p = Ui::new();
    p.build(true, true);
    let background = p.background_editor;
    p.scope();
    p.ui.request_focus(p.editor);
    p.event(Event::KeyChanged {
        key: KeyCode::ArrowLeft,
        down: true,
        modifiers: None,
    });
    p.scope();
    assert_eq!(p.ui.focused_widget(), p.editor);
    assert!(p.ui.key_held(KeyCode::ArrowLeft));
    p.ui.request_focus(background);
    assert_eq!(
        p.ui.focused_widget(),
        p.editor,
        "outside focus request is ignored"
    );
    p.ui.set_input_scope(None).unwrap();
    assert_eq!(p.ui.focused_widget(), None);
    p.ui.request_focus(background);
    assert_eq!(p.ui.focused_widget(), background);
    p.event(Event::TextInput('!'));
    p.build(true, true);
    assert_eq!(p.background, "alpha!");
}

#[test]
fn stale_repeat_after_cancel_is_consumed_but_cannot_rearm_and_fresh_down_works() {
    let mut p = Ui::new();
    p.build(true, true);
    p.ui.request_focus(p.background_button);
    p.event(Event::KeyChanged {
        key: KeyCode::Enter,
        down: true,
        modifiers: None,
    });
    p.scope();
    p.ui.request_focus(p.button);
    assert!(p.event(Event::KeyRepeated {
        key: KeyCode::Enter,
        modifiers: None
    }));
    p.build(true, true);
    assert!(!p.clicked && !p.background_clicked);
    p.key(KeyCode::Enter, None);
    p.build(true, true);
    assert!(p.clicked);
    p.event(Event::CancelInput); // OS focus loss; scope must survive
    assert_eq!(p.ui.input_scope(), p.root);
    p.key(KeyCode::Tab, None);
    p.build(true, true);
    assert_eq!(p.ui.focused_widget(), p.button);
}

#[test]
fn preedit_cancel_and_late_commit_cannot_transfer_to_the_new_editor() {
    let mut p = Ui::new();
    p.build(true, true);
    p.ui.request_focus(p.background_editor);
    p.event(Event::TextPreedit("old".into(), Some((0, 3))));
    p.build(true, true);
    assert_eq!(p.background, "alpha", "preedit remains provisional");
    p.scope();
    p.ui.request_focus(p.editor);
    p.event(Event::TextCommit("OLD".into()));
    p.build(true, true);
    assert_eq!(
        p.background, "alpha",
        "cancel removes only uncommitted preedit"
    );
    assert_eq!(p.modal, "", "late commit from old editor is discarded");
    p.event(Event::TextPreedit("é".into(), Some((0, 2))));
    p.event(Event::TextCommit("é".into())); // no redundant empty preedit required
    p.build(true, true);
    assert_eq!(p.modal, "é");
    p.event(Event::CancelInput);
    p.ui.request_focus(p.editor);
    p.event(Event::TextCommit("!".into())); // direct commit with no preedit
    p.build(true, true);
    assert_eq!(p.modal, "é!");
}

// A normal widget extension observes dispatch and tries reentrant focus requests.
// Actual stock widgets above establish user-visible activation/editor behavior.
type Trace = Rc<RefCell<Vec<&'static str>>>;
#[derive(Debug)]
struct Probe {
    trace: Trace,
    escape: Option<WidgetId>,
    atomic_commit: bool,
}
impl Widget for Probe {
    type Props<'a> = (Trace, Option<WidgetId>, bool);
    type Response = ();
    fn new() -> Self {
        Self {
            trace: Rc::default(),
            escape: None,
            atomic_commit: false,
        }
    }
    fn update(&mut self, (trace, escape, atomic_commit): Self::Props<'_>) {
        self.trace = trace;
        self.escape = escape;
        self.atomic_commit = atomic_commit;
    }
    fn event_interest(&self) -> EventInterest {
        EventInterest::MOUSE_ALL
            | EventInterest::FOCUSED_KEYBOARD
            | if self.atomic_commit {
                EventInterest::TEXT_COMMIT
            } else {
                EventInterest::empty()
            }
    }
    fn event(&mut self, ctx: EventContext<'_>, event: &WidgetEvent) -> EventResponse {
        let kind = match event {
            WidgetEvent::MouseEnter => "enter",
            WidgetEvent::MouseLeave => "leave",
            WidgetEvent::MouseMoved(_) => "move",
            WidgetEvent::MouseScroll { .. } => "scroll",
            WidgetEvent::MouseButtonChanged { inside: true, .. } => "inside",
            WidgetEvent::MouseButtonChanged { inside: false, .. } => "outside",
            WidgetEvent::KeyChanged { .. } => "key",
            WidgetEvent::TextInput(..) => "text",
            WidgetEvent::TextPreedit(..) => "preedit",
            WidgetEvent::TextCommit(..) => "commit",
            WidgetEvent::InputCancelled => "cancel",
            WidgetEvent::FocusChanged { focused: true, .. } => "focus",
            WidgetEvent::FocusChanged { focused: false, .. } => "blur",
        };
        self.trace.borrow_mut().push(kind);
        if matches!(event, WidgetEvent::InputCancelled) {
            ctx.input.navigate(yakui::navigation::NavDirection::Next);
        }
        if let Some(target) = self.escape {
            ctx.input.set_focus(Some(target), false);
        }
        EventResponse::Bubble
    }

    fn navigate(
        &self,
        ctx: yakui::widget::NavigateContext<'_>,
        dir: yakui::navigation::NavDirection,
    ) -> Option<WidgetId> {
        self.escape.or_else(|| self.default_navigate(ctx, dir))
    }
}
fn probes(
    ui: &mut Yakui,
    traces: &[Trace; 2],
    escape: Option<WidgetId>,
    atomic_commit: bool,
) -> [WidgetId; 2] {
    ui.start();
    let mut ids = vec![];
    yakui::column(|| {
        for (i, trace) in traces.iter().enumerate() {
            ids.push(
                yakui::constrained(Constraints::tight(Vec2::new(100., 100.)), || {
                    context::dom().do_widget::<Probe>((
                        trace.clone(),
                        if i == 1 { escape } else { None },
                        atomic_commit,
                    ));
                })
                .id,
            );
        }
    });
    ui.finish();
    ids.try_into().unwrap()
}
#[test]
fn covered_widgets_receive_no_pointer_keyboard_text_or_hover_callbacks() {
    let mut ui = Yakui::new();
    ui.set_surface_size(Vec2::new(400., 400.));
    let traces: [Trace; 2] = [Rc::default(), Rc::default()];
    let ids = probes(&mut ui, &traces, None, false);
    ui.set_input_scope(Some(ids[1])).unwrap();
    // Give the probe its own child ID as explicit focus (wrapper isn't interested).
    let probe = ui.dom().get(ids[1]).unwrap().children[0];
    ui.request_focus(Some(probe));
    for trace in &traces {
        trace.borrow_mut().clear();
    }
    for pos in [
        Vec2::new(10., 10.),
        Vec2::new(10., 110.),
        Vec2::new(350., 350.),
    ] {
        assert!(ui.handle_event(Event::CursorMoved(Some(pos))));
        assert!(ui.handle_event(Event::MouseScroll {
            delta: Vec2::new(0., 10.)
        }));
        for down in [true, false] {
            assert!(ui.handle_event(Event::MouseButtonChanged {
                button: MouseButton::One,
                down
            }));
        }
    }
    ui.request_focus(Some(probe));
    assert!(ui.handle_event(Event::KeyChanged {
        key: KeyCode::Enter,
        down: true,
        modifiers: None
    }));
    assert!(ui.handle_event(Event::TextInput('A')));
    assert!(ui.handle_event(Event::TextPreedit("B".into(), Some((0, 1)))));
    assert!(
        traces[0].borrow().is_empty(),
        "covered callbacks: {:?}",
        traces[0]
    );
    for kind in [
        "move", "enter", "leave", "scroll", "inside", "outside", "key", "text", "preedit",
    ] {
        assert!(
            traces[1].borrow().contains(&kind),
            "missing {kind}: {:?}",
            traces[1]
        );
    }
    traces[1].borrow_mut().clear();
    assert!(ui.handle_event(Event::TextCommit("B".into())));
    assert!(traces[1].borrow().contains(&"text"));
    assert!(!traces[1].borrow().contains(&"commit"));
}

#[test]
fn opted_in_atomic_commit_is_exclusive_when_widget_bubbles() {
    let mut ui = Yakui::new();
    ui.set_surface_size(Vec2::new(400., 400.));
    let traces: [Trace; 2] = [Rc::default(), Rc::default()];
    let ids = probes(&mut ui, &traces, None, true);
    let probe = ui.dom().get(ids[1]).unwrap().children[0];
    ui.request_focus(Some(probe));
    traces[1].borrow_mut().clear();

    assert!(!ui.handle_event(Event::TextCommit("B".into())));
    assert_eq!(&*traces[1].borrow(), &["commit"]);
}

#[test]
fn reentrant_widget_focus_cannot_escape_scope_or_resurrect_during_cancellation() {
    let mut ui = Yakui::new();
    ui.set_surface_size(Vec2::new(400., 400.));
    let traces: [Trace; 2] = [Rc::default(), Rc::default()];
    let ids = probes(&mut ui, &traces, None, false);
    let outside = ui.dom().get(ids[0]).unwrap().children[0];
    probes(&mut ui, &traces, Some(outside), false);
    ui.set_input_scope(Some(ids[1])).unwrap();
    let inside = ui.dom().get(ids[1]).unwrap().children[0];
    ui.request_focus(Some(inside));
    ui.handle_event(Event::TextInput('A'));
    assert_eq!(ui.focused_widget(), Some(inside));
    ui.handle_event(Event::KeyChanged {
        key: KeyCode::Tab,
        down: true,
        modifiers: None,
    });
    probes(&mut ui, &traces, Some(outside), false);
    assert_eq!(
        ui.focused_widget(),
        Some(inside),
        "custom navigation cannot nominate an outside target"
    );
    // An allowed target also cannot restore focus from InputCancelled.
    probes(&mut ui, &traces, Some(inside), false);
    ui.handle_event(Event::CancelInput);
    assert_eq!(ui.focused_widget(), None);
    probes(&mut ui, &traces, Some(inside), false);
    assert_eq!(
        ui.focused_widget(),
        None,
        "cancellation callbacks cannot queue navigation"
    );
}

#[test]
fn covered_stock_cursor_survives_resize_and_focus_restoration() {
    let mut p = Ui::new();
    p.build(true, true);
    let background = p.background_editor;
    p.ui.request_focus(background);
    p.key(KeyCode::Home, None);
    p.key(KeyCode::ArrowRight, None);
    p.scope();
    p.ui.set_scale_factor(2.);
    p.ui.set_paint_limit(yakui::paint::PaintLimits {
        max_texture_size_1d: 8192,
        max_texture_size_2d: 8192,
        max_texture_size_3d: 2048,
    });
    p.ui.set_surface_size(Vec2::new(1600., 1200.));
    p.ui.set_unscaled_viewport(yakui::Rect::from_pos_size(
        Vec2::ZERO,
        Vec2::new(1600., 1200.),
    ));
    p.build(true, true);
    p.ui.paint();
    p.ui.request_focus(background);
    assert_eq!(p.ui.focused_widget(), None);
    p.event(Event::TextInput('Z'));
    p.build(true, true);
    assert_eq!(p.background, "alpha");
    assert_eq!(p.background_editor, background);
    p.ui.set_input_scope(None).unwrap();
    p.ui.request_focus(background);
    p.event(Event::TextInput('X'));
    p.build(true, true);
    assert_eq!(p.background, "aXlpha");
}

fn scroll_tree(ui: &mut Yakui) -> [WidgetId; 3] {
    let mut ids = vec![];
    ui.start();
    yakui::align(Alignment::TOP_LEFT, || {
        yakui::constrained(Constraints::tight(Vec2::new(240., 80.)), || {
            let scroll = widgets::Scrollable::vertical().show(|| {
                ids.push(
                    yakui::column(|| {
                        for n in 0..64 {
                            yakui::label(format!("note {n}"));
                        }
                    })
                    .id,
                );
            });
            ids.push(scroll.id);
        });
    });
    yakui::align(Alignment::BOTTOM_RIGHT, || {
        ids.push(
            yakui::constrained(Constraints::tight(Vec2::new(180., 100.)), || {
                yakui::button("Modal");
            })
            .id,
        );
    });
    ui.finish();
    ids.try_into().unwrap()
}
fn scroll_offset(ui: &Yakui, content: WidgetId, scroll: WidgetId) -> f32 {
    ui.layout_dom().get(content).unwrap().rect.pos().y
        - ui.layout_dom().get(scroll).unwrap().rect.pos().y
}
#[test]
fn covered_stock_scroll_keeps_offset_and_rejects_wheel_until_explicit_clear() {
    let mut ui = Yakui::new();
    ui.set_surface_size(Vec2::new(800., 600.));
    let [content, scroll, modal] = scroll_tree(&mut ui);
    let pos = ui.layout_dom().get(scroll).unwrap().rect.center();
    ui.handle_event(Event::CursorMoved(Some(pos)));
    ui.handle_event(Event::MouseScroll {
        delta: Vec2::new(0., 32.),
    });
    scroll_tree(&mut ui);
    assert_eq!(scroll_offset(&ui, content, scroll), -32.);
    ui.set_input_scope(Some(modal)).unwrap();
    assert!(ui.handle_event(Event::MouseScroll {
        delta: Vec2::new(0., 20.)
    }));
    assert_eq!(scroll_tree(&mut ui), [content, scroll, modal]);
    assert_eq!(scroll_offset(&ui, content, scroll), -32.);
    ui.set_input_scope(None).unwrap();
    ui.handle_event(Event::MouseScroll {
        delta: Vec2::new(0., 20.),
    });
    scroll_tree(&mut ui);
    assert_eq!(scroll_offset(&ui, content, scroll), -52.);
}

#[test]
fn ordinary_focus_transfer_cancels_preedit_without_changing_fresh_text_or_blur_selection() {
    let mut p = Ui::new();
    p.build(true, true);
    p.ui.request_focus(p.background_editor);
    p.event(Event::TextPreedit("x".into(), Some((0, 1))));
    p.ui.request_focus(p.editor);
    p.event(Event::TextCommit("X".into()));
    p.build(true, true);
    assert_eq!(p.background, "alpha");
    assert_eq!(p.modal, "");
    p.event(Event::TextInput('M'));
    p.build(true, true);
    assert_eq!(p.modal, "M");
    p.ui.request_focus(p.background_editor);
    p.key(KeyCode::Home, None);
    p.key(KeyCode::ArrowRight, None);
    p.key(KeyCode::ArrowRight, Some(Modifiers::SHIFT));
    p.ui.request_focus(p.editor);
    p.ui.request_focus(p.background_editor);
    p.event(Event::TextInput('!'));
    p.build(true, true);
    assert_eq!(
        p.background, "al!pha",
        "stock selection-on-blur remains unchanged"
    );
}

#[test]
fn stale_key_release_cannot_transfer_to_the_new_focused_widget() {
    let mut ui = Yakui::new();
    ui.set_surface_size(Vec2::new(400., 400.));
    let traces: [Trace; 2] = [Rc::default(), Rc::default()];
    let ids = probes(&mut ui, &traces, None, false);
    let old = ui.dom().get(ids[0]).unwrap().children[0];
    let new = ui.dom().get(ids[1]).unwrap().children[0];
    ui.request_focus(Some(old));
    ui.handle_event(Event::KeyChanged {
        key: KeyCode::Enter,
        down: true,
        modifiers: None,
    });
    ui.set_input_scope(Some(ids[1])).unwrap();
    ui.request_focus(Some(new));
    traces[1].borrow_mut().clear();
    assert!(ui.handle_event(Event::KeyChanged {
        key: KeyCode::Enter,
        down: false,
        modifiers: None
    }));
    assert!(
        traces[1].borrow().is_empty(),
        "release belongs to the cancelled original press"
    );
    for down in [true, false] {
        ui.handle_event(Event::KeyChanged {
            key: KeyCode::Enter,
            down,
            modifiers: None,
        });
    }
    assert_eq!(traces[1].borrow().as_slice(), ["key", "key"]);
}
