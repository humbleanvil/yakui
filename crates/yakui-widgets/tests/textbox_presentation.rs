//! Presentation updates preserve the stock editor's real input session.
use yakui::{
    event::Event,
    input::{KeyCode, Modifiers, MouseButton},
    style::{FontWeight, TextAlignment, TextStyle},
    widgets::TextBox,
    Color, Constraints, Vec2, WidgetId, Yakui,
};

struct Editor {
    ui: Yakui,
    text: String,
    style: TextStyle,
    id: Option<WidgetId>,
    activated: bool,
    inline_edit: bool,
    multiline: bool,
}

impl Editor {
    fn new(text: &str) -> Self {
        let mut ui = Yakui::new();
        ui.set_surface_size(Vec2::new(240.0, 100.0));
        Self {
            ui,
            text: text.into(),
            style: TextStyle::label(),
            id: None,
            activated: false,
            inline_edit: true,
            multiline: false,
        }
    }

    fn build(&mut self) {
        self.ui.start();
        yakui::constrained(Constraints::tight(Vec2::new(220.0, 80.0)), || {
            let response = TextBox::new()
                .style(self.style.clone())
                .inline_edit(self.inline_edit)
                .multiline(self.multiline)
                .show(self.text.as_str());
            self.id = Some(response.id);
            let response = response.into_inner();
            self.activated |= response.activated;
            if let Some(text) = response.text {
                self.text = text;
            }
        });
        self.ui.finish();
    }

    fn focus(&mut self) {
        self.ui.request_focus(self.id);
    }

    fn key(&mut self, key: KeyCode, down: bool, shift: bool) {
        self.ui.handle_event(Event::KeyChanged {
            key,
            down,
            modifiers: shift.then_some(Modifiers::SHIFT),
        });
    }

    fn type_char(&mut self, ch: char) {
        self.ui.handle_event(Event::TextInput(ch));
    }

    fn click_text_at(&mut self, x: f32, y: f32) {
        let rect = self.ui.layout_dom().get(self.id.unwrap()).unwrap().rect;
        self.ui.handle_event(Event::CursorMoved(Some(
            rect.pos() + Vec2::new(8.0 + x, 8.0 + y),
        )));
        for down in [true, false] {
            self.ui.handle_event(Event::MouseButtonChanged {
                button: MouseButton::One,
                down,
            });
        }
    }

    fn rendered_text_size(&self) -> Vec2 {
        let mut pending = self
            .ui
            .dom()
            .get(self.id.unwrap())
            .unwrap()
            .children
            .clone();
        while let Some(id) = pending.pop() {
            let node = self.ui.dom().get(id).unwrap();
            if node.widget.type_name().ends_with("RenderTextWidget") {
                return self.ui.layout_dom().get(id).unwrap().rect.size();
            }
            pending.extend_from_slice(&node.children);
        }
        panic!("textbox has no RenderText child");
    }
}

#[test]
fn shift_enter_and_non_inline_repeats_keep_inserting_newlines() {
    for (inline_edit, shift) in [(true, true), (false, false)] {
        let mut p = Editor::new("base");
        p.inline_edit = inline_edit;
        p.multiline = true;
        p.build();
        p.focus();
        p.key(KeyCode::Enter, true, shift);
        p.build();
        assert_eq!(p.text, "base\n");
        assert!(!p.activated);

        p.ui.handle_event(Event::KeyRepeated {
            key: KeyCode::Enter,
            modifiers: shift.then_some(Modifiers::SHIFT),
        });
        p.build();
        assert_eq!(p.text, "base\n\n");
        assert!(!p.activated);
    }
}

#[test]
fn same_build_input_and_color_change_preserve_selection_and_caret() {
    let mut p = Editor::new("abcdef");
    p.build();
    p.focus();
    p.key(KeyCode::Home, true, false);
    p.key(KeyCode::ArrowRight, true, false);
    p.key(KeyCode::ArrowRight, true, true);
    p.style.color = Color::RED;
    p.type_char('X');
    p.build();
    assert_eq!(p.text, "aXcdef");

    p.type_char('Y');
    p.build();
    assert_eq!(
        p.text, "aXYcdef",
        "caret remains at the logical insertion point"
    );
}

