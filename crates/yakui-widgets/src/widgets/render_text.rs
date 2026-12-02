use std::cell::{Cell, RefCell};

use yakui_core::geometry::{Color, Constraints, Rect, Vec2};
use yakui_core::paint::{PaintDom, PaintRect, Pipeline};
use yakui_core::widget::{LayoutContext, PaintContext, Widget};
use yakui_core::{Response, TextureId};

use crate::auto_builders;
use crate::font::{FontSelection, Fonts};
use crate::style::{TextAlignment, TextStyle};
use crate::text_renderer::{GlyphRender, Kind, TextGlobalState};
use crate::util::widget;

/**
Renders text. You probably want to use [Text][super::Text] instead, which
supports features like padding.

Responds with [RenderTextResponse].
*/
#[derive(Debug, Clone)]
#[must_use = "yakui widgets do nothing if you don't `show` them"]
pub struct RenderText {
    /// The text normally fills up the entire available space if it doesn't go from left to right,
    /// marking it as inline would force it to calculate the text width instead.
    pub inline: bool,
    pub min_width: f32,

    pub cursor: Option<cosmic_text::Cursor>,
    pub selection: Option<(cosmic_text::Cursor, cosmic_text::Cursor)>,
    pub preedit_cursor: Option<cosmic_text::Cursor>,
    pub preedit_cursor_end: Option<cosmic_text::Cursor>,
    pub selected_bg_color: Color,
    pub cursor_color: Color,
}

impl Default for RenderText {
    fn default() -> Self {
        Self {
            inline: false,
            min_width: Default::default(),

            cursor: None,
            selection: None,
            preedit_cursor: None,
            preedit_cursor_end: None,
            selected_bg_color: Color::CLEAR,
            cursor_color: Color::CLEAR,
        }
    }
}

auto_builders!(RenderText {
    inline: bool,
    min_width: f32,
});

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RenderTextResponse {
    /// The measured max size of the text, without accounting for constraints, in *physical* pixel unit.
    pub measured_size: Vec2,
    /// The size of the text, in *physical* pixel unit.
    pub physical_size: Vec2,
    /// The size of the text, in *logical* pixel unit.
    pub size: Vec2,
    /// The size constraints for the text, in *physical* pixel unit.
    pub max_size: (Option<f32>, Option<f32>),
}

impl RenderText {
    pub fn new() -> Self {
        Self {
            ..Default::default()
        }
    }

    #[track_caller]
    pub fn show(self, text: &str, style: &TextStyle) -> Response<RenderTextResponse> {
        Self::show_with_scroll(self, text, style, None)
    }

    #[track_caller]
    pub fn show_with_scroll(
        self,
        text: &str,
        style: &TextStyle,
        scroll: Option<cosmic_text::Scroll>,
    ) -> Response<RenderTextResponse> {
        widget::<RenderTextWidget>((self, text, style, scroll))
    }
}

#[derive(Debug)]
pub struct RenderTextWidget {
    buffer: RefCell<Option<cosmic_text::Buffer>>,

    props: RenderText,
    text: String,
    style: TextStyle,
    text_changed: Cell<bool>,
    font_generation: Cell<u64>,
    missing_font_set: Cell<bool>,

    max_size: Cell<Option<(Option<f32>, Option<f32>)>>,
    scale_factor: Cell<Option<f32>>,

    scroll: Option<cosmic_text::Scroll>,
    scroll_changed: Cell<bool>,

    measured_size: Cell<Vec2>,
    physical_text_size: Cell<Vec2>,
    text_size: Cell<Vec2>,

    text_cursor: Cell<Option<(Rect, i32)>>,
}

impl RenderTextWidget {
    pub(crate) fn layout_response(&self) -> RenderTextResponse {
        RenderTextResponse {
            measured_size: self.measured_size.get(),
            physical_size: self.physical_text_size.get(),
            size: self.text_size.get(),
            max_size: self.max_size.get().unwrap_or_default(),
        }
    }

