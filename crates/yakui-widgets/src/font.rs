use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use cosmic_text::skrifa::MetadataProvider;
use yakui_core::dom::Dom;

use crate::style::{FontFamily, FontKey, FontStyle, FontWeight, FontWidth};

pub struct Fonts;

#[derive(Clone)]
struct FontsHandle {
    inner: Rc<RefCell<FontsState>>,
}

/// A complete replacement font set. Build and validate one configuration, then
/// install it on a DOM; the active set changes at the next widget-build epoch.
#[derive(Clone)]
pub struct FontConfiguration {
    locale: String,
    sources: Vec<(Arc<Vec<u8>>, FontAttributes)>,
    load_system_fonts: bool,
    aliases: FamilyAliases,
    fallback: FontFallback,
}

impl std::fmt::Debug for FontConfiguration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontConfiguration")
            .field("locale", &self.locale)
            .field("source_count", &self.sources.len())
            .field("load_system_fonts", &self.load_system_fonts)
            .field("aliases", &self.aliases)
            .field("fallback", &self.fallback)
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct FamilyAliases {
    serif: Option<Cow<'static, str>>,
    sans_serif: Option<Cow<'static, str>>,
    cursive: Option<Cow<'static, str>>,
    fantasy: Option<Cow<'static, str>>,
    monospace: Option<Cow<'static, str>>,
}

/// Immutable family lists passed to Cosmic Text's native fallback matcher.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontFallback {
    common: Vec<&'static str>,
    forbidden: Vec<&'static str>,
    scripts: HashMap<unicode_script::Script, Vec<&'static str>>,
}

impl FontFallback {
    pub fn common(&mut self, families: impl IntoIterator<Item = &'static str>) -> &mut Self {
        self.common.extend(families);
        self
    }

    /// Excludes these families from unconstrained secondary fallback. They may
    /// still serve as the requested primary face or a declared script/common
    /// fallback.
    pub fn forbidden(&mut self, families: impl IntoIterator<Item = &'static str>) -> &mut Self {
        self.forbidden.extend(families);
        self
    }

    pub fn for_script(
        &mut self,
        script: unicode_script::Script,
        families: impl IntoIterator<Item = &'static str>,
    ) -> &mut Self {
        self.scripts.entry(script).or_default().extend(families);
        self
    }
}

/// Font configuration was rejected without replacing the active font set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontConfigurationError {
    MissingFamily(String),
    InvalidFontSource(String),
    AmbiguousFace(String),
}

impl std::fmt::Display for FontConfigurationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingFamily(name) => write!(f, "font family {name:?} is not present"),
            Self::InvalidFontSource(reason) => write!(f, "font source is invalid: {reason}"),
            Self::AmbiguousFace(name) => write!(
                f,
                "font configuration contains multiple faces matching {name:?}"
            ),
        }
    }
}

impl std::error::Error for FontConfigurationError {}

struct ConfiguredFallback(FontFallback);

impl cosmic_text::Fallback for ConfiguredFallback {
    fn common_fallback(&self) -> &[&'static str] {
        &self.0.common
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        &self.0.forbidden
    }

    fn script_fallback(&self, script: unicode_script::Script, _locale: &str) -> &[&'static str] {
        self.0.scripts.get(&script).map_or(&[], Vec::as_slice)
    }
}

impl FontConfiguration {
    /// Creates a deterministic configuration for the specified locale.
    pub fn new(locale: impl Into<String>) -> Self {
        Self {
            locale: locale.into(),
            sources: Vec::new(),
            load_system_fonts: false,
            aliases: FamilyAliases::default(),
            fallback: FontFallback::default(),
        }
    }

    /// Adds a font source and the family-selection attributes associated with it.
    pub fn add_font_source(
        &mut self,
        source: cosmic_text::fontdb::Source,
        attributes: FontAttributes,
    ) -> Result<&mut Self, FontConfigurationError> {
        let bytes: Vec<u8> = match source {
            cosmic_text::fontdb::Source::Binary(data) => data.as_ref().as_ref().to_vec(),
            cosmic_text::fontdb::Source::File(path) => std::fs::read(path)
                .map_err(|error| FontConfigurationError::InvalidFontSource(error.to_string()))?,
            cosmic_text::fontdb::Source::SharedFile(_, data) => data.as_ref().as_ref().to_vec(),
        };
        self.sources.push((Arc::new(bytes), attributes));
        Ok(self)
    }

    /// Include fonts discovered on this machine. This makes the resulting set
    /// environment-dependent; explicit sources remain deterministic.
    pub fn include_system_fonts(&mut self) -> &mut Self {
        self.load_system_fonts = true;
        self
    }

    pub fn alias_serif(&mut self, family: impl Into<Cow<'static, str>>) -> &mut Self {
        self.aliases.serif = Some(family.into());
        self
    }

    pub fn alias_sans_serif(&mut self, family: impl Into<Cow<'static, str>>) -> &mut Self {
        self.aliases.sans_serif = Some(family.into());
        self
    }

    pub fn alias_cursive(&mut self, family: impl Into<Cow<'static, str>>) -> &mut Self {
        self.aliases.cursive = Some(family.into());
        self
    }

    pub fn alias_fantasy(&mut self, family: impl Into<Cow<'static, str>>) -> &mut Self {
        self.aliases.fantasy = Some(family.into());
        self
    }

    pub fn alias_monospace(&mut self, family: impl Into<Cow<'static, str>>) -> &mut Self {
        self.aliases.monospace = Some(family.into());
        self
    }

    /// Supplies Cosmic Text's native fallback policy for script and common
    /// fallback. The policy is fixed for the lifetime of the installed set.
    pub fn fallback(&mut self, fallback: FontFallback) -> &mut Self {
        self.fallback = fallback;
        self
    }

    fn equivalent(&self, other: &Self) -> bool {
        self.locale == other.locale
            && self.load_system_fonts == other.load_system_fonts
            && self.sources == other.sources
            && self.aliases == other.aliases
            && self.fallback == other.fallback
    }

    fn build(self) -> Result<FontsInner, FontConfigurationError> {
        let configuration = self.clone();
        let mut explicit_database = cosmic_text::fontdb::Database::new();
        clear_family(&mut explicit_database);
        let mut explicit_attributes = HashMap::new();
        for (bytes, attributes) in &configuration.sources {
            let source: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
            let ids =
                explicit_database.load_font_source(cosmic_text::fontdb::Source::Binary(source));
            if ids.is_empty() {
                return Err(FontConfigurationError::InvalidFontSource(
                    "font parser found no faces".to_owned(),
                ));
            }
            for id in ids {
                explicit_attributes.insert(id, attributes.clone());
            }
        }
        validate_explicit_faces(&explicit_database)?;

        let mut database = cosmic_text::fontdb::Database::new();
        clear_family(&mut database);
        if configuration.load_system_fonts {
            load_system_font_snapshots(&mut database, &explicit_database);
        }
        let mut final_explicit_attributes = HashMap::new();
        for (bytes, attributes) in &configuration.sources {
            let source: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
            let ids = database.load_font_source(cosmic_text::fontdb::Source::Binary(source));
            for id in ids {
                final_explicit_attributes.insert(id, attributes.clone());
            }
        }

        let source_faces = database.faces().cloned().collect::<Vec<_>>();
        let (source_faces, face_selectors, final_explicit_attributes) =
            add_face_selectors(&mut database, &source_faces, final_explicit_attributes);
        let mut selection = FontSelection::new();
        for face in &source_faces {
            let attributes = final_explicit_attributes
                .get(&face.id)
                .cloned()
                .unwrap_or_default();
            let Some(selector) = face_selectors.get(&face.id) else {
                continue;
            };
            selection.insert_cosmic_attrs(&database, face, &attributes, selector);
        }
        let database_families = database
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect::<HashSet<_>>();
        for family in self
            .fallback
            .common
            .iter()
            .chain(&self.fallback.forbidden)
            .chain(self.fallback.scripts.values().flatten())
        {
            if !database_families.contains(*family) {
                return Err(FontConfigurationError::MissingFamily((*family).to_owned()));
            }
        }

        for alias in [
            self.aliases.serif.as_ref(),
            self.aliases.sans_serif.as_ref(),
            self.aliases.cursive.as_ref(),
            self.aliases.fantasy.as_ref(),
            self.aliases.monospace.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if !selection.font_keys.contains_key(alias) {
                return Err(FontConfigurationError::MissingFamily(alias.to_string()));
            }
        }
        let primary_family = selection.font_keys.keys().next().cloned();
        if let Some(alias) = self.aliases.serif {
            selection.serif_family = alias;
        }
        if let Some(alias) = self.aliases.sans_serif {
            selection.sans_serif_family = alias;
        }
        if let Some(alias) = self.aliases.cursive {
            selection.cursive_family = alias;
        }
        if let Some(alias) = self.aliases.fantasy {
            selection.fantasy_family = alias;
        }
        if let Some(alias) = self.aliases.monospace {
            selection.monospace_family = alias;
        }
        if let Some(primary_family) = primary_family {
            for family in [
                &mut selection.serif_family,
                &mut selection.sans_serif_family,
                &mut selection.cursive_family,
                &mut selection.fantasy_family,
                &mut selection.monospace_family,
            ] {
                if family.is_empty() {
                    *family = primary_family.clone();
                }
            }

            if let Some(family) = selection.registered_family(&selection.serif_family) {
                database.set_serif_family(family);
            }
            if let Some(family) = selection.registered_family(&selection.sans_serif_family) {
                database.set_sans_serif_family(family);
            }
            if let Some(family) = selection.registered_family(&selection.cursive_family) {
                database.set_cursive_family(family);
            }
            if let Some(family) = selection.registered_family(&selection.fantasy_family) {
                database.set_fantasy_family(family);
            }
            if let Some(family) = selection.registered_family(&selection.monospace_family) {
                database.set_monospace_family(family);
            }
        }
        let face_count = source_faces.len();

        let font_system = cosmic_text::FontSystem::new_with_locale_and_db_and_fallback(
            self.locale,
            database,
            ConfiguredFallback(self.fallback),
        );
        Ok(FontsInner {
            font_system,
            font_selection: selection,
            generation: 0,
            face_count,
            configuration,
        })
    }
}