#[test]
fn metric_reflow_preserves_logical_insertion_location() {
    let mut p = Editor::new("one two three four five six");
    p.build();
    p.focus();
    p.key(KeyCode::Home, true, false);
    for _ in 0..8 {
        p.key(KeyCode::ArrowRight, true, false);
    }
    let previous_height = p.rendered_text_size().y;
    p.style.font_size *= 1.8;
    p.build();
    assert!(p.rendered_text_size().y > previous_height);
    p.type_char('X');
    p.build();
    assert_eq!(p.text, "one two Xthree four five six");
}

#[test]
fn click_after_first_metric_reflow_uses_current_rendered_width() {
    fn click_insert_after_reflow(settle: bool) -> (String, f32, f32) {
        let mut p = Editor::new("abcdefghij");
        p.build();
        let previous_width = p.rendered_text_size().x;
        p.style.font_size *= 2.0;
        p.build();
        let current_width = p.rendered_text_size().x;
        if settle {
            p.build();
        }
        p.focus();
        p.click_text_at((previous_width + current_width) * 0.5, 1.0);
        p.type_char('X');
        p.build();
        (p.text, previous_width, current_width)
    }

    let first_layout = click_insert_after_reflow(false);
    let settled_layout = click_insert_after_reflow(true);
    assert!(settled_layout.2 > settled_layout.1);
    assert_eq!(settled_layout.0, "abcdefgXhij");
    assert_eq!(
        first_layout.0, settled_layout.0,
        "first post-reflow click should match settled child geometry; old width {}, new width {}",
        first_layout.1, first_layout.2
    );
}

#[test]
fn presentation_change_keeps_live_preedit_for_commit_and_cancel() {
    for commit in [true, false] {
        let mut p = Editor::new("alpha");
        p.build();
        p.focus();
        p.key(KeyCode::End, true, false);
        p.ui.handle_event(Event::TextPreedit("xy".into(), Some((0, 2))));
        assert_eq!(
            p.text, "alpha",
            "preedit never enters committed caller text"
        );
        p.style.font.weight = FontWeight::BOLD;
        p.style.align = TextAlignment::End;
        p.build();
        assert_eq!(p.text, "alpha", "frame echo excludes visible preedit");
        let committed_width = {
            let mut reference = Editor::new("alpha");
            reference.style = p.style.clone();
            reference.build();
            reference.rendered_text_size().x
        };
        let provisional_width = p.rendered_text_size().x;
        assert!(
            provisional_width > committed_width,
            "provisional text is rendered"
        );
        if commit {
            p.ui.handle_event(Event::TextCommit("xy".into()));
            p.build();
            assert_eq!(p.text, "alphaxy");
            assert!(!p.activated, "composition commit is not submission");
        } else {
            p.ui.handle_event(Event::TextPreedit(String::new(), None));
            p.build();
            assert_eq!(p.text, "alpha");
        }
        p.type_char('!');
        p.build();
        assert_eq!(p.text, if commit { "alphaxy!" } else { "alpha!" });
    }
}

