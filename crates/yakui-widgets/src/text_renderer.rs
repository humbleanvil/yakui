use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use yakui_core::geometry::{Rect, URect, UVec2, Vec2};
use yakui_core::paint::{PaintDom, Texture, TextureFilter, TextureFormat};
use yakui_core::ManagedTextureId;

const PAGE_SIZE: u32 = 256;
const MAX_ATLAS_BYTES: usize = 4 * 1024 * 1024;
const MAX_CACHED_GLYPHS: usize = 8_192;
const MAX_ATLAS_PAGES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Mask,
    Color,
}

impl Kind {
    fn num_channels(self) -> usize {
        match self {
            Kind::Mask => 1,
            Kind::Color => 4,
        }
    }

    fn texture_format(self) -> TextureFormat {
        match self {
            Kind::Mask => TextureFormat::R8,
            Kind::Color => TextureFormat::Rgba8Srgb,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlyphRender {
    pub(crate) kind: Kind,
    pub rect: URect,
    pub offset: Vec2,
    pub tex_rect: Rect,
    pub texture: ManagedTextureId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AtlasError {
    NoTextureLimit,
    NoTextureCapacity,
    MetadataCapacity,
    GlyphTooLarge,
    MissingRaster,
    BadRasterData,
    UnsupportedSubpixel,
    ColorOverride,
}

impl std::fmt::Display for AtlasError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::NoTextureLimit => "the paint device did not provide texture limits",
            Self::NoTextureCapacity => "the bounded glyph atlas is full",
            Self::MetadataCapacity => "the bounded glyph cache metadata is full",
            Self::GlyphTooLarge => "a glyph exceeds the supported atlas page size",
            Self::MissingRaster => "the font rasterizer returned no glyph image",
            Self::BadRasterData => "the font rasterizer returned inconsistent glyph pixels",
            Self::UnsupportedSubpixel => "subpixel glyph masks are unsupported",
            Self::ColorOverride => "per-glyph color overrides are unsupported",
        };
        f.write_str(message)
    }
}

fn raster_image(
    image: Option<cosmic_text::SwashImage>,
) -> Result<cosmic_text::SwashImage, AtlasError> {
    image.ok_or(AtlasError::MissingRaster)
}

fn has_ink(image: &cosmic_text::SwashImage) -> bool {
    image.placement.width != 0 && image.placement.height != 0
}

#[derive(Debug)]
struct AtlasPage {
    texture: ManagedTextureId,
    size: UVec2,
    next: UVec2,
    row_height: u32,
    created_frame_id: u64,
}

impl AtlasPage {
    fn allocate(&mut self, glyph_size: UVec2) -> Option<URect> {
        if glyph_size.x > self.size.x || glyph_size.y > self.size.y {
            return None;
        }

        let mut pos = self.next;
        let mut row_height = self.row_height;
        if pos.x.checked_add(glyph_size.x)? > self.size.x {
            pos.x = 0;
            pos.y = pos.y.checked_add(row_height)?;
            row_height = 0;
        }
        if pos.y.checked_add(glyph_size.y)? > self.size.y {
            return None;
        }

        let next = UVec2::new(
            pos.x + glyph_size.x + u32::from(glyph_size.x < self.size.x),
            pos.y,
        );
        row_height = row_height.max(glyph_size.y + u32::from(glyph_size.y < self.size.y));
        self.next = next;
        self.row_height = row_height;
        Some(URect::from_pos_size(pos, glyph_size))
    }
}

#[derive(Debug)]
struct InnerAtlas {
    kind: Kind,
    pages: Vec<AtlasPage>,
}

impl InnerAtlas {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            pages: Vec::new(),
        }
    }

    fn clear(&mut self, paint: &mut PaintDom) {
        for page in self.pages.drain(..) {
            paint.remove_texture(page.texture);
        }
    }

    fn page_size(&self, paint: &PaintDom) -> Result<UVec2, AtlasError> {
        let limit = paint
            .limits()
            .ok_or(AtlasError::NoTextureLimit)?
            .max_texture_size_2d;
        let side = PAGE_SIZE.min(limit);
        if side == 0 {
            return Err(AtlasError::NoTextureLimit);
        }
        Ok(UVec2::new(side, side))
    }

    fn add_page(
        &mut self,
        paint: &mut PaintDom,
        bytes_remaining: &mut usize,
        pages_remaining: &mut usize,
    ) -> Result<usize, AtlasError> {
        let size = self.page_size(paint)?;
        let bytes = (size.x as usize)
            .checked_mul(size.y as usize)
            .and_then(|pixels| pixels.checked_mul(self.kind.num_channels()))
            .ok_or(AtlasError::NoTextureCapacity)?;
        if bytes > *bytes_remaining || *pages_remaining == 0 {
            return Err(AtlasError::NoTextureCapacity);
        }

        let mut texture = Texture::new(self.kind.texture_format(), size, vec![0; bytes]);
        texture.mag_filter = TextureFilter::Linear;
        texture.min_filter = TextureFilter::Linear;
        let texture = paint.add_texture(texture);
        self.pages.push(AtlasPage {
            texture,
            size,
            next: UVec2::ZERO,
            row_height: 0,
            created_frame_id: paint.frame_id(),
        });
        *bytes_remaining -= bytes;
        *pages_remaining -= 1;
        Ok(self.pages.len() - 1)
    }

    fn insert(
        &mut self,
        paint: &mut PaintDom,
        bytes_remaining: &mut usize,
        pages_remaining: &mut usize,
        image: &cosmic_text::SwashImage,
    ) -> Result<GlyphRender, AtlasError> {
        let kind = match image.content {
            cosmic_text::SwashContent::Mask => Kind::Mask,
            cosmic_text::SwashContent::Color => Kind::Color,
            cosmic_text::SwashContent::SubpixelMask => return Err(AtlasError::UnsupportedSubpixel),
        };
        if kind != self.kind {
            return Err(AtlasError::BadRasterData);
        }

        let glyph_size = UVec2::new(image.placement.width, image.placement.height);
        if glyph_size.x == 0 || glyph_size.y == 0 {
            return Err(AtlasError::BadRasterData);
        }
        let expected = (glyph_size.x as usize)
            .checked_mul(glyph_size.y as usize)
            .and_then(|pixels| pixels.checked_mul(self.kind.num_channels()))
            .ok_or(AtlasError::BadRasterData)?;
        if image.data.len() != expected {
            return Err(AtlasError::BadRasterData);
        }
        let page_size = self.page_size(paint)?;
        if glyph_size.x > page_size.x || glyph_size.y > page_size.y {
            return Err(AtlasError::GlyphTooLarge);
        }

        let mut destination = None;
        for (page_index, page) in self.pages.iter_mut().enumerate() {
            if let Some(rect) = page.allocate(glyph_size) {
                destination = Some((page_index, rect));
                break;
            }
        }
        let (page_index, rect) = match destination {
            Some(destination) => destination,
            None => {
                let page_index = self.add_page(paint, bytes_remaining, pages_remaining)?;
                let page = &mut self.pages[page_index];
                let Some(rect) = page.allocate(glyph_size) else {
                    return Err(AtlasError::GlyphTooLarge);
                };
                (page_index, rect)
            }
        };

        let page = &self.pages[page_index];
        let scale = UVec2::new(self.kind.num_channels() as u32, 1);
        let mut textures = paint.textures_mut();
        let texture = textures
            .get_mut(page.texture)
            .ok_or(AtlasError::NoTextureCapacity)?;
        blit(
            rect.pos() * scale,
            glyph_size * scale,
            &image.data,
            page.size * scale,
            texture.data_mut(),
        );
        drop(textures);
        if page.created_frame_id != paint.frame_id() {
            paint.mark_texture_modified(page.texture);
        }

        Ok(GlyphRender {
            kind: self.kind,
            rect,
            offset: Vec2::new(image.placement.left as f32, image.placement.top as f32),
            tex_rect: rect.as_rect() / page.size.as_vec2(),
            texture: page.texture,
        })
    }
}