impl Default for FontConfiguration {
    fn default() -> Self {
        let locale = sys_locale::get_locale().unwrap_or_else(|| "en-US".to_owned());
        #[cfg(feature = "default-fonts")]
        {
            let mut config = Self::new(locale);
            static DEFAULT_BYTES: &[u8] = include_bytes!("../assets/Roboto-Regular.ttf");
            config
                .sources
                .push((Arc::new(DEFAULT_BYTES.to_vec()), FontAttributes::default()));
            config.aliases.sans_serif = Some("Roboto".into());
            config
        }
        #[cfg(not(feature = "default-fonts"))]
        {
            Self::new(locale)
        }
    }
}

/// A 4-byte `OpenType` feature tag identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FeatureTag([u8; 4]);

impl FeatureTag {
    pub const fn new(tag: &[u8; 4]) -> Self {
        Self(*tag)
    }

    /// Kerning adjusts spacing between specific character pairs
    pub const KERNING: Self = Self::new(b"kern");
    /// Standard ligatures (fi, fl, etc.)
    pub const STANDARD_LIGATURES: Self = Self::new(b"liga");
    /// Contextual ligatures (context-dependent ligatures)
    pub const CONTEXTUAL_LIGATURES: Self = Self::new(b"clig");
    /// Contextual alternates (glyph substitutions based on context)
    pub const CONTEXTUAL_ALTERNATES: Self = Self::new(b"calt");
    /// Discretionary ligatures (optional stylistic ligatures)
    pub const DISCRETIONARY_LIGATURES: Self = Self::new(b"dlig");
    /// Small caps (lowercase to small capitals)
    pub const SMALL_CAPS: Self = Self::new(b"smcp");
    /// All small caps (uppercase and lowercase to small capitals)
    pub const ALL_SMALL_CAPS: Self = Self::new(b"c2sc");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Feature {
    pub tag: FeatureTag,
    pub value: u32,
}

impl Feature {
    pub const fn new(tag: &[u8; 4], value: u32) -> Self {
        Self {
            tag: FeatureTag::new(tag),
            value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FontAttributes {
    /// Allows you to set an explicit family name for the font, if the parsed name is wrong somehow.
    pub family_name: Option<Cow<'static, str>>,
    /// Letter spacing (tracking) in EM.
    pub letter_spacing: Option<f32>,
    /// Sets the [`OpenType` font features](https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Fonts/OpenType_fonts).
    pub font_features: Vec<Feature>,
}

#[derive(Debug)]
struct FontFaceSelection {
    stretch: FontWidth,
    style: FontStyle,
    weight: FontWeight,
    variable_weight: Option<VariableWeightRange>,
    database_family: String,
    selector_family: String,
    cosmic_attrs: cosmic_text::AttrsOwned,
}

#[derive(Debug, Clone, Copy)]
struct VariableWeightRange {
    min: f32,
    max: f32,
}

impl VariableWeightRange {
    fn contains(self, weight: FontWeight) -> bool {
        (weight.0 as f32) >= self.min && (weight.0 as f32) <= self.max
    }
}

impl FontFaceSelection {
    fn effective_weight(&self, requested: FontWeight) -> FontWeight {
        if self
            .variable_weight
            .is_some_and(|axis| axis.contains(requested))
        {
            requested
        } else {
            self.weight
        }
    }
}

/// Storage for [`cosmic_text::AttrsOwned`] for widgets to borrow.
///
/// Note: the [`FontFamily`](crate::style::FontFamily) in the key will always be ['named'](crate::style::FontFamily::Name) in order to uniquely match the font.
///
/// The name will always be the first one in the list, which would be English US, unless it's missing. See also: [`cosmic_text::fontdb::FaceInfo`].
pub struct FontSelection {
    font_keys: BTreeMap<Cow<'static, str>, Vec<FontFaceSelection>>,
    serif_family: Cow<'static, str>,
    sans_serif_family: Cow<'static, str>,
    cursive_family: Cow<'static, str>,
    fantasy_family: Cow<'static, str>,
    monospace_family: Cow<'static, str>,
}

impl FontSelection {
    fn new() -> Self {
        Self {
            font_keys: BTreeMap::new(),
            serif_family: Cow::default(),
            sans_serif_family: Cow::default(),
            cursive_family: Cow::default(),
            fantasy_family: Cow::default(),
            monospace_family: Cow::default(),
        }
    }

    fn insert_cosmic_attrs(
        &mut self,
        database: &cosmic_text::fontdb::Database,
        face: &cosmic_text::fontdb::FaceInfo,
        font_attrs: &FontAttributes,
        selector_family: &str,
    ) {
        let Some(database_family) = face.families.first().map(|family| family.0.clone()) else {
            return;
        };
        let family_name = font_attrs
            .family_name
            .clone()
            .unwrap_or_else(|| database_family.clone().into());

        if !face.monospaced && self.sans_serif_family.is_empty() {
            self.sans_serif_family = family_name.clone();
        } else if face.monospaced && self.monospace_family.is_empty() {
            self.monospace_family = family_name.clone();
        }

        let mut font_features = cosmic_text::FontFeatures::default();
        for feature in &font_attrs.font_features {
            font_features.set(cosmic_text::FeatureTag::new(&feature.tag.0), feature.value);
        }

        let attrs = cosmic_text::AttrsOwned {
            stretch: face.stretch,
            style: face.style,
            weight: face.weight,

            // Public attrs keep the real family. Retained internal shaping uses
            // the private selector associated with this exact face.
            family_owned: cosmic_text::FamilyOwned::Name(database_family.clone().into()),
            letter_spacing_opt: font_attrs.letter_spacing.map(cosmic_text::LetterSpacing),
            font_features,

            // we don't care about these
            color_opt: None,
            metadata: 0,
            cache_key_flags: cosmic_text::CacheKeyFlags::empty(),
            metrics_opt: None,
            // TODO implement this in TextStyle?
            text_decoration: cosmic_text::TextDecoration::new(),
        };

        let key = FontKey {
            family: FontFamily::Name(family_name.clone()),
            stretch: FontWidth::from(face.stretch),
            style: FontStyle::from(face.style),
            weight: FontWeight::from(face.weight),
        };

        let selected_face = FontFaceSelection {
            stretch: key.stretch,
            style: key.style,
            weight: key.weight,
            variable_weight: database
                .with_face_data(face.id, |font_data, face_index| {
                    let font =
                        cosmic_text::skrifa::FontRef::from_index(font_data, face_index).ok()?;
                    let axis = font
                        .axes()
                        .get_by_tag(cosmic_text::skrifa::Tag::new(b"wght"))?;
                    Some(VariableWeightRange {
                        min: axis.min_value(),
                        max: axis.max_value(),
                    })
                })
                .flatten(),
            database_family,
            selector_family: selector_family.to_owned(),
            cosmic_attrs: attrs,
        };
        self.insert_face(family_name, selected_face);
    }

    fn insert_face(&mut self, family_name: Cow<'static, str>, face: FontFaceSelection) {
        let candidates = self.font_keys.entry(family_name).or_default();
        if let Some(existing) = candidates.iter_mut().find(|candidate| {
            candidate.stretch == face.stretch
                && candidate.style == face.style
                && candidate.weight == face.weight
        }) {
            *existing = face;
        } else {
            candidates.push(face);
        }
    }

    fn resolve_family_name(&self, family: &FontFamily) -> Cow<'static, str> {
        match family {
            FontFamily::Name(name) => name.clone(),
            FontFamily::Serif => self.serif_family.clone(),
            FontFamily::SansSerif => self.sans_serif_family.clone(),
            FontFamily::Cursive => self.cursive_family.clone(),
            FontFamily::Fantasy => self.fantasy_family.clone(),
            FontFamily::Monospace => self.monospace_family.clone(),
        }
    }

    fn query(&self, font_key: &FontKey) -> Option<(FontKey, &FontFaceSelection)> {
        let name = match &font_key.family {
            FontFamily::Name(v) => v,
            _ => return None,
        };

        let candidates = self.font_keys.get(name)?;
        if candidates.is_empty() {
            return None;
        }

        if let Some(index) = find_best_match(candidates.as_slice(), font_key) {
            let result = &candidates[index];

            Some((
                FontKey {
                    family: font_key.family.clone(),
                    stretch: result.stretch,
                    style: result.style,
                    weight: result.weight,
                },
                result,
            ))
        } else {
            None
        }
    }

    fn registered_family(&self, family_name: &str) -> Option<String> {
        let family = self.font_keys.get_key_value(family_name)?.0;
        let face = self.font_keys.get(family)?.first()?;
        Some(face.database_family.clone())
    }

    /// Resolves generic and unavailable named families to the first registered
    /// family when the requested family has no installed face.
    pub fn get_cosmic_attrs(&self, font_key: &FontKey) -> cosmic_text::Attrs<'_> {
        self.get_cosmic_attrs_inner(font_key, false)
    }

    pub(crate) fn get_cosmic_attrs_for_system(&self, font_key: &FontKey) -> cosmic_text::Attrs<'_> {
        self.get_cosmic_attrs_inner(font_key, true)
    }