#[test]
fn replacement_retires_old_preedit_and_accepts_fresh_input() {
    for cancel_before_commit in [false, true] {
        let mut p = Editor::new("long original text");
        p.build();
        p.focus();
        p.key(KeyCode::Home, true, false);
        p.ui.handle_event(Event::TextPreedit("old preedit".into(), Some((0, 11))));
        p.build();
        assert_eq!(p.text, "long original text");

        p.text = "new".into();
        p.build();
        assert_eq!(p.text, "new");
        if cancel_before_commit {
            p.ui.handle_event(Event::TextPreedit(String::new(), None));
            p.build();
            assert_eq!(
                p.text, "new",
                "late cancellation cannot delete replacement text"
            );
        }

        p.ui.handle_event(Event::TextCommit("C".into()));
        p.build();
        assert_eq!(
            p.text, "new",
            "the retired composition's commit is discarded"
        );

        p.type_char('!');
        p.build();
        assert_eq!(p.text, "new!", "ordinary fresh input remains accepted");

        p.ui.handle_event(Event::TextPreedit("p".into(), Some((0, 1))));
        p.build();
        assert_eq!(p.text, "new!");
        p.ui.handle_event(Event::TextCommit("P".into()));
        p.build();
        assert_eq!(p.text, "new!P", "a fresh composition can be committed");

        p.ui.handle_event(Event::TextCommit("D".into()));
        p.build();
        assert_eq!(
            p.text, "new!PD",
            "an idle direct commit keeps existing semantics"
        );
    }
}

#[test]
fn selection_unicode_clear_commit_and_direct_commit_are_committed_only() {
    let mut p = Editor::new("abcd");
    p.build();
    p.focus();
    p.key(KeyCode::Home, true, false);
    p.key(KeyCode::ArrowRight, true, true);
    p.key(KeyCode::ArrowRight, true, true);
    p.ui.handle_event(Event::TextPreedit("é中".into(), Some((1, 2))));
    p.build();
    assert_eq!(p.text, "abcd");

    // Winit sends an empty preedit before commit; a build in between must keep
    // the original selected range available for the committed replacement.
    p.ui.handle_event(Event::TextPreedit(String::new(), None));
    p.build();
    assert_eq!(p.text, "abcd");
    p.ui.handle_event(Event::TextCommit("界".into()));
    p.build();
    assert_eq!(p.text, "界cd");

    p.key(KeyCode::End, true, false);
    p.ui.handle_event(Event::TextCommit("✓".into()));
    p.build();
    assert_eq!(p.text, "界cd✓", "direct commit works without preedit");

    p.key(KeyCode::Home, true, false);
    p.key(KeyCode::ArrowRight, true, true);
    p.ui.handle_event(Event::TextCommit("\n".into()));
    p.build();
    assert_eq!(
        p.text, "界cd✓",
        "control-only commits do not delete selection"
    );
    p.type_char('Z');
    p.build();
    assert_eq!(p.text, "Zcd✓", "the original selection remains editable");

    p.ui.handle_event(Event::TextPreedit("caret hidden".into(), None));
    p.build();
    assert_eq!(p.text, "Zcd✓");
    p.ui.handle_event(Event::TextPreedit(String::new(), None));
    p.build();
    assert_eq!(p.text, "Zcd✓", "a missing OS caret is safe");

    let mut cancelled = Editor::new("abcd");
    cancelled.build();
    cancelled.focus();
    cancelled.key(KeyCode::Home, true, false);
    cancelled.key(KeyCode::ArrowRight, true, true);
    cancelled.key(KeyCode::ArrowRight, true, true);
    cancelled
        .ui
        .handle_event(Event::TextPreedit("候".into(), Some((0, 3))));
    cancelled
        .ui
        .handle_event(Event::TextPreedit(String::new(), None));
    cancelled.type_char('Z');
    cancelled.build();
    assert_eq!(cancelled.text, "Zcd", "cancellation restores selected text");
}