#[inline]
fn blit(pos: UVec2, src_size: UVec2, src: &[u8], dst_size: UVec2, dst: &mut [u8]) {
    for row in 0..src_size.y {
        let source_start = (row * src_size.x) as usize;
        let source_end = source_start + src_size.x as usize;
        let destination_start = ((row + pos.y) * dst_size.x + pos.x) as usize;
        let destination_end = destination_start + src_size.x as usize;
        dst[destination_start..destination_end].copy_from_slice(&src[source_start..source_end]);
    }
}

/// A bounded atlas that retains glyphs across build frames until rollover.
#[derive(Debug)]
pub struct TextAtlas {
    color_atlas: InnerAtlas,
    mask_atlas: InnerAtlas,
    swash: cosmic_text::SwashCache,
    glyphs: HashMap<cosmic_text::CacheKey, Option<GlyphRender>>,
    max_bytes: usize,
    max_glyphs: usize,
    max_pages: usize,
    bytes_remaining: usize,
    pages_remaining: usize,
}

impl TextAtlas {
    /// Creates a new [`TextAtlas`].
    pub fn new() -> Self {
        Self::with_budget(MAX_ATLAS_BYTES, MAX_CACHED_GLYPHS)
    }

    fn with_budget(max_bytes: usize, max_glyphs: usize) -> Self {
        Self {
            color_atlas: InnerAtlas::new(Kind::Color),
            mask_atlas: InnerAtlas::new(Kind::Mask),
            swash: cosmic_text::SwashCache::new(),
            glyphs: HashMap::new(),
            max_bytes: max_bytes.min(MAX_ATLAS_BYTES),
            max_glyphs: max_glyphs.min(MAX_CACHED_GLYPHS),
            max_pages: MAX_ATLAS_PAGES,
            bytes_remaining: max_bytes.min(MAX_ATLAS_BYTES),
            pages_remaining: MAX_ATLAS_PAGES,
        }
    }