    fn get_cosmic_attrs_inner(
        &self,
        font_key: &FontKey,
        use_private_selector: bool,
    ) -> cosmic_text::Attrs<'_> {
        let family_name = self.resolve_family_name(&font_key.family);
        let requested = FontKey {
            family: FontFamily::Name(family_name.clone()),
            stretch: font_key.stretch,
            style: font_key.style,
            weight: font_key.weight,
        };

        let selected = self
            .query(&requested)
            .or_else(|| {
                let primary = self.font_keys.keys().next()?;
                let primary_key = FontKey {
                    family: FontFamily::Name(primary.clone()),
                    stretch: font_key.stretch,
                    style: font_key.style,
                    weight: font_key.weight,
                };
                self.query(&primary_key)
            })
            .or_else(|| {
                let primary = self.font_keys.keys().next()?;
                self.font_keys.get(primary)?.first().map(|face| {
                    (
                        FontKey {
                            family: FontFamily::Name(primary.clone()),
                            stretch: face.stretch,
                            style: face.style,
                            weight: face.weight,
                        },
                        face,
                    )
                })
            });

        selected
            .map(|(_, selected_face)| {
                let weight = selected_face.effective_weight(font_key.weight);
                let attrs = selected_face.cosmic_attrs.as_attrs().weight(weight.into());
                if use_private_selector {
                    attrs.family(cosmic_text::Family::Name(&selected_face.selector_family))
                } else {
                    attrs
                }
            })
            .unwrap_or_else(|| {
                log::warn!(
                    "No installed face found for {:?} ({}); using the primary installed family.",
                    font_key.family,
                    family_name
                );

                cosmic_text::Attrs::new()
            })
    }

    pub fn font_families(&self) -> impl Iterator<Item = &Cow<'static, str>> {
        self.font_keys.keys()
    }
}

pub(crate) struct FontsInner {
    pub(crate) font_system: cosmic_text::FontSystem,
    pub(crate) font_selection: FontSelection,
    pub(crate) generation: u64,
    pub(crate) face_count: usize,
    configuration: FontConfiguration,
}

struct FontsState {
    active: FontsInner,
    pending: Option<PendingFonts>,
}

struct PendingFonts {
    activation_epoch: u64,
    candidate: FontsInner,
}

impl FontsInner {
    fn new() -> Self {
        FontConfiguration::default()
            .build()
            .expect("built-in font configuration is valid")
    }
}

impl Fonts {
    fn new_handle() -> FontsHandle {
        FontsHandle {
            inner: Rc::new(RefCell::new(FontsState {
                active: FontsInner::new(),
                pending: None,
            })),
        }
    }

    /// Validates a complete candidate before staging it for this DOM's next
    /// widget-build epoch. The active set remains available to input and paint
    /// until that boundary.
    pub fn install(dom: &Dom, config: FontConfiguration) -> Result<(), FontConfigurationError> {
        let fonts = dom.get_global_or_init(Fonts::new_handle);
        {
            let mut state = fonts.inner.borrow_mut();
            if dom.is_building()
                && state
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.activation_epoch <= dom.build_epoch())
            {
                if let Some(pending) = state.pending.take() {
                    state.active = pending.candidate;
                }
            }
            if state.active.configuration.equivalent(&config) {
                state.pending = None;
                return Ok(());
            }
            if state
                .pending
                .as_ref()
                .is_some_and(|pending| pending.candidate.configuration.equivalent(&config))
            {
                return Ok(());
            }
        }
        let candidate = config.build()?;
        let mut state = fonts.inner.borrow_mut();
        if state
            .active
            .configuration
            .equivalent(&candidate.configuration)
        {
            state.pending = None;
            return Ok(());
        }
        let next_generation = state
            .active
            .generation
            .checked_add(1)
            .expect("font generation exhausted");
        let mut candidate = candidate;
        candidate.generation = next_generation;
        state.pending = Some(PendingFonts {
            activation_epoch: dom
                .build_epoch()
                .checked_add(1)
                .expect("DOM build epoch exhausted"),
            candidate,
        });
        Ok(())
    }

    /// Returns the generation visible to the current widget build, or the
    /// active generation during input, paint, and outside a build.
    pub fn generation(dom: &Dom) -> u64 {
        Self::with_current(dom, |fonts| fonts.generation)
    }

    /// Returns the number of loaded faces in the generation visible to the
    /// current widget build, or the active generation outside a build.
    pub fn face_count(dom: &Dom) -> usize {
        Self::with_current(dom, |fonts| fonts.face_count)
    }

    /// Shapes text against the generation visible to this DOM's current widget
    /// build, or the active generation outside a widget build.
    ///
    /// The returned buffer owns its layout. Its font IDs belong to the visible
    /// generation and must not be compared with IDs from a later generation.
    /// Returns `None` when the visible set has no faces. The first font read in
    /// an eligible widget build activates its staged replacement; input and
    /// paint continue to use the active set.
    pub fn shape_text(
        dom: &Dom,
        text: &str,
        key: &FontKey,
        metrics: cosmic_text::Metrics,
        width: f32,
    ) -> Option<cosmic_text::Buffer> {
        Self::with_current(dom, |fonts| {
            if fonts.face_count == 0 {
                return None;
            }
            let attrs = fonts.font_selection.get_cosmic_attrs_for_system(key);
            let mut buffer = cosmic_text::Buffer::new_empty(metrics);
            buffer.set_size(Some(width), None);
            buffer.set_text(text, &attrs, cosmic_text::Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut fonts.font_system, false);
            Some(buffer)
        })
    }

    pub(crate) fn with_active<T>(dom: &Dom, f: impl FnOnce(&mut FontsInner) -> T) -> T {
        let fonts = dom.get_global_or_init(Fonts::new_handle);
        let mut state = fonts.inner.borrow_mut();
        f(&mut state.active)
    }

    fn with_current<T>(dom: &Dom, f: impl FnOnce(&mut FontsInner) -> T) -> T {
        if dom.is_building() {
            Self::with_build(dom, f)
        } else {
            Self::with_active(dom, f)
        }
    }

    pub(crate) fn with_build<T>(dom: &Dom, f: impl FnOnce(&mut FontsInner) -> T) -> T {
        let fonts = dom.get_global_or_init(Fonts::new_handle);
        let mut state = fonts.inner.borrow_mut();
        if state
            .pending
            .as_ref()
            .is_some_and(|pending| pending.activation_epoch <= dom.build_epoch())
        {
            if let Some(pending) = state.pending.take() {
                state.active = pending.candidate;
            }
        }
        f(&mut state.active)
    }
}