    pub(crate) fn layout_scroll(&self) -> Option<cosmic_text::Scroll> {
        self.buffer.borrow().as_ref().map(|buffer| buffer.scroll())
    }
}

impl Widget for RenderTextWidget {
    type Props<'a> = (
        RenderText,
        &'a str,
        &'a TextStyle,
        Option<cosmic_text::Scroll>,
    );
    type Response = RenderTextResponse;

    fn new() -> Self {
        Self {
            buffer: RefCell::default(),

            props: RenderText::new(),
            text: String::default(),
            style: TextStyle::default(),
            text_changed: Cell::new(true),
            font_generation: Cell::new(0),
            missing_font_set: Cell::new(false),

            max_size: Cell::default(),
            scale_factor: Cell::default(),

            scroll: None,
            scroll_changed: Cell::new(false),

            measured_size: Cell::default(),
            physical_text_size: Cell::default(),
            text_size: Cell::default(),

            text_cursor: Cell::default(),
        }
    }

    fn update(&mut self, (props, text, style, scroll): Self::Props<'_>) -> Self::Response {
        if text != self.text {
            self.text = text.to_string();
            self.text_changed.set(true);
        }

        if style != &self.style {
            self.style = style.clone();
            self.text_changed.set(true);
        }

        if scroll != self.scroll {
            self.scroll_changed.set(true)
        }

        self.props = props;
        self.scroll = scroll;

        self.layout_response()
    }

    fn layout(&self, ctx: LayoutContext<'_>, constraints: Constraints) -> Vec2 {
        // if we're scrolling via cosmic-text, enable clipping
        if self.scroll.is_some() {
            ctx.layout.enable_clipping(ctx.dom);
        }

        if let Some(cursor) = self.text_cursor.get() {
            ctx.input.set_text_cursor(cursor);
        }

        let max_width = (constraints.min.x.max(constraints.max.x)).max(self.props.min_width);
        let max_width = if max_width.is_normal() {
            Some((max_width * ctx.layout.scale_factor()).ceil())
        } else {
            let max_width = self.props.min_width;
            if max_width.is_normal() {
                Some((max_width * ctx.layout.scale_factor()).ceil())
            } else {
                None
            }
        };

        let max_height = constraints.min.y.max(constraints.max.y);
        let max_height = if max_height.is_normal() {
            Some((max_height * ctx.layout.scale_factor()).ceil())
        } else {
            None
        };

        let max_size = (max_width, max_height);

        Fonts::with_build(ctx.dom, |fonts| {
            let generation_changed =
                self.font_generation.replace(fonts.generation) != fonts.generation;
            let mut text_changed = self.text_changed.take() || generation_changed;
            ctx.dom
                .get_global_or_init(TextGlobalState::new)
                .sync_font_generation(fonts.generation);
            self.missing_font_set.set(fonts.face_count == 0);
            if self.missing_font_set.get() {
                self.measured_size.set(Vec2::ZERO);
                self.physical_text_size.set(Vec2::ZERO);
                self.text_size.set(Vec2::ZERO);
                return Vec2::ZERO;
            }
            let size_changed = self.max_size.get() != Some(max_size);
            let scale_changed = self.scale_factor.get() != Some(ctx.layout.scale_factor());
            let scroll_changed = self.scroll_changed.take();

            self.max_size.set(Some(max_size));
            self.scale_factor.set(Some(ctx.layout.scale_factor()));

            let mut buffer_ref = self.buffer.borrow_mut();
            let buffer_created = buffer_ref.is_none();
            let buffer = buffer_ref.get_or_insert_with(|| {
                cosmic_text::Buffer::new_empty(self.style.to_metrics(ctx.layout.scale_factor()))
            });
            text_changed |= buffer_created;

            if text_changed {
                buffer.set_text(
                    &self.text,
                    &fonts
                        .font_selection
                        .get_cosmic_attrs_for_system(&self.style.font),
                    cosmic_text::Shaping::Advanced,
                    self.style.align.into(),
                );
            }

            if text_changed || size_changed || scale_changed {
                let measured_width = measure_text_width(
                    &mut fonts.font_system,
                    &mut fonts.font_selection,
                    &self.text,
                    &self.style,
                    ctx.layout.scale_factor(),
                    max_width,
                )
                .ceil();
                let measured_height = measure_text_height(
                    &mut fonts.font_system,
                    &mut fonts.font_selection,
                    &self.text,
                    &self.style,
                    ctx.layout.scale_factor(),
                    max_width,
                )
                .ceil();

                let physical_text_width = match max_width {
                    // if it's not inline, then we check if anything is RTL or if the text doesn't flow from left to right
                    Some(max_width)
                        if !self.props.inline
                            && (self.style.align != TextAlignment::Start
                                || buffer.layout_runs().any(|run| run.rtl)) =>
                    {
                        max_width.ceil()
                    }
                    // else, just measure the text's width since we have no reason take up the entire width
                    _ => measured_width.max(self.props.min_width * ctx.layout.scale_factor()),
                };

                self.measured_size
                    .set(Vec2::new(measured_width, measured_height));
                self.physical_text_size.set(Vec2::new(
                    physical_text_width,
                    measured_height.min(max_height.unwrap_or(f32::INFINITY)),
                ));
                self.text_size
                    .set((self.physical_text_size.get() / ctx.layout.scale_factor()).round());

                buffer.set_metrics(self.style.to_metrics(ctx.layout.scale_factor()));
                buffer.set_size(Some(self.physical_text_size.get().x), max_height);
            }

            if text_changed || size_changed || scale_changed || scroll_changed {
                if let Some(scroll) = self.scroll {
                    buffer.set_scroll(scroll);
                }

                buffer.shape_until_scroll(&mut fonts.font_system, text_changed);
            }

            self.text_size.get()
        })
    }

    fn paint(&self, ctx: PaintContext<'_>) {
        let layout_rect = ctx.layout.get(ctx.dom.current()).unwrap().rect;

        if self.missing_font_set.get() {
            if has_visible_text(&self.text) {
                ctx.paint.report_text_refusal();
            }
            return;
        }
        let buffer_ref = self.buffer.borrow();
        let Some(buffer) = buffer_ref.as_ref() else {
            return;
        };

        let inv_scale_factor = 1.0 / ctx.layout.scale_factor();
        Fonts::with_active(ctx.dom, |fonts| {
            let text_global = ctx.dom.get_global_or_init(TextGlobalState::new);

            if let Some((start, end)) = self.props.selection {
                for run in buffer.layout_runs() {
                    if !(start.line..=end.line).contains(&run.line_i) {
                        continue;
                    }

                    let y = run.line_top;
                    let h = run.line_height;

                    for (x, w) in run.highlight(start, end) {
                        let pos = Vec2::new(x, y) * inv_scale_factor;
                        let size = Vec2::new(w, h) * inv_scale_factor;

                        let mut selection_rect =
                            PaintRect::new(Rect::from_pos_size(layout_rect.pos() + pos, size));
                        selection_rect.color = self.props.selected_bg_color;
                        selection_rect.add(ctx.paint);
                    }
                }
            }

            let mut glyph_error = false;
            let missing_glyph = buffer
                .layout_runs()
                .flat_map(|run| run.glyphs.iter())
                .any(|glyph| glyph.glyph_id == 0);
            if missing_glyph {
                ctx.paint.report_text_refusal();
                return;
            }
            'runs: for run in buffer.layout_runs() {
                for glyph in run.glyphs {
                    match text_global.get_glyph_render(ctx.paint, &mut fonts.font_system, glyph) {
                        Ok(_) => {}
                        Err(_) => {
                            glyph_error = true;
                            break 'runs;
                        }
                    }
                }
            }

            // Text is a single semantic value. If any raster cannot be safely
            // represented this frame, omit the whole label instead of emitting
            // a plausible but truncated number or identifier.
            if glyph_error {
                ctx.paint.report_text_refusal();
            } else {
                for run in buffer.layout_runs() {
                    for glyph in run.glyphs {
                        if let Ok(Some(render)) =
                            text_global.get_glyph_render(ctx.paint, &mut fonts.font_system, glyph)
                        {
                            paint_text(
                                ctx.paint,
                                inv_scale_factor,
                                run.line_y,
                                glyph,
                                render,
                                layout_rect.pos(),
                                self.style.color,
                            );
                        }
                    }
                }
            }

            if let Some(cursor) = self.props.cursor {
                const CURSOR_WIDTH: f32 = 1.5;

                let cursor_rect = buffer.layout_runs().find_map(|run| {
                    let (x, y) = (run.cursor_position(&cursor)?, run.line_top);
                    let (w, h) = (run.line_w, run.line_height);

                    Some(((x, y), (w, h)))
                });

                self.text_cursor.set(cursor_rect.map(|((x, y), (w, h))| {
                    (
                        Rect::from_pos_size(
                            layout_rect.pos() * ctx.layout.scale_factor() + Vec2::new(0.0, y),
                            Vec2::new(w, h),
                        ),
                        x as i32,
                    )
                }));

                if let Some(((x, y), (_, h))) = cursor_rect {
                    let pos = Vec2::new(x * inv_scale_factor, y * inv_scale_factor);
                    let size = Vec2::new(CURSOR_WIDTH, h * inv_scale_factor);
                    let mut rect = Rect::from_pos_size(layout_rect.pos() + pos, size);
                    let diff_pos = (rect.pos().x - layout_rect.pos().x).min(0.0);
                    let diff_max = (layout_rect.max().x - rect.max().x).min(0.0);
                    rect.set_pos((rect.pos() + Vec2::new(-diff_pos + diff_max, 0.0)).floor());

                    let mut cursor_highlight = PaintRect::new(rect);
                    cursor_highlight.color = self.props.cursor_color;
                    cursor_highlight.add(ctx.paint);
                }
            }

            if let Some((preedit_cursor, preedit_cursor_end)) =
                self.props.preedit_cursor.zip(self.props.preedit_cursor_end)
            {
                for run in buffer.layout_runs() {
                    if !(preedit_cursor.line..=preedit_cursor_end.line).contains(&run.line_i) {
                        continue;
                    }

                    let y = run.line_top;
                    let h = run.line_height;

                    for (x, w) in run.highlight(preedit_cursor, preedit_cursor_end) {
                        let pos = Vec2::new(x, y + h) * inv_scale_factor - Vec2::new(0.0, 3.0);
                        let size = Vec2::new(w * inv_scale_factor, 3.0);

                        let mut preedit_highlight =
                            PaintRect::new(Rect::from_pos_size(layout_rect.pos() + pos, size));
                        preedit_highlight.color = self.style.color;
                        preedit_highlight.add(ctx.paint);
                    }
                }
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text(
    paint: &mut PaintDom,
    inv_scale_factor: f32,
    line_y: f32,
    glyph: &cosmic_text::LayoutGlyph,
    render: GlyphRender,
    widget_pos: Vec2,
    color: Color,
) {
    let size = render.rect.size().as_vec2();

    let physical = glyph.physical((0.0, 0.0), 1.0);
    let pos = Vec2::new(physical.x as f32, physical.y as f32);

    let mut rect = PaintRect::new(Rect::from_pos_size(
        Vec2::new(pos.x + render.offset.x, pos.y - render.offset.y + line_y) * inv_scale_factor
            + widget_pos,
        Vec2::new(size.x, size.y) * inv_scale_factor,
    ));

    if render.kind == Kind::Mask {
        rect.color = color;
    } else {
        rect.color = Color::CLEAR;
    }
    rect.texture = Some((TextureId::Managed(render.texture), render.tex_rect));
    rect.pipeline = Pipeline::Text;

    rect.add(paint);
}

fn has_visible_text(text: &str) -> bool {
    text.chars()
        .any(|character| !character.is_whitespace() && !is_default_ignorable(character))
}

fn is_default_ignorable(character: char) -> bool {
    matches!(character as u32,
        0x00AD | 0x034F | 0x061C | 0x115F..=0x1160 | 0x17B4..=0x17B5
        | 0x180B..=0x180F | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF
        | 0xFFA0 | 0xFFF0..=0xFFF8 | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

/// Measures the width of a particular string of text, with the given max width and FontSystem.
/// Wraps according to the max width.
///
/// Note: The returned width is in physical unit. The max width must also be in physical unit.
#[must_use]
pub fn measure_text_width(
    font_system: &mut cosmic_text::FontSystem,
    font_selection: &mut FontSelection,
    text: &str,
    style: &TextStyle,
    scale_factor: f32,
    max_width: Option<f32>,
) -> f32 {
    let mut buffer = cosmic_text::Buffer::new_empty(style.to_metrics(scale_factor));
    buffer.set_size(max_width, None);
    buffer.set_text(
        text,
        &font_selection.get_cosmic_attrs_for_system(&style.font),
        cosmic_text::Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(font_system, false);

    buffer
        .layout_runs()
        .map(|run| {
            if run.rtl {
                max_width.unwrap_or(run.line_w)
            } else {
                run.line_w
            }
        })
        .max_by(|a, b| a.partial_cmp(b).unwrap())
        .unwrap_or_default()
}

/// Measures the height of a particular string of text, with the given max width and FontSystem.
/// Wraps according to the max width.
///
/// Note: The returned height is in physical unit. The max width must also be in physical unit.
#[must_use]
pub fn measure_text_height(
    font_system: &mut cosmic_text::FontSystem,
    font_selection: &mut FontSelection,
    text: &str,
    style: &TextStyle,
    scale_factor: f32,
    max_width: Option<f32>,
) -> f32 {
    let mut buffer = cosmic_text::Buffer::new_empty(style.to_metrics(scale_factor));
    buffer.set_size(max_width, None);
    buffer.set_text(
        text,
        &font_selection.get_cosmic_attrs_for_system(&style.font),
        cosmic_text::Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(font_system, false);

    buffer.layout_runs().map(|run| run.line_height).sum::<f32>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use yakui_core::paint::{PaintLimits, PaintResult};
    use yakui_core::{ManagedTextureId, TextureId, Yakui};

    fn set_limit(ui: &mut Yakui, size: u32) {
        ui.set_paint_limit(PaintLimits {
            max_texture_size_1d: size,
            max_texture_size_2d: size,
            max_texture_size_3d: size,
        });
    }

    fn paint_labels(ui: &mut Yakui, labels: &[&str]) -> PaintResult {
        ui.start();
        crate::column(|| {
            for label in labels {
                RenderText::new().show(label, &TextStyle::label());
            }
        });
        ui.finish();
        ui.paint().result()
    }

    fn text_draws(paint: &PaintDom) -> Vec<(ManagedTextureId, Vec<Vertex>)> {
        paint
            .layers()
            .iter()
            .flat_map(|layer| &layer.calls)
            .filter(|call| call.pipeline == Pipeline::Text)
            .map(|call| {
                let texture = match call.texture {
                    Some(TextureId::Managed(texture)) => texture,
                    _ => panic!("text draw must use a managed glyph texture"),
                };
                (texture, call.vertices.clone())
            })
            .collect()
    }

    use yakui_core::paint::Vertex;

    #[test]
    fn real_text_paint_reports_refusals_and_resets_per_full_traversal() {
        let mut ui = Yakui::new();
        set_limit(&mut ui, 3);

        let result = paint_labels(&mut ui, &[".W", "A"]);
        assert!(result.text_refused());
        assert!(
            text_draws(ui.paint_dom()).is_empty(),
            "refused labels draw no prefix"
        );
        assert!(ui.paint().result().text_refused());
        assert!(text_draws(ui.paint_dom()).is_empty());

        // A full paint in the same build reports its own traversal result.
        ui.set_paint_limit(PaintLimits {
            max_texture_size_1d: 256,
            max_texture_size_2d: 256,
            max_texture_size_3d: 256,
        });
        assert!(!ui.paint().result().text_refused());
        let draws = text_draws(ui.paint_dom());
        assert!(!draws.is_empty());
        assert!(draws.iter().all(|(_, vertices)| !vertices.is_empty()));
        let first_texture = draws[0].0;
        let retained_pixels = ui
            .paint_dom()
            .textures()
            .get(first_texture)
            .unwrap()
            .data()
            .to_vec();
        let repeated = ui.paint().result();
        assert!(!repeated.text_refused());
        assert_eq!(text_draws(ui.paint_dom())[0].0, first_texture);
        assert_eq!(
            ui.paint_dom().textures().get(first_texture).unwrap().data(),
            retained_pixels
        );
    }

    #[test]
    fn successful_labels_after_refusal_and_zero_ink_are_distinguished() {
        let mut ui = Yakui::new();
        set_limit(&mut ui, 3);
        let result = paint_labels(&mut ui, &[".W", "."]);
        assert!(result.text_refused());
        assert!(
            !text_draws(ui.paint_dom()).is_empty(),
            "later successful label paints"
        );
        assert_eq!(
            text_draws(ui.paint_dom())
                .iter()
                .map(|(_, vertices)| vertices.len())
                .sum::<usize>(),
            4,
            "only the later successful label emits text geometry"
        );

        let mut prefix = Yakui::new();
        set_limit(&mut prefix, 3);
        assert!(!paint_labels(&mut prefix, &["."]).text_refused());
        assert_eq!(text_draws(prefix.paint_dom())[0].1.len(), 4);

        let mut blank = Yakui::new();
        set_limit(&mut blank, 3);
        let result = paint_labels(&mut blank, &[" "]);
        assert!(!result.text_refused());
        assert!(text_draws(blank.paint_dom()).is_empty());

        let mut ignorable = Yakui::new();
        set_limit(&mut ignorable, 256);
        let result = paint_labels(&mut ignorable, &["\u{200d}"]);
        assert!(!result.text_refused());
        assert!(text_draws(ignorable.paint_dom()).is_empty());
    }

    #[test]
    fn missing_visible_coverage_refuses_the_whole_label_but_blank_text_succeeds() {
        let mut missing = Yakui::new();
        set_limit(&mut missing, 256);
        let result = paint_labels(&mut missing, &["A\u{10ffff}W"]);
        assert!(result.text_refused());
        assert!(text_draws(missing.paint_dom()).is_empty());

        let mut blank = Yakui::new();
        set_limit(&mut blank, 256);
        let result = paint_labels(&mut blank, &[" "]);
        assert!(!result.text_refused());
        assert!(text_draws(blank.paint_dom()).is_empty());

        let mut cleared = Yakui::new();
        Fonts::install(cleared.dom(), crate::font::FontConfiguration::new("en-US")).unwrap();
        set_limit(&mut cleared, 256);
        assert!(paint_labels(&mut cleared, &["A"]).text_refused());
        assert!(text_draws(cleared.paint_dom()).is_empty());
        let result = paint_labels(&mut cleared, &[" \t\u{200d}\u{2060}\u{fe0f}"]);
        assert!(!result.text_refused());
        assert!(text_draws(cleared.paint_dom()).is_empty());
    }

    #[test]
    fn refusal_result_is_independent_for_separate_and_forked_contexts() {
        let mut refusing = Yakui::new();
        set_limit(&mut refusing, 3);
        let result = paint_labels(&mut refusing, &["A"]);
        assert!(result.text_refused());

        let mut independent = Yakui::new();
        set_limit(&mut independent, 256);
        let result = paint_labels(&mut independent, &["A"]);
        assert!(!result.text_refused());
        assert!(!text_draws(independent.paint_dom()).is_empty());

        let mut forked = refusing.fork();
        assert!(!forked.paint_dom().result().text_refused());
        assert!(refusing.paint_dom().result().text_refused());
        set_limit(&mut forked, 3);
        let fork_result = paint_labels(&mut forked, &[".W", "."]);
        assert!(fork_result.text_refused());
        assert!(!independent.paint_dom().result().text_refused());
        assert!(refusing.paint_dom().result().text_refused());
        assert!(!text_draws(independent.paint_dom()).is_empty());
    }
}