    fn begin_frame(&mut self, paint: &mut PaintDom) {
        self.color_atlas.clear(paint);
        self.mask_atlas.clear(paint);
        self.glyphs.clear();
        self.bytes_remaining = self.max_bytes;
        self.pages_remaining = self.max_pages;
    }

    fn fonts_changed(&mut self) {
        // Keep this frame's pages alive: earlier paint calls may still refer to
        // them. New glyphs receive fresh slots and consume the same frame budget.
        self.glyphs.clear();
    }

    fn get_or_insert(
        &mut self,
        paint: &mut PaintDom,
        font_system: &mut cosmic_text::FontSystem,
        glyph: &cosmic_text::LayoutGlyph,
    ) -> Result<Option<GlyphRender>, AtlasError> {
        if glyph.color_opt.is_some() {
            return Err(AtlasError::ColorOverride);
        }
        let physical_glyph = glyph.physical((0.0, 0.0), 1.0);
        if let Some(render) = self.glyphs.get(&physical_glyph.cache_key) {
            return Ok(render.clone());
        }
        if self.glyphs.len() >= self.max_glyphs {
            return Err(AtlasError::MetadataCapacity);
        }

        let image = raster_image(
            self.swash
                .get_image_uncached(font_system, physical_glyph.cache_key),
        )?;
        if !has_ink(&image) {
            self.glyphs.insert(physical_glyph.cache_key, None);
            return Ok(None);
        }

        let atlas = match image.content {
            cosmic_text::SwashContent::Mask => &mut self.mask_atlas,
            cosmic_text::SwashContent::Color => &mut self.color_atlas,
            cosmic_text::SwashContent::SubpixelMask => return Err(AtlasError::UnsupportedSubpixel),
        };
        let render = atlas.insert(
            paint,
            &mut self.bytes_remaining,
            &mut self.pages_remaining,
            &image,
        )?;
        self.glyphs
            .insert(physical_glyph.cache_key, Some(render.clone()));
        Ok(Some(render))
    }
}

#[derive(Debug)]
struct InnerTextState {
    atlas: TextAtlas,
    frame_id: Option<u64>,
    font_generation: Option<u64>,
    rollover_pending: bool,
    texture_limit: Option<u32>,
    diagnosed: HashSet<AtlasError>,
}

impl InnerTextState {
    fn fonts_changed(&mut self) {
        self.atlas.fonts_changed();
        self.rollover_pending = true;
    }

    fn sync_font_generation(&mut self, generation: u64) {
        if self.font_generation != Some(generation) {
            self.fonts_changed();
            self.font_generation = Some(generation);
        }
    }

    fn advance_frame(&mut self, paint: &mut PaintDom) {
        let texture_limit = paint.limits().map(|limits| limits.max_texture_size_2d);
        if self.texture_limit.is_some() && self.texture_limit != texture_limit {
            self.rollover_pending = true;
        }
        self.texture_limit = texture_limit;

        if self.frame_id != Some(paint.frame_id()) {
            if self.rollover_pending {
                self.atlas.begin_frame(paint);
                self.rollover_pending = false;
            }
            self.frame_id = Some(paint.frame_id());
        }
    }