// (copied from `fontdb`)
// https://www.w3.org/TR/2018/REC-css-fonts-3-20180920/#font-style-matching
// Based on https://github.com/servo/font-kit
fn find_best_match(candidates: &[FontFaceSelection], font_key: &FontKey) -> Option<usize> {
    debug_assert!(!candidates.is_empty());

    // Step 4.
    let mut matching_set: Vec<usize> = (0..candidates.len()).collect();

    // Step 4a (`font-stretch`).
    let matches = matching_set
        .iter()
        .any(|&index| candidates[index].stretch == font_key.stretch);
    let matching_stretch = if matches {
        // Exact match.
        font_key.stretch
    } else if font_key.stretch <= FontWidth::Normal {
        // Closest stretch, first checking narrower values and then wider values.
        let stretch = matching_set
            .iter()
            .filter(|&&index| candidates[index].stretch < font_key.stretch)
            .min_by_key(|&&index| {
                font_key.stretch.to_number() - candidates[index].stretch.to_number()
            });

        match stretch {
            Some(&matching_index) => candidates[matching_index].stretch,
            None => {
                let matching_index = *matching_set.iter().min_by_key(|&&index| {
                    candidates[index].stretch.to_number() - font_key.stretch.to_number()
                })?;

                candidates[matching_index].stretch
            }
        }
    } else {
        // Closest stretch, first checking wider values and then narrower values.
        let stretch = matching_set
            .iter()
            .filter(|&&index| candidates[index].stretch > font_key.stretch)
            .min_by_key(|&&index| {
                candidates[index].stretch.to_number() - font_key.stretch.to_number()
            });

        match stretch {
            Some(&matching_index) => candidates[matching_index].stretch,
            None => {
                let matching_index = *matching_set.iter().min_by_key(|&&index| {
                    font_key.stretch.to_number() - candidates[index].stretch.to_number()
                })?;

                candidates[matching_index].stretch
            }
        }
    };
    matching_set.retain(|&index| candidates[index].stretch == matching_stretch);

    // Step 4b (`font-style`).
    let style_preference = match font_key.style {
        FontStyle::Italic => [FontStyle::Italic, FontStyle::Oblique, FontStyle::Normal],
        FontStyle::Oblique => [FontStyle::Oblique, FontStyle::Italic, FontStyle::Normal],
        FontStyle::Normal => [FontStyle::Normal, FontStyle::Oblique, FontStyle::Italic],
    };
    let matching_style = *style_preference.iter().find(|&query_style| {
        matching_set
            .iter()
            .any(|&index| candidates[index].style == *query_style)
    })?;

    matching_set.retain(|&index| candidates[index].style == matching_style);

    // Step 4c (`font-weight`).
    //
    // The spec doesn't say what to do if the weight is between 400 and 500 exclusive, so we
    // just use 450 as the cutoff.
    let weight = font_key.weight.0;

    let matching_weight = if matching_set
        .iter()
        .any(|&index| candidates[index].weight.0 == weight)
    {
        FontWeight(weight)
    } else if (400..450).contains(&weight)
        && matching_set
            .iter()
            .any(|&index| candidates[index].weight.0 == 500)
    {
        // Check 500 first.
        FontWeight::MEDIUM
    } else if (450..=500).contains(&weight)
        && matching_set
            .iter()
            .any(|&index| candidates[index].weight.0 == 400)
    {
        // Check 400 first.
        FontWeight::NORMAL
    } else if weight <= 500 {
        // Closest weight, first checking thinner values and then fatter ones.
        let idx = matching_set
            .iter()
            .filter(|&&index| candidates[index].weight.0 <= weight)
            .min_by_key(|&&index| weight - candidates[index].weight.0);

        match idx {
            Some(&matching_index) => candidates[matching_index].weight,
            None => {
                let matching_index = *matching_set
                    .iter()
                    .min_by_key(|&&index| candidates[index].weight.0 - weight)?;
                candidates[matching_index].weight
            }
        }
    } else {
        // Closest weight, first checking fatter values and then thinner ones.
        let idx = matching_set
            .iter()
            .filter(|&&index| candidates[index].weight.0 >= weight)
            .min_by_key(|&&index| candidates[index].weight.0 - weight);

        match idx {
            Some(&matching_index) => candidates[matching_index].weight,
            None => {
                let matching_index = *matching_set
                    .iter()
                    .min_by_key(|&&index| weight - candidates[index].weight.0)?;
                candidates[matching_index].weight
            }
        }
    };
    matching_set.retain(|&index| candidates[index].weight == matching_weight);

    // Ignore step 4d (`font-size`).

    // Return the result.
    matching_set.into_iter().next()
}

fn clear_family(database: &mut cosmic_text::fontdb::Database) {
    database.set_serif_family("");
    database.set_sans_serif_family("");
    database.set_cursive_family("");
    database.set_fantasy_family("");
    database.set_monospace_family("");
}

fn add_face_selectors(
    database: &mut cosmic_text::fontdb::Database,
    faces: &[cosmic_text::fontdb::FaceInfo],
    mut attributes: HashMap<cosmic_text::fontdb::ID, FontAttributes>,
) -> (
    Vec<cosmic_text::fontdb::FaceInfo>,
    HashMap<cosmic_text::fontdb::ID, String>,
    HashMap<cosmic_text::fontdb::ID, FontAttributes>,
) {
    let mut families = database
        .faces()
        .flat_map(|face| face.families.iter().map(|(family, _)| family.clone()))
        .collect::<HashSet<_>>();
    let mut selectors = HashMap::new();
    let mut selected_faces = Vec::new();
    let mut selected_attributes = HashMap::new();
    let mut next = 0usize;
    for face in faces {
        let Some((_, language)) = face.families.first() else {
            continue;
        };
        let selector = loop {
            let candidate = format!("\u{e000}yakui-face-{next}");
            next += 1;
            if families.insert(candidate.clone()) {
                break candidate;
            }
        };
        let mut private_face = face.clone();
        private_face.id = cosmic_text::fontdb::ID::dummy();
        private_face.families.push((selector.clone(), *language));
        let face_attributes = attributes.remove(&face.id);
        database.remove_face(face.id);
        let id = database.push_face_info(private_face);
        let selected = database
            .face(id)
            .expect("the pushed font face remains in the database")
            .clone();
        if let Some(face_attributes) = face_attributes {
            selected_attributes.insert(id, face_attributes);
        }
        selectors.insert(id, selector);
        selected_faces.push(selected);
    }
    (selected_faces, selectors, selected_attributes)
}

fn validate_explicit_faces(
    database: &cosmic_text::fontdb::Database,
) -> Result<(), FontConfigurationError> {
    let faces = database.faces().collect::<Vec<_>>();
    for (index, left) in faces.iter().enumerate() {
        for right in faces.iter().skip(index + 1) {
            if same_fontdb_match(left, right) {
                let name = left
                    .families
                    .first()
                    .map_or_else(|| "<unnamed>".to_owned(), |family| family.0.clone());
                return Err(FontConfigurationError::AmbiguousFace(name));
            }
        }
    }
    Ok(())
}

