"""Generate the test-only Arabic face from the published Cosmic Text 0.19 font bytes."""
from hashlib import sha256
from pathlib import Path
import sys

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

source, output = map(Path, sys.argv[1:3])
assert sha256(source.read_bytes()).hexdigest() == "ee489b994b3e62def9874c918145e32b133b625abaf98cec60502bdb40102c56"
characters = " سلامالسَّلَامُالعربية"
family = "SE564 Arabic Fixture"
with TTFont(source, recalcTimestamp=False) as font:
    if "fvar" in font:
        default = {axis.axisTag: axis.defaultValue for axis in font["fvar"].axes}
        instantiateVariableFont(font, default, inplace=True)
    names = {
        1: family,
        2: "Regular",
        3: "1.0;SE564ArabicFixture-Regular",
        4: family + " Regular",
        6: "SE564ArabicFixture-Regular",
        16: family,
        17: "Regular",
        21: family,
        22: "Regular",
    }
    name_table = font["name"]
    renamed = set(names) | {25}
    name_table.names = [name for name in name_table.names if name.nameID not in renamed]
    for name_id, name in names.items():
        name_table.setName(name, name_id, 3, 1, 0x409)
    options = subset.Options()
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.layout_features = ["*"]
    options.layout_scripts = ["arab", "DFLT"]
    options.recalc_timestamp = False
    subsetter = subset.Subsetter(options=options)
    subsetter.populate(text=characters)
    subsetter.subset(font)
    font.save(output, reorderTables=True)

with TTFont(output) as font:
    assert all(ord(character) in font.getBestCmap() for character in characters)
    assert "GSUB" in font and "GPOS" in font
    print("subset family", font["name"].getBestFamilyName())
    print("metadata copyright", font["name"].getDebugName(0))
    print("metadata license", font["name"].getDebugName(13))
    print("metadata license URL", font["name"].getDebugName(14))
    print("glyph count", len(font.getGlyphOrder()))
    print("kept scalars", " ".join(f"U+{point:04X}" for point in sorted(font.getBestCmap())))
    scripts = [record.ScriptTag for record in font["GSUB"].table.ScriptList.ScriptRecord]
    print("shaping scripts", scripts)
    assert "arab" in scripts
print("sha256", sha256(output.read_bytes()).hexdigest(), "bytes", output.stat().st_size)