#[test]
fn ordinary_typing_and_suppressed_shortcuts_do_not_commit_preedit() {
    let mut p = Editor::new("abc");
    p.build();
    p.focus();
    p.key(KeyCode::Home, true, false);
    p.key(KeyCode::ArrowRight, true, false);
    p.ui.handle_event(Event::TextPreedit("候".into(), Some((0, 3))));
    for key in [KeyCode::KeyC, KeyCode::KeyX, KeyCode::KeyV] {
        p.ui.handle_event(Event::KeyChanged {
            key,
            down: true,
            modifiers: Some(Modifiers::CONTROL),
        });
    }
    p.ui.handle_event(Event::KeyChanged {
        key: KeyCode::Enter,
        down: true,
        modifiers: None,
    });
    assert!(!p.activated);

    p.type_char('!');
    p.ui.handle_event(Event::TextPreedit("語".into(), Some((0, 3))));
    p.build();
    assert_eq!(p.text, "a!bc", "ordinary typing commits independently");
    let visible_width = p.rendered_text_size().x;
    let mut reference = Editor::new("a!bc");
    reference.build();
    assert!(visible_width > reference.rendered_text_size().x);

    p.ui.handle_event(Event::TextCommit("語".into()));
    p.build();
    assert_eq!(p.text, "a!語bc");
    assert!(
        !p.activated,
        "Enter during active composition did not submit"
    );
}

#[test]
fn cancelled_preedit_releases_keys_for_explicit_submission() {
    let mut p = Editor::new("saved draft");
    p.build();
    p.focus();
    p.ui.handle_event(Event::TextPreedit("候補".into(), Some((0, 6))));
    p.ui.handle_event(Event::TextPreedit(String::new(), None));
    p.build();
    assert_eq!(p.text, "saved draft");

    p.key(KeyCode::Enter, true, false);
    p.build();
    assert!(
        p.activated,
        "Enter after cancellation remains explicit submit"
    );
    p.ui.handle_event(Event::TextCommit("late".into()));
    p.build();
    assert_eq!(
        p.text, "saved draft",
        "retired cancellation rejects late commit"
    );
}

#[test]
fn live_preedit_keeps_tab_navigation_in_the_widget_router() {
    let mut ui = Yakui::new();
    ui.set_surface_size(Vec2::new(240.0, 100.0));
    ui.start();
    let mut ids = [None, None];
    yakui::column(|| {
        ids[0] = Some(TextBox::new().show("first").id);
        ids[1] = Some(TextBox::new().show("second").id);
    });
    ui.finish();
    let [first, second] = ids.map(Option::unwrap);
    ui.request_focus(Some(first));
    ui.handle_event(Event::TextPreedit("é".into(), Some((0, 2))));
    ui.handle_event(Event::KeyChanged {
        key: KeyCode::Tab,
        down: true,
        modifiers: None,
    });
    ui.start();
    yakui::column(|| {
        TextBox::new().show("first");
        TextBox::new().show("second");
    });
    ui.finish();
    assert_eq!(ui.focused_widget(), Some(second));
}

#[test]
fn confirmation_repeat_and_ignored_key_text_do_not_submit_or_retire_preedit() {
    for key in [KeyCode::Enter, KeyCode::NumpadEnter] {
        let mut p = Editor::new("base");
        p.build();
        p.focus();
        p.ui.handle_event(Event::TextPreedit("é".into(), Some((0, 2))));
        p.ui.handle_event(Event::TextInput('\r'));
        p.ui.handle_event(Event::ModifiersChanged(Modifiers::CONTROL));
        p.ui.handle_event(Event::TextInput('x'));
        p.ui.handle_event(Event::ModifiersChanged(Modifiers::default()));
        p.key(key, true, false);
        p.ui.handle_event(Event::TextPreedit(String::new(), None));
        p.ui.handle_event(Event::KeyRepeated {
            key,
            modifiers: None,
        });
        p.ui.handle_event(Event::TextCommit("é".into()));
        p.build();
        assert_eq!(p.text, "baseé");
        assert!(!p.activated);

        p.ui.handle_event(Event::KeyRepeated {
            key,
            modifiers: None,
        });
        p.build();
        assert!(
            !p.activated,
            "the held composition-confirmation repeat is sunk"
        );

        p.ui.handle_event(Event::KeyChanged {
            key,
            down: false,
            modifiers: None,
        });
        p.key(key, true, false);
        p.build();
        assert!(p.activated, "a fresh confirmation after release may submit");
    }
}