fn load_system_font_snapshots(
    database: &mut cosmic_text::fontdb::Database,
    explicit_database: &cosmic_text::fontdb::Database,
) {
    let mut system_database = cosmic_text::fontdb::Database::new();
    system_database.load_system_fonts();

    let mut seen: HashMap<u64, Vec<Arc<[u8]>>> = HashMap::new();
    for face in system_database.faces() {
        let Some(snapshot) = system_database
            .with_face_data(face.id, |data, _face_index| {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                data.hash(&mut hasher);
                let hash = hasher.finish();
                let candidates = seen.entry(hash).or_default();
                if candidates
                    .iter()
                    .any(|candidate| candidate.as_ref() == data)
                {
                    return None;
                }
                let snapshot: Arc<[u8]> = Arc::from(data);
                candidates.push(snapshot.clone());
                Some(snapshot)
            })
            .flatten()
        else {
            continue;
        };

        let bytes = Arc::new(snapshot.to_vec());
        let source: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes;
        database.load_font_source(cosmic_text::fontdb::Source::Binary(source));
    }

    let explicit_faces = explicit_database.faces().collect::<Vec<_>>();
    let mut retained = Vec::new();
    let mut remove_ids = Vec::new();
    for face in database.faces() {
        let shadowed_by_explicit = explicit_faces
            .iter()
            .any(|explicit| same_fontdb_match(face, explicit));
        if shadowed_by_explicit || retained.iter().any(|kept| same_fontdb_match(kept, face)) {
            remove_ids.push(face.id);
        } else {
            retained.push(face.clone());
        }
    }
    // fontdb stores faces in a slot map, so removing one does not renumber the
    // other IDs retained by the database.
    for id in remove_ids {
        database.remove_face(id);
    }
}