    fn get_glyph_render(
        &mut self,
        paint: &mut PaintDom,
        font_system: &mut cosmic_text::FontSystem,
        glyph: &cosmic_text::LayoutGlyph,
    ) -> Result<Option<GlyphRender>, AtlasError> {
        self.advance_frame(paint);

        let result = self.atlas.get_or_insert(paint, font_system, glyph);
        if let Err(error) = result {
            if matches!(
                error,
                AtlasError::MetadataCapacity | AtlasError::NoTextureCapacity
            ) {
                self.rollover_pending = true;
            }
            if self.diagnosed.insert(error) {
                log::warn!("Yakui omitted a complete text label: {error}");
            }
        }
        result
    }
}

/// Shared state used by text widgets to cache rasterized glyphs.
#[derive(Debug, Clone)]
pub struct TextGlobalState {
    inner: Rc<std::cell::RefCell<InnerTextState>>,
}

impl TextGlobalState {
    pub(crate) fn sync_font_generation(&self, generation: u64) {
        self.inner.borrow_mut().sync_font_generation(generation)
    }

    pub(crate) fn get_glyph_render(
        &self,
        paint: &mut PaintDom,
        font_system: &mut cosmic_text::FontSystem,
        glyph: &cosmic_text::LayoutGlyph,
    ) -> Result<Option<GlyphRender>, AtlasError> {
        self.inner
            .borrow_mut()
            .get_glyph_render(paint, font_system, glyph)
    }

