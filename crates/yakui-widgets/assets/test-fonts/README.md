# SE564 Arabic Fixture

This test-only font derives from `fonts/NotoSansArabic.ttf` in the published
Cosmic Text 0.19.0 crate, whose package source identifies commit
`c24886c2471e5606587c46090cd25dbbf209186b`. [Published crate](https://crates.io/crates/cosmic-text/0.19.0)

The source TTF is 765,740 bytes and has SHA-256
`ee489b994b3e62def9874c918145e32b133b625abaf98cec60502bdb40102c56`.
Its embedded notice is Copyright 2015–2020 Google LLC. All Rights Reserved.
The bundled OFL notice retains the crate's Noto notice and the original face
copyright. [License](SE564ArabicFixture-OFL.txt)

FontTools 4.62.1 instantiated default variable axes, retained the characters
in ` سلامالسَّلَامُالعربية` plus their glyph closure, kept Arabic joining and
positioning in GSUB/GPOS, and renamed the family to `SE564 Arabic Fixture`.
The renamed derivative is 12,604 bytes and has SHA-256
`5a5a225fcff91d6c74bd36d64d17dc1257f90aa5965815e5f94254f1c1dd886c`.

To reproduce, run `python subset.py SOURCE.ttf SE564ArabicFixture-Regular.ttf`
with FontTools 4.62.1 installed. The subset covers `سلام`, `السَّلَامُ`,
`العربية`, and mixed `AB السَّلَامُ 12` text.