fn same_fontdb_match(
    left: &cosmic_text::fontdb::FaceInfo,
    right: &cosmic_text::fontdb::FaceInfo,
) -> bool {
    left.style == right.style
        && left.stretch == right.stretch
        && left.weight == right.weight
        && left.families.iter().any(|left_family| {
            right
                .families
                .iter()
                .any(|right_family| left_family.0 == right_family.0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::style::TextStyle;
    use crate::widgets::RenderText;
    use yakui_core::geometry::{Constraints, Vec2};
    use yakui_core::paint::Pipeline;
    use yakui_core::widget::{LayoutContext, Widget};
    use yakui_core::{ManagedTextureId, TextureId, Yakui};

    type DrawSnapshot = (ManagedTextureId, Vec<u8>, Vec<[f32; 8]>);

    #[test]
    fn synthetic_weight_uses_only_an_in_range_variable_axis() {
        let static_face = FontFaceSelection {
            weight: FontWeight::NORMAL,
            stretch: FontWidth::Normal,
            style: FontStyle::Normal,
            variable_weight: None,
            database_family: "Test".to_owned(),
            selector_family: "Test".to_owned(),
            cosmic_attrs: cosmic_text::AttrsOwned::new(&cosmic_text::Attrs::new()),
        };
        assert_eq!(
            static_face.effective_weight(FontWeight::BOLD),
            FontWeight::NORMAL
        );

        let variable_face = FontFaceSelection {
            weight: FontWeight::NORMAL,
            stretch: FontWidth::Normal,
            style: FontStyle::Normal,
            variable_weight: Some(VariableWeightRange {
                min: 100.0,
                max: 900.0,
            }),
            database_family: "Test".to_owned(),
            selector_family: "Test".to_owned(),
            cosmic_attrs: cosmic_text::AttrsOwned::new(&cosmic_text::Attrs::new()),
        };
        assert_eq!(
            variable_face.effective_weight(FontWeight::THIN),
            FontWeight::THIN
        );
        assert_eq!(
            variable_face.effective_weight(FontWeight::BLACK),
            FontWeight::BLACK
        );
        assert_eq!(
            variable_face.effective_weight(FontWeight(901)),
            FontWeight::NORMAL
        );
    }

    #[test]
    fn duplicate_style_replaces_attrs_and_weight_metadata_together() {
        let face = |family: &'static str, variable_weight| FontFaceSelection {
            stretch: FontWidth::Normal,
            style: FontStyle::Normal,
            weight: FontWeight::NORMAL,
            variable_weight,
            database_family: family.to_owned(),
            selector_family: family.to_owned(),
            cosmic_attrs: cosmic_text::AttrsOwned::new(
                &cosmic_text::Attrs::new().family(cosmic_text::Family::Name(family)),
            ),
        };
        let mut selection = FontSelection::new();
        selection.insert_face(
            "Shared UI".into(),
            face(
                "Inter Variable",
                Some(VariableWeightRange {
                    min: 100.0,
                    max: 900.0,
                }),
            ),
        );
        selection.insert_face("Shared UI".into(), face("Roboto", None));

        let faces = selection.font_keys.get("Shared UI").unwrap();
        assert_eq!(faces.len(), 1);
        assert!(faces[0].variable_weight.is_none());

        let attrs = selection.get_cosmic_attrs(&FontKey {
            family: FontFamily::Name("Shared UI".into()),
            weight: FontWeight::BOLD,
            ..Default::default()
        });
        assert!(matches!(attrs.family, cosmic_text::Family::Name("Roboto")));
        assert_eq!(attrs.weight, cosmic_text::Weight::NORMAL);
    }

    #[derive(Debug)]
    struct InstallInLayout(FontConfiguration);

    impl Widget for InstallInLayout {
        type Props<'a> = FontConfiguration;
        type Response = ();

        fn new() -> Self {
            Self(FontConfiguration::new("en-US"))
        }

        fn update(&mut self, props: Self::Props<'_>) -> Self::Response {
            self.0 = props;
        }

        fn layout(&self, ctx: LayoutContext<'_>, _constraints: Constraints) -> Vec2 {
            Fonts::install(ctx.dom, self.0.clone()).unwrap();
            Vec2::ZERO
        }
    }

    fn hack_configuration() -> FontConfiguration {
        static HACK: &[u8] = include_bytes!("../../bootstrap/assets/Hack-Regular.ttf");
        let mut config = FontConfiguration::new("en-US");
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(HACK.to_vec())),
                FontAttributes::default(),
            )
            .unwrap()
            .alias_sans_serif("Hack");
        config
    }

    fn arabic_configuration() -> FontConfiguration {
        static ARABIC: &[u8] =
            include_bytes!("../assets/test-fonts/SE564ArabicFixture-Regular.ttf");
        let mut config = FontConfiguration::default();
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(ARABIC.to_vec())),
                FontAttributes::default(),
            )
            .unwrap();
        let mut fallback = FontFallback::default();
        fallback.for_script(unicode_script::Script::Arabic, ["SE564 Arabic Fixture"]);
        config.fallback(fallback);
        config
    }

    fn frame(ui: &mut Yakui, text: &str) -> Vec<DrawSnapshot> {
        frame_with_style(ui, text, &TextStyle::label()).1
    }

    fn frame_with_style(
        ui: &mut Yakui,
        text: &str,
        style: &TextStyle,
    ) -> (yakui_core::paint::PaintResult, Vec<DrawSnapshot>) {
        ui.set_paint_limit(yakui_core::paint::PaintLimits {
            max_texture_size_1d: 256,
            max_texture_size_2d: 256,
            max_texture_size_3d: 256,
        });
        ui.start();
        crate::column(|| {
            RenderText::new().show(text, style);
        });
        ui.finish();
        let result = ui.paint().result();
        (result, frame_snapshot(ui))
    }

    fn textbox_frame(
        ui: &mut Yakui,
        text: &str,
        style: &TextStyle,
    ) -> (yakui_core::paint::PaintResult, Vec<DrawSnapshot>) {
        ui.set_paint_limit(yakui_core::paint::PaintLimits {
            max_texture_size_1d: 256,
            max_texture_size_2d: 256,
            max_texture_size_3d: 256,
        });
        ui.start();
        crate::column(|| {
            crate::widgets::TextBox::new()
                .style(style.clone())
                .show(text);
        });
        ui.finish();
        let result = ui.paint().result();
        (result, frame_snapshot(ui))
    }

    fn paired_frame(ui: &mut Yakui, text: &str) -> Vec<DrawSnapshot> {
        ui.set_paint_limit(yakui_core::paint::PaintLimits {
            max_texture_size_1d: 256,
            max_texture_size_2d: 256,
            max_texture_size_3d: 256,
        });
        let style = TextStyle::label();
        ui.start();
        crate::column(|| {
            RenderText::new().show(text, &style);
            crate::widgets::TextBox::new()
                .style(style.clone())
                .show(text);
        });
        ui.finish();
        ui.paint();
        frame_snapshot(ui)
    }

    #[test]
    fn installation_is_atomic_staged_and_reuses_equivalent_generation() {
        let mut ui = Yakui::new();
        let first = frame(&mut ui, "AV");
        let old_font_id = Fonts::with_active(ui.dom(), |fonts| {
            fonts.font_system.db().faces().next().unwrap().id
        });
        let config = hack_configuration();

        ui.start();
        Fonts::install(ui.dom(), config.clone()).unwrap();
        crate::column(|| {
            RenderText::new().show("AV", &TextStyle::label());
        });
        ui.finish();
        let old_generation_frame = {
            ui.paint();
            frame_snapshot(&ui)
        };
        assert_eq!(Fonts::generation(ui.dom()), 0);
        assert_eq!(first, old_generation_frame);

        let second = frame(&mut ui, "AV");
        assert_eq!(Fonts::generation(ui.dom()), 1);
        let new_font_id = Fonts::with_active(ui.dom(), |fonts| {
            fonts.font_system.db().faces().next().unwrap().id
        });
        assert_eq!(
            old_font_id, new_font_id,
            "replacement reuses the database ID"
        );
        assert_ne!(first, second, "unchanged text reshapes with the new face");

        Fonts::install(ui.dom(), config.clone()).unwrap();
        let stable = frame(&mut ui, "AV");
        assert_eq!(Fonts::generation(ui.dom()), 1);
        assert_eq!(second, stable, "an equivalent declaration does not rebuild");

        let mut invalid = config;
        invalid.alias_sans_serif("Absent Family");
        assert!(matches!(
            Fonts::install(ui.dom(), invalid),
            Err(FontConfigurationError::MissingFamily(_))
        ));
        assert_eq!(Fonts::generation(ui.dom()), 1);
        assert_eq!(frame(&mut ui, "AV"), stable);

        // A request to return to the active set cancels an uncommitted B.
        Fonts::install(ui.dom(), FontConfiguration::default()).unwrap();
        Fonts::install(ui.dom(), hack_configuration()).unwrap();
        let reverted = frame(&mut ui, "AV");
        assert_eq!(Fonts::generation(ui.dom()), 1);
        assert_eq!(reverted, stable);

        Fonts::install(ui.dom(), FontConfiguration::new("en-US")).unwrap();
        assert!(frame(&mut ui, "AV").is_empty());
        assert_eq!(Fonts::generation(ui.dom()), 2);
    }

    #[test]
    fn public_shaping_uses_only_the_active_set() {
        let mut ui = Yakui::new();
        let style = TextStyle::label();
        let shape = |ui: &Yakui| {
            Fonts::shape_text(
                ui.dom(),
                "office",
                &style.font,
                style.to_metrics(1.0),
                300.0,
            )
        };

        let first = shape(&ui).expect("default configuration has a face");
        assert!(first.layout_runs().any(|run| !run.glyphs.is_empty()));
        let generation = Fonts::generation(ui.dom());

        Fonts::install(ui.dom(), FontConfiguration::new("en-US")).unwrap();
        assert_eq!(Fonts::generation(ui.dom()), generation);
        assert!(
            shape(&ui).is_some(),
            "shaping does not activate staged fonts"
        );

        frame(&mut ui, "office");
        assert_eq!(Fonts::generation(ui.dom()), generation + 1);
        assert!(shape(&ui).is_none(), "the active empty set cannot shape");
    }

    #[test]
    fn public_reads_and_retained_widgets_share_the_generation_at_build_start() {
        let style = TextStyle::label();
        let mut ui = Yakui::new();
        paired_frame(&mut ui, "AV");
        let old_frame = frame_snapshot(&ui);
        let old_generation = Fonts::generation(ui.dom());

        Fonts::install(ui.dom(), hack_configuration()).unwrap();
        ui.paint();
        assert_eq!(frame_snapshot(&ui), old_frame, "paint retains generation A");
        assert_eq!(Fonts::generation(ui.dom()), old_generation);
        ui.handle_event(yakui_core::event::Event::CursorMoved(Some(Vec2::ZERO)));
        assert_eq!(Fonts::generation(ui.dom()), old_generation);

        ui.start();
        assert_eq!(Fonts::generation(ui.dom()), old_generation + 1);
        assert_eq!(Fonts::face_count(ui.dom()), 1);
        let measured =
            Fonts::shape_text(ui.dom(), "AV", &style.font, style.to_metrics(1.0), 300.0).unwrap();
        let repeated =
            Fonts::shape_text(ui.dom(), "AV", &style.font, style.to_metrics(1.0), 300.0).unwrap();
        let measured_advances = advances(&measured);
        assert_eq!(measured_advances, advances(&repeated));
        crate::column(|| {
            RenderText::new().show("AV", &style);
            crate::widgets::TextBox::new()
                .style(style.clone())
                .show("AV");
        });
        ui.finish();
        ui.paint();
        let actual_frame = frame_snapshot(&ui);

        let mut reference = Yakui::new();
        reference.set_paint_limit(yakui_core::paint::PaintLimits {
            max_texture_size_1d: 256,
            max_texture_size_2d: 256,
            max_texture_size_3d: 256,
        });
        Fonts::install(reference.dom(), hack_configuration()).unwrap();
        reference.start();
        let reference_shape = Fonts::shape_text(
            reference.dom(),
            "AV",
            &style.font,
            style.to_metrics(1.0),
            300.0,
        )
        .unwrap();
        let reference_advances = advances(&reference_shape);
        crate::column(|| {
            RenderText::new().show("AV", &style);
            crate::widgets::TextBox::new()
                .style(style.clone())
                .show("AV");
        });
        reference.finish();
        reference.paint();

        assert_eq!(measured_advances, reference_advances);
        assert_eq!(
            draw_positions(&actual_frame),
            draw_positions(&frame_snapshot(&reference)),
            "retained label and editor geometry matches a fresh B context"
        );
        assert_eq!(Fonts::generation(ui.dom()), old_generation + 1);
    }

    #[test]
    fn ambiguous_explicit_real_faces_reject_the_candidate_atomically() {
        static ARABIC: &[u8] =
            include_bytes!("../assets/test-fonts/SE564ArabicFixture-Regular.ttf");
        let mut wider = ARABIC.to_vec();
        widen_font_advances(&mut wider, 180);
        assert_ne!(
            isolated_fixture_advances(ARABIC, "Fixture One"),
            isolated_fixture_advances(&wider, "Fixture Two"),
            "the two same-name fixture sources have distinguishable metrics"
        );

        let mut ui = Yakui::new();
        let old = frame(&mut ui, "AV");
        let old_generation = Fonts::generation(ui.dom());
        for (first_alias, second_alias) in [("Fixture One", "Fixture Two"), ("Shared", "Shared")] {
            let mut config = FontConfiguration::new("en-US");
            config
                .add_font_source(
                    cosmic_text::fontdb::Source::Binary(Arc::new(ARABIC.to_vec())),
                    FontAttributes {
                        family_name: Some(first_alias.into()),
                        ..Default::default()
                    },
                )
                .unwrap()
                .add_font_source(
                    cosmic_text::fontdb::Source::Binary(Arc::new(wider.clone())),
                    FontAttributes {
                        family_name: Some(second_alias.into()),
                        ..Default::default()
                    },
                )
                .unwrap();

            assert!(matches!(
                Fonts::install(ui.dom(), config),
                Err(FontConfigurationError::AmbiguousFace(_))
            ));
            assert_eq!(Fonts::generation(ui.dom()), old_generation);
            assert_eq!(frame(&mut ui, "AV"), old);
        }
    }

    #[test]
    fn face_selector_preserves_variable_weight_with_a_static_neighbor() {
        static ROBOTO: &[u8] = include_bytes!("../assets/Roboto-Regular.ttf");
        let mut static_bold = ROBOTO.to_vec();
        set_font_weight(&mut static_bold, 700);
        widen_font_advances(&mut static_bold, 120);

        let mut config = FontConfiguration::new("en-US");
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(ROBOTO.to_vec())),
                FontAttributes {
                    family_name: Some("Variable Alias".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(static_bold)),
                FontAttributes {
                    family_name: Some("Static Bold Alias".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let mut fonts = config.build().unwrap();
        fonts
            .font_selection
            .font_keys
            .get_mut("Variable Alias")
            .unwrap()[0]
            .variable_weight = Some(VariableWeightRange {
            min: 100.0,
            max: 900.0,
        });

        let key = FontKey {
            family: FontFamily::Name("Variable Alias".into()),
            weight: FontWeight::BOLD,
            ..Default::default()
        };
        let attrs = fonts.font_selection.get_cosmic_attrs_for_system(&key);
        assert_eq!(attrs.weight, cosmic_text::Weight::BOLD);
        let mut buffer = cosmic_text::Buffer::new_empty(cosmic_text::Metrics::new(16.0, 20.0));
        buffer.set_size(None, None);
        buffer.set_text("AV", &attrs, cosmic_text::Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts.font_system, false);

        let weights = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| {
                fonts
                    .font_system
                    .db()
                    .face(glyph.font_id)
                    .expect("shaped glyph has a registered face")
                    .weight
            })
            .collect::<Vec<_>>();
        assert!(!weights.is_empty());
        assert!(weights
            .iter()
            .all(|weight| *weight == cosmic_text::fontdb::Weight::NORMAL));
    }

    fn advances(buffer: &cosmic_text::Buffer) -> Vec<f32> {
        buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.w))
            .collect()
    }

    fn draw_positions(snapshot: &[DrawSnapshot]) -> Vec<Vec<[f32; 2]>> {
        snapshot
            .iter()
            .map(|(_, _, vertices)| {
                vertices
                    .iter()
                    .map(|vertex| [vertex[0], vertex[1]])
                    .collect()
            })
            .collect()
    }

    fn widen_font_advances(font: &mut [u8], delta: u16) {
        let table_count = u16::from_be_bytes([font[4], font[5]]) as usize;
        let mut hhea = None;
        let mut hmtx = None;
        for index in 0..table_count {
            let offset = 12 + index * 16;
            let tag = &font[offset..offset + 4];
            let table_offset =
                u32::from_be_bytes(font[offset + 8..offset + 12].try_into().unwrap()) as usize;
            if tag == b"hhea" {
                hhea = Some(table_offset);
            } else if tag == b"hmtx" {
                hmtx = Some(table_offset);
            }
        }
        let hhea = hhea.expect("fixture has hhea table");
        let hmtx = hmtx.expect("fixture has hmtx table");
        let metrics = u16::from_be_bytes([font[hhea + 34], font[hhea + 35]]) as usize;
        for index in 0..metrics {
            let offset = hmtx + index * 4;
            let advance = u16::from_be_bytes([font[offset], font[offset + 1]]);
            font[offset..offset + 2].copy_from_slice(&advance.saturating_add(delta).to_be_bytes());
        }
    }

    fn set_font_weight(font: &mut [u8], weight: u16) {
        let table_count = u16::from_be_bytes([font[4], font[5]]) as usize;
        for index in 0..table_count {
            let offset = 12 + index * 16;
            if &font[offset..offset + 4] == b"OS/2" {
                let table_offset =
                    u32::from_be_bytes(font[offset + 8..offset + 12].try_into().unwrap()) as usize;
                font[table_offset + 4..table_offset + 6].copy_from_slice(&weight.to_be_bytes());
                return;
            }
        }
        panic!("fixture has OS/2 table");
    }

    fn isolated_fixture_advances(bytes: &[u8], alias: &'static str) -> Vec<f32> {
        let mut config = FontConfiguration::new("en-US");
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(bytes.to_vec())),
                FontAttributes {
                    family_name: Some(alias.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let mut fonts = config.build().unwrap();
        let key = FontKey {
            family: FontFamily::Name(alias.into()),
            ..Default::default()
        };
        let attrs = fonts.font_selection.get_cosmic_attrs_for_system(&key);
        let mut buffer = cosmic_text::Buffer::new_empty(cosmic_text::Metrics::new(16.0, 20.0));
        buffer.set_size(None, None);
        buffer.set_text("AV", &attrs, cosmic_text::Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts.font_system, false);
        advances(&buffer)
    }

    #[test]
    fn primary_family_survives_forbidden_fallback_and_unknown_family_requests() {
        static ROBOTO: &[u8] = include_bytes!("../assets/Roboto-Regular.ttf");
        let mut config = FontConfiguration::new("en-US");
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(ROBOTO.to_vec())),
                FontAttributes::default(),
            )
            .unwrap();
        let mut fallback = FontFallback::default();
        fallback.forbidden(["Roboto"]);
        config.fallback(fallback);

        let mut ui = Yakui::new();
        Fonts::install(ui.dom(), config).unwrap();
        let sans_style = TextStyle::label();
        assert!(Fonts::shape_text(
            ui.dom(),
            "café",
            &sans_style.font,
            sans_style.to_metrics(1.0),
            300.0,
        )
        .is_some());

        let (render_result, sans_render) = frame_with_style(&mut ui, "café", &sans_style);
        assert!(!render_result.text_refused());
        assert!(!sans_render.is_empty());
        let generation = Fonts::generation(ui.dom());

        let mut bold_style = sans_style.clone();
        bold_style.font.weight = FontWeight::BOLD;
        let (bold_result, bold_render) = frame_with_style(&mut ui, "café", &bold_style);
        assert!(!bold_result.text_refused());
        assert_eq!(
            bold_render, sans_render,
            "static primary retains its face weight"
        );

        let mut unknown_style = sans_style.clone();
        unknown_style.font.family = FontFamily::Name("Unavailable Test Family".into());
        let (unknown_result, unknown_render) = frame_with_style(&mut ui, "café", &unknown_style);
        assert!(!unknown_result.text_refused());
        assert_eq!(unknown_render, sans_render);
        assert_eq!(Fonts::generation(ui.dom()), generation);

        let (missing_result, missing_draws) =
            frame_with_style(&mut ui, "\u{10ffff}", &unknown_style);
        assert!(missing_result.text_refused());
        assert!(missing_draws.is_empty());

        let (textbox_result, sans_textbox) = textbox_frame(&mut ui, "café", &sans_style);
        assert!(!textbox_result.text_refused());
        assert!(!sans_textbox.is_empty());
        let (bold_textbox_result, bold_textbox) = textbox_frame(&mut ui, "café", &bold_style);
        assert!(!bold_textbox_result.text_refused());
        assert_eq!(bold_textbox, sans_textbox);
        let (unknown_textbox_result, unknown_textbox) =
            textbox_frame(&mut ui, "café", &unknown_style);
        assert!(!unknown_textbox_result.text_refused());
        assert_eq!(unknown_textbox, sans_textbox);

        let attrs = Fonts::shape_text(
            ui.dom(),
            "café",
            &unknown_style.font,
            unknown_style.to_metrics(1.0),
            300.0,
        )
        .expect("an unknown family resolves to the registered primary");
        let glyphs = attrs
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.glyph_id))
            .collect::<Vec<_>>();
        let sans_glyphs = Fonts::shape_text(
            ui.dom(),
            "café",
            &sans_style.font,
            sans_style.to_metrics(1.0),
            300.0,
        )
        .unwrap()
        .layout_runs()
        .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.glyph_id))
        .collect::<Vec<_>>();
        assert_eq!(glyphs, sans_glyphs);

        let (recovered_result, recovered) = frame_with_style(&mut ui, "café", &sans_style);
        assert!(!recovered_result.text_refused());
        assert!(!recovered.is_empty());
        assert_eq!(Fonts::generation(ui.dom()), generation);
    }

    #[test]
    fn all_generic_and_synthetic_style_requests_resolve_to_installed_faces() {
        let mut ui = Yakui::new();
        static ROBOTO: &[u8] = include_bytes!("../assets/Roboto-Regular.ttf");
        let mut config = FontConfiguration::new("en-US");
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(ROBOTO.to_vec())),
                FontAttributes::default(),
            )
            .unwrap();
        Fonts::install(ui.dom(), config).unwrap();
        let generics = [
            FontFamily::Serif,
            FontFamily::SansSerif,
            FontFamily::Cursive,
            FontFamily::Fantasy,
            FontFamily::Monospace,
        ];
        for family in generics {
            let style = TextStyle::label().font(FontKey {
                family,
                stretch: FontWidth::Condensed,
                style: FontStyle::Italic,
                weight: FontWeight::BLACK,
            });
            let (result, draws) = frame_with_style(&mut ui, "A", &style);
            assert!(!result.text_refused());
            assert!(!draws.is_empty());
        }
    }

    #[test]
    fn fresh_textbox_is_safe_with_empty_fonts_and_recovers_after_install() {
        let mut ui = Yakui::new();
        Fonts::install(ui.dom(), FontConfiguration::new("en-US")).unwrap();

        let style = TextStyle::label();
        let (empty_result, empty_draws) = textbox_frame(&mut ui, "saved", &style);
        assert!(empty_result.text_refused());
        assert!(empty_draws.is_empty());
        assert_eq!(Fonts::face_count(ui.dom()), 0);

        static ROBOTO: &[u8] = include_bytes!("../assets/Roboto-Regular.ttf");
        let mut config = FontConfiguration::new("en-US");
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(ROBOTO.to_vec())),
                FontAttributes::default(),
            )
            .unwrap();
        Fonts::install(ui.dom(), config).unwrap();

        let (recovered_result, recovered_draws) = textbox_frame(&mut ui, "saved", &style);
        assert!(!recovered_result.text_refused());
        assert!(!recovered_draws.is_empty());
        assert_eq!(Fonts::face_count(ui.dom()), 1);
    }

    #[test]
    fn family_override_selects_the_actual_database_family() {
        static ROBOTO: &[u8] = include_bytes!("../assets/Roboto-Regular.ttf");
        static HACK: &[u8] = include_bytes!("../../bootstrap/assets/Hack-Regular.ttf");
        let mut config = FontConfiguration::new("en-US");
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(ROBOTO.to_vec())),
                FontAttributes {
                    family_name: Some("Shared UI".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        config
            .add_font_source(
                cosmic_text::fontdb::Source::Binary(Arc::new(HACK.to_vec())),
                FontAttributes {
                    family_name: Some("Shared UI".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .alias_sans_serif("Shared UI");

        let mut fonts = config.build().unwrap();
        let key = FontKey {
            family: FontFamily::SansSerif,
            ..Default::default()
        };
        let attrs = fonts.font_selection.get_cosmic_attrs(&key);
        assert!(matches!(attrs.family, cosmic_text::Family::Name("Hack")));
        let shaping_attrs = fonts.font_selection.get_cosmic_attrs_for_system(&key);

        let mut buffer = cosmic_text::Buffer::new_empty(cosmic_text::Metrics::new(16.0, 20.0));
        buffer.set_size(None, None);
        buffer.set_text(
            "AWM 80",
            &shaping_attrs,
            cosmic_text::Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut fonts.font_system, false);
        let selected = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| {
                fonts
                    .font_system
                    .db()
                    .face(glyph.font_id)
                    .and_then(|face| face.families.first())
                    .map(|family| family.0.as_str())
                    .expect("shaped glyph has a registered face")
            })
            .collect::<Vec<_>>();
        assert!(selected.iter().all(|family| *family == "Hack"));

        let mut reference = hack_configuration().build().unwrap();
        let reference_attrs = reference
            .font_selection
            .get_cosmic_attrs_for_system(&FontKey {
                family: FontFamily::SansSerif,
                ..Default::default()
            });
        let mut reference_buffer =
            cosmic_text::Buffer::new_empty(cosmic_text::Metrics::new(16.0, 20.0));
        reference_buffer.set_size(None, None);
        reference_buffer.set_text(
            "AWM 80",
            &reference_attrs,
            cosmic_text::Shaping::Advanced,
            None,
        );
        reference_buffer.shape_until_scroll(&mut reference.font_system, false);
        assert_eq!(advances(&buffer), advances(&reference_buffer));
    }

    #[test]
    fn cosmic_fallback_shapes_arabic_and_bidi_from_the_declared_face() {
        let mut fonts = arabic_configuration().build().unwrap();
        let style = TextStyle::label();
        let attrs = fonts
            .font_selection
            .get_cosmic_attrs_for_system(&style.font);
        let mut buffer = cosmic_text::Buffer::new_empty(style.to_metrics(1.0));
        buffer.set_size(None, None);
        let text = "AB السَّلَامُ 12";
        buffer.set_text(text, &attrs, cosmic_text::Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts.font_system, false);

        let glyphs = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .collect::<Vec<_>>();
        assert!(!glyphs.is_empty());
        let arabic_start = "AB ".len();
        let arabic_end = arabic_start + "السَّلَامُ".len();
        let arabic = glyphs
            .iter()
            .copied()
            .filter(|glyph| (arabic_start..arabic_end).contains(&glyph.start))
            .collect::<Vec<_>>();
        assert!(!arabic.is_empty(), "the Arabic sequence shapes to clusters");
        assert!(arabic.iter().all(|glyph| {
            glyph.level.is_rtl()
                && fonts
                    .font_system
                    .db()
                    .face(glyph.font_id)
                    .is_some_and(|face| {
                        face.families
                            .iter()
                            .any(|(name, _)| name == "SE564 Arabic Fixture")
                    })
        }));

        let draws = {
            let mut ui = Yakui::new();
            Fonts::install(ui.dom(), arabic_configuration()).unwrap();
            frame(&mut ui, "AB السَّلَامُ 12")
        };
        assert!(!draws.is_empty(), "fallback glyphs paint through the atlas");
    }

    #[test]
    fn layout_install_commits_an_eligible_set_before_staging_the_next() {
        let mut ui = Yakui::new();
        Fonts::install(ui.dom(), hack_configuration()).unwrap();

        ui.set_paint_limit(yakui_core::paint::PaintLimits {
            max_texture_size_1d: 256,
            max_texture_size_2d: 256,
            max_texture_size_3d: 256,
        });
        ui.start();
        crate::column(|| {
            crate::util::widget::<InstallInLayout>(FontConfiguration::new("en-US"));
            RenderText::new().show("AV", &TextStyle::label());
        });
        ui.finish();
        let result = ui.paint().result();
        assert!(
            !result.text_refused(),
            "eligible Hack remains active this frame"
        );
        assert!(!frame_snapshot(&ui).is_empty());
        assert_eq!(Fonts::generation(ui.dom()), 1);

        let next = frame(&mut ui, "AV");
        assert!(
            next.is_empty(),
            "the empty configuration activates next build"
        );
        assert_eq!(Fonts::generation(ui.dom()), 2);
    }

    fn frame_snapshot(ui: &Yakui) -> Vec<DrawSnapshot> {
        ui.paint_dom()
            .layers()
            .iter()
            .flat_map(|layer| &layer.calls)
            .filter(|call| call.pipeline == Pipeline::Text)
            .map(|call| {
                let texture = match call.texture {
                    Some(TextureId::Managed(texture)) => texture,
                    _ => panic!("text draws use managed atlas textures"),
                };
                (
                    texture,
                    ui.paint_dom()
                        .textures()
                        .get(texture)
                        .unwrap()
                        .data()
                        .to_vec(),
                    call.vertices
                        .iter()
                        .map(|vertex| {
                            [
                                vertex.position.x,
                                vertex.position.y,
                                vertex.texcoord.x,
                                vertex.texcoord.y,
                                vertex.color.x,
                                vertex.color.y,
                                vertex.color.z,
                                vertex.color.w,
                            ]
                        })
                        .collect(),
                )
            })
            .collect()
    }
}
