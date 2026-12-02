//! Presentation updates preserve the stock editor's real input session.
use yakui::{
    event::Event,
    input::{KeyCode, Modifiers},
    style::{FontWeight, TextAlignment, TextStyle},
    widgets::TextBox,
    Color, Constraints, Vec2, WidgetId, Yakui,
};

struct Editor {
    ui: Yakui,
    text: String,
    style: TextStyle,
    id: Option<WidgetId>,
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
        }
    }

    fn build(&mut self) {
        self.ui.start();
        yakui::constrained(Constraints::tight(Vec2::new(220.0, 80.0)), || {
            let response = TextBox::new()
                .style(self.style.clone())
                .show(self.text.as_str());
            self.id = Some(response.id);
            if let Some(text) = response.into_inner().text {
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

    fn rendered_text_height(&self) -> f32 {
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
                return self.ui.layout_dom().get(id).unwrap().rect.size().y;
            }
            pending.extend_from_slice(&node.children);
        }
        panic!("textbox has no RenderText child");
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
    let previous_height = p.rendered_text_height();
    p.style.font_size *= 1.8;
    p.build();
    assert!(p.rendered_text_height() > previous_height);
    p.type_char('X');
    p.build();
    assert_eq!(p.text, "one two Xthree four five six");
}

#[test]
fn presentation_change_keeps_live_preedit_for_commit_and_cancel() {
    for commit in [true, false] {
        let mut p = Editor::new("alpha");
        p.build();
        p.focus();
        p.key(KeyCode::End, true, false);
        p.ui.handle_event(Event::TextPreedit("xy".into(), Some((0, 2))));
        p.style.font.weight = FontWeight::BOLD;
        p.style.align = TextAlignment::End;
        p.build();
        if commit {
            p.ui.handle_event(Event::TextCommit("xy".into()));
            p.build();
            assert_eq!(p.text, "alphaxy");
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
        assert_eq!(p.text, "new!p");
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