    pub(crate) fn new() -> Self {
        Self {
            inner: Rc::new(std::cell::RefCell::new(InnerTextState {
                atlas: TextAtlas::new(),
                frame_id: None,
                font_generation: None,
                rollover_pending: false,
                texture_limit: None,
                diagnosed: HashSet::new(),
            })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yakui_core::paint::{PaintLimits, TextureChange};

    fn paint(limit: u32) -> PaintDom {
        let mut paint = PaintDom::new();
        paint.set_limit(PaintLimits {
            max_texture_size_1d: limit,
            max_texture_size_2d: limit,
            max_texture_size_3d: limit,
        });
        paint.start();
        paint
    }

    fn image(
        kind: cosmic_text::SwashContent,
        width: u32,
        height: u32,
        data: Vec<u8>,
    ) -> cosmic_text::SwashImage {
        cosmic_text::SwashImage {
            content: kind,
            placement: cosmic_text::Placement {
                left: 0,
                top: 0,
                width,
                height,
            },
            data,
            ..Default::default()
        }
    }

    fn shaped_glyphs() -> (
        cosmic_text::FontSystem,
        cosmic_text::LayoutGlyph,
        cosmic_text::LayoutGlyph,
    ) {
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_font_data(include_bytes!("../assets/Roboto-Regular.ttf").to_vec());
        let mut font_system =
            cosmic_text::FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
        let mut buffer =
            cosmic_text::Buffer::new(&mut font_system, cosmic_text::Metrics::new(16.0, 20.0));
        buffer.set_size(None, None);

        let mut shape = |text: &str| {
            buffer.set_text(
                text,
                &cosmic_text::Attrs::new(),
                cosmic_text::Shaping::Advanced,
                None,
            );
            buffer.shape_until_scroll(&mut font_system, false);
            buffer
                .layout_runs()
                .next()
                .and_then(|run| run.glyphs.first())
                .expect("test string shapes to one glyph")
                .clone()
        };

        let blank = shape(" ");
        let ink = shape("A");
        (font_system, blank, ink)
    }

    #[test]
    fn small_budget_reports_capacity_without_overwriting_cached_pixels() {
        let mut paint = paint(4);
        let atlas = TextAtlas::with_budget(16, 8);
        let mut remaining = atlas.bytes_remaining;
        let mut pages_remaining = 4;
        let mut mask = InnerAtlas::new(Kind::Mask);
        let first = image(cosmic_text::SwashContent::Mask, 2, 2, vec![1, 2, 3, 4]);
        let render = mask
            .insert(&mut paint, &mut remaining, &mut pages_remaining, &first)
            .unwrap();
        let second = image(cosmic_text::SwashContent::Mask, 3, 3, vec![5; 9]);
        assert!(matches!(
            mask.insert(&mut paint, &mut remaining, &mut pages_remaining, &second),
            Err(AtlasError::NoTextureCapacity)
        ));
        let textures = paint.textures();
        let texture = textures.get(render.texture).unwrap();
        assert_eq!(texture.size(), UVec2::splat(4));
        assert_eq!(&texture.data()[..2], &[1, 2]);
        assert_eq!(&texture.data()[4..6], &[3, 4]);
        assert_eq!(texture.data()[8], 0);
        assert_eq!(remaining, 0);
        assert_eq!(atlas.bytes_remaining, 16);
    }

    #[test]
    fn mask_and_color_use_separate_bounded_pages_and_exact_pixels() {
        let mut paint = paint(4);
        let mut bytes_remaining = 80;
        let mut pages_remaining = 4;
        let mut mask = InnerAtlas::new(Kind::Mask);
        let mut color = InnerAtlas::new(Kind::Color);
        let mask_render = mask
            .insert(
                &mut paint,
                &mut bytes_remaining,
                &mut pages_remaining,
                &image(cosmic_text::SwashContent::Mask, 1, 1, vec![77]),
            )
            .unwrap();
        let color_render = color
            .insert(
                &mut paint,
                &mut bytes_remaining,
                &mut pages_remaining,
                &image(cosmic_text::SwashContent::Color, 1, 1, vec![1, 2, 3, 4]),
            )
            .unwrap();
        assert_eq!(
            &paint.textures().get(mask_render.texture).unwrap().data()[..1],
            &[77]
        );
        assert_eq!(
            &paint.textures().get(color_render.texture).unwrap().data()[..4],
            &[1, 2, 3, 4]
        );
        assert_eq!(
            paint
                .textures()
                .get(color_render.texture)
                .unwrap()
                .data()
                .len(),
            64
        );
        assert_eq!(bytes_remaining, 0);
    }

    #[test]
    fn rejects_oversized_and_malformed_rasters_without_panicking() {
        let mut paint = paint(4);
        let mut mask = InnerAtlas::new(Kind::Mask);
        let mut remaining = MAX_ATLAS_BYTES;
        let mut pages_remaining = 4;
        assert!(matches!(
            mask.insert(
                &mut paint,
                &mut remaining,
                &mut pages_remaining,
                &image(cosmic_text::SwashContent::Mask, 5, 1, vec![1; 5])
            ),
            Err(AtlasError::GlyphTooLarge)
        ));
        assert!(matches!(
            mask.insert(
                &mut paint,
                &mut remaining,
                &mut pages_remaining,
                &image(cosmic_text::SwashContent::Mask, 2, 2, vec![1])
            ),
            Err(AtlasError::BadRasterData)
        ));
        assert!(matches!(
            mask.insert(
                &mut paint,
                &mut remaining,
                &mut pages_remaining,
                &image(cosmic_text::SwashContent::SubpixelMask, 1, 1, vec![0; 4])
            ),
            Err(AtlasError::UnsupportedSubpixel)
        ));
    }

    #[test]
    fn frame_rollover_retires_managed_ids_and_preserves_complete_revision_edits() {
        let mut paint = paint(4);
        let mut mask = InnerAtlas::new(Kind::Mask);
        let mut remaining = 64;
        let mut pages_remaining = 4;
        let inserted = mask
            .insert(
                &mut paint,
                &mut remaining,
                &mut pages_remaining,
                &image(cosmic_text::SwashContent::Mask, 1, 1, vec![9]),
            )
            .unwrap();
        assert_eq!(
            paint
                .textures()
                .edits()
                .find(|(id, _)| *id == inserted.texture)
                .unwrap()
                .1,
            TextureChange::Added
        );
        paint.start();
        mask.clear(&mut paint);
        assert!(paint.textures().get(inserted.texture).is_none());
        assert_eq!(
            paint
                .textures()
                .edits()
                .find(|(id, _)| *id == inserted.texture)
                .unwrap()
                .1,
            TextureChange::Removed
        );
    }

    #[test]
    fn shelf_allocator_keeps_previous_rects_disjoint() {
        let mut page = AtlasPage {
            texture: {
                let mut paint = PaintDom::new();
                paint.add_texture(Texture::new(TextureFormat::R8, UVec2::ONE, vec![0]))
            },
            size: UVec2::splat(5),
            next: UVec2::ZERO,
            row_height: 0,
            created_frame_id: 0,
        };
        let first = page.allocate(UVec2::new(2, 2)).unwrap();
        let second = page.allocate(UVec2::new(2, 2)).unwrap();
        let third = page.allocate(UVec2::new(2, 2)).unwrap();
        assert_eq!(first.pos(), UVec2::ZERO);
        assert_eq!(second.pos(), UVec2::new(3, 0));
        assert_eq!(third.pos(), UVec2::new(0, 3));
    }

    #[test]
    fn failed_shelf_probe_does_not_corrupt_following_allocation() {
        let mut paint = paint(4);
        let texture = paint.add_texture(Texture::new(
            TextureFormat::R8,
            UVec2::splat(4),
            vec![0; 16],
        ));
        let mut page = AtlasPage {
            texture,
            size: UVec2::splat(4),
            next: UVec2::ZERO,
            row_height: 0,
            created_frame_id: paint.frame_id(),
        };
        let first = page.allocate(UVec2::new(3, 1)).unwrap();
        assert!(page.allocate(UVec2::new(2, 3)).is_none());
        let fitting_after_probe = page.allocate(UVec2::new(1, 2)).unwrap();
        assert_eq!(first.pos(), UVec2::ZERO);
        assert_eq!(fitting_after_probe.pos(), UVec2::new(0, 2));
    }

    #[test]
    fn raster_failures_and_zero_ink_are_distinguished() {
        assert!(matches!(raster_image(None), Err(AtlasError::MissingRaster)));
        let blank = image(cosmic_text::SwashContent::Mask, 0, 8, Vec::new());
        assert!(!has_ink(&blank));
        let ink = image(cosmic_text::SwashContent::Mask, 1, 1, vec![1]);
        assert!(has_ink(&ink));
    }

    #[test]
    fn real_cache_path_memoizes_blank_glyph_bounds_metadata_and_recovers_next_frame() {
        let mut paint = paint(PAGE_SIZE);
        let (mut font_system, blank, ink) = shaped_glyphs();
        let mut state = InnerTextState {
            atlas: TextAtlas::with_budget(MAX_ATLAS_BYTES, 1),
            frame_id: Some(paint.frame_id()),
            font_generation: None,
            rollover_pending: false,
            texture_limit: Some(PAGE_SIZE),
            diagnosed: HashSet::new(),
        };
        let blank_key = blank.physical((0.0, 0.0), 1.0).cache_key;
        let ink_key = ink.physical((0.0, 0.0), 1.0).cache_key;

        assert!(state
            .get_glyph_render(&mut paint, &mut font_system, &blank)
            .unwrap()
            .is_none());
        assert!(matches!(state.atlas.glyphs.get(&blank_key), Some(None)));
        assert!(state
            .get_glyph_render(&mut paint, &mut font_system, &blank)
            .unwrap()
            .is_none());
        assert_eq!(state.atlas.glyphs.len(), 1);
        assert_eq!(state.atlas.bytes_remaining, MAX_ATLAS_BYTES);

        assert!(matches!(
            state.get_glyph_render(&mut paint, &mut font_system, &ink),
            Err(AtlasError::MetadataCapacity)
        ));
        assert!(state.rollover_pending);
        assert!(!state.atlas.glyphs.contains_key(&ink_key));
        assert!(state.atlas.mask_atlas.pages.is_empty());
        assert_eq!(state.atlas.bytes_remaining, MAX_ATLAS_BYTES);

        paint.start();
        let render = state
            .get_glyph_render(&mut paint, &mut font_system, &ink)
            .unwrap()
            .expect("ink glyph fits after the bounded cache rolls over");
        assert_eq!(state.atlas.glyphs.len(), 1);
        assert!(state.atlas.glyphs.contains_key(&ink_key));
        assert_eq!(state.atlas.pages_remaining, MAX_ATLAS_PAGES - 1);
        assert_eq!(
            state.atlas.bytes_remaining,
            MAX_ATLAS_BYTES - (PAGE_SIZE as usize * PAGE_SIZE as usize)
        );

        let expected = state
            .atlas
            .swash
            .get_image_uncached(&mut font_system, ink_key)
            .expect("ink glyph has a raster image");
        let texture = paint.textures();
        let texture = texture.get(render.texture).unwrap();
        let texture_width = texture.size().x as usize;
        let rect_pos = render.rect.pos();
        let rect_size = render.rect.size();
        let pixels = texture.data();
        for row in 0..rect_size.y as usize {
            let actual_start = (rect_pos.y as usize + row) * texture_width + rect_pos.x as usize;
            let expected_start = row * rect_size.x as usize;
            assert_eq!(
                &pixels[actual_start..actual_start + rect_size.x as usize],
                &expected.data[expected_start..expected_start + rect_size.x as usize]
            );
        }
    }

    #[test]
    fn stable_frames_retain_pages_and_font_reset_rolls_over_next_frame() {
        let mut paint = paint(4);
        let mut state = InnerTextState {
            atlas: TextAtlas::with_budget(64, 8),
            frame_id: Some(paint.frame_id()),
            font_generation: None,
            rollover_pending: false,
            texture_limit: paint.limits().map(|limits| limits.max_texture_size_2d),
            diagnosed: HashSet::new(),
        };
        let mut pages_remaining = 4;
        let first = state
            .atlas
            .mask_atlas
            .insert(
                &mut paint,
                &mut state.atlas.bytes_remaining,
                &mut pages_remaining,
                &image(cosmic_text::SwashContent::Mask, 1, 1, vec![12]),
            )
            .unwrap();

        paint.start();
        state.advance_frame(&mut paint);
        assert!(paint.textures().get(first.texture).is_some());
        state
            .atlas
            .mask_atlas
            .insert(
                &mut paint,
                &mut state.atlas.bytes_remaining,
                &mut state.atlas.pages_remaining,
                &image(cosmic_text::SwashContent::Mask, 1, 1, vec![34]),
            )
            .unwrap();
        assert_eq!(
            paint
                .textures()
                .edits()
                .find(|(id, _)| *id == first.texture)
                .unwrap()
                .1,
            TextureChange::Modified
        );
        state.fonts_changed();
        // A widget can resolve the next glyph immediately after this reset in
        // the same paint traversal. Rollover must wait for the next build epoch.
        state.advance_frame(&mut paint);
        let replacement = state
            .atlas
            .mask_atlas
            .insert(
                &mut paint,
                &mut state.atlas.bytes_remaining,
                &mut state.atlas.pages_remaining,
                &image(cosmic_text::SwashContent::Mask, 1, 1, vec![56]),
            )
            .unwrap();
        assert_eq!(replacement.texture, first.texture);
        let textures = paint.textures();
        let pixels = textures.get(first.texture).unwrap().data();
        assert_eq!(pixels[0], 12);
        assert_eq!(pixels[2], 34);
        assert_eq!(pixels[8], 56);
        drop(textures);

        paint.start();
        state.advance_frame(&mut paint);
        assert!(paint.textures().get(first.texture).is_none());
        assert!(!state.rollover_pending);
    }

    #[test]
    fn inter_frame_churn_reuses_one_bounded_page_until_rollover() {
        let mut paint = paint(4);
        let mut state = InnerTextState {
            atlas: TextAtlas::with_budget(16, 8),
            frame_id: Some(paint.frame_id()),
            font_generation: None,
            rollover_pending: false,
            texture_limit: Some(4),
            diagnosed: HashSet::new(),
        };
        let first = state
            .atlas
            .mask_atlas
            .insert(
                &mut paint,
                &mut state.atlas.bytes_remaining,
                &mut state.atlas.pages_remaining,
                &image(cosmic_text::SwashContent::Mask, 1, 1, vec![1]),
            )
            .unwrap();

        for value in 2..5 {
            paint.start();
            state.advance_frame(&mut paint);
            state
                .atlas
                .mask_atlas
                .insert(
                    &mut paint,
                    &mut state.atlas.bytes_remaining,
                    &mut state.atlas.pages_remaining,
                    &image(cosmic_text::SwashContent::Mask, 1, 1, vec![value]),
                )
                .unwrap();
            assert_eq!(paint.textures().iter().count(), 1);
            assert!(paint.textures().get(first.texture).is_some());
        }

        state.rollover_pending = true;
        paint.start();
        state.advance_frame(&mut paint);
        assert!(paint.textures().get(first.texture).is_none());
        assert_eq!(paint.textures().iter().count(), 0);
        assert_eq!(state.atlas.bytes_remaining, 16);
        assert_eq!(state.atlas.pages_remaining, MAX_ATLAS_PAGES);
    }
}
