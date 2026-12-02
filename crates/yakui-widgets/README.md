`yakui_widgets` contains the built-in widgets and related helpers for [yakui](https://github.com/SecondHalfGames/yakui), a declarative UI library for games.

Most of this crate is also re-exported from the [`yakui`](https://docs.rs/yakui) crate.

You might also be interested in:
* [`yakui`](https://docs.rs/yakui)
* [`yakui_core`]
* [`yakui_app`](https://docs.rs/yakui-app)
## Font resources

Each DOM owns one installed font generation. Construct a complete replacement
with `yakui::font::FontConfiguration` and install it with
`Fonts::install(dom, configuration)`. Installation snapshots binary and file
sources, validates aliases and fallback families, and leaves the current
generation in place on error. The new set becomes active at the next widget
build after that build's queued input has run; paint between installation and
that boundary continues using the previous set. `FontConfiguration::new(locale)`
is an empty set for clearing fonts, while `Default` includes the bundled
Roboto-Regular face. Reinstalling an equivalent declaration is inert.

Family aliases and `FontAttributes::family_name` select faces by the alias
Yakui uses; Cosmic Text still matches the face's real database family. Generic
families without an inferred or explicit alias, and unavailable named-family
requests, resolve to the deterministic primary installed family. The
`forbidden` list excludes faces from unconstrained secondary fallback while
keeping the requested primary usable. Configure `FontFallback` with immutable
common and per-script family lists; those names must be present in the installed
database. System-font discovery is optional and snapshots this machine's font
set when the configuration is built.
Unsupported `.notdef` glyphs and an empty installed font set use the existing
paint refusal result. Blank and default-ignorable text remains a successful
zero-ink result. Call `Fonts::generation(dom)` for read-only diagnostics.
`Fonts::shape_text(dom, text, key, metrics, width)` returns an owned shaped
buffer for the active set, or `None` when it has no faces. Shaping never
activates a staged replacement. Font IDs in the buffer are generation-local;
compare them only with IDs from the same `Fonts::generation(dom)` value.

The built-in test face is `assets/Roboto-Regular.ttf`, under its adjacent
`Roboto-Regular-LICENSE.txt` (Apache License 2.0). The example-only Hack face
is `../bootstrap/assets/Hack-Regular.ttf`, under the adjacent notice. That
notice preserves the Hack MIT terms and the bundled Bitstream Vera and DejaVu
provenance. These Latin faces cover deterministic metrics and masks; they do not
claim general complex-script or RTL support. Cosmic Text 0.19 owns shaping and
fallback selection.

`assets/test-fonts/SE564ArabicFixture-Regular.ttf` is a 12,604-byte SIL OFL
1.1 subset derived from the published Cosmic Text 0.19.0 Noto Sans Arabic
asset. Its adjacent README, license and FontTools recipe record the original
source commit/hash, subset characters, operations and output hash. It exercises
Arabic joining, marks and a mixed Arabic/Latin/numeric bidi run; it is a test
fixture, not a production font or a broad multilingual qualification claim.
