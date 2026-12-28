"""Makes the fonts of this folder with fontTools 4.60.1 and brotli 1.1.0: one of nobody's, and the same packed in three ways."""
import random
import sys

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables.ttProgram import Program
from fontTools.ttLib.woff2 import WOFF2FlavorData

out = sys.argv[1]
random.seed(1)
names = [".notdef", "space"] + [f"g{i}" for i in range(20)] + ["both", "turned"]
glyphs, metrics = {}, {}
for i, name in enumerate(names):
    pen = TTGlyphPen(glyphs)
    if name in ("both", "turned"):
        pen.addComponent("g1", (1, 0, 0, 1, 10, -300))
        pen.addComponent("g2", (0.5, 0.25, -0.25, 0.5, 400, 5) if name == "turned" else (1.5, 0, 0, 1.5, 0, 0))
    elif name != "space":
        # Steps of every length: they are packed in other ways each.
        most = [3, 60, 250, 700, 1200, 4000, 9000][i % 7]
        for _ in range(1 + i % 3):
            points = [(random.randint(-most, most), random.randint(-most, most)) for _ in range(4 + i)]
            points += [(points[-1][0], points[-1][1] + 7), (points[-1][0] + 7, points[-1][1] + 7)]
            pen.moveTo(points[0])
            pen.lineTo(points[1])
            pen.qCurveTo(*points[2:])
            pen.closePath()
    glyph = pen.glyph()
    if name in ("g3", "both"):
        glyph.program = Program()
        glyph.program.fromBytecode(bytes([0x4F] * (300 if name == "g3" else 2)))
    if name == "g4":
        glyph.flags[0] |= 0x40
    glyphs[name] = glyph
builder = FontBuilder(1000, isTTF=True)
builder.setupGlyphOrder(names)
builder.setupCharacterMap({32: "space", **{65 + i: f"g{i}" for i in range(20)}})
builder.setupGlyf(glyphs)
table = builder.font["glyf"]
for i, name in enumerate(names):
    metrics[name] = (min(500 + 10 * i, 600), getattr(table[name], "xMin", 0) or 0)
builder.setupHorizontalMetrics(metrics)
builder.setupHorizontalHeader(ascent=800, descent=-200)
builder.setupNameTable({"familyName": "Nobody", "styleName": "Regular"})
builder.setupOS2()
builder.setupPost()
builder.font["head"].created = builder.font["head"].modified = 3_800_000_000
builder.save(f"{out}/plain.ttf.bin")
for file, flavour, tables in (
    ("packed.woff", "woff", None),
    ("packed.woff2", "woff2", {"glyf", "loca"}),
    ("metrics.woff2", "woff2", {"glyf", "loca", "hmtx"}),
    ("unchanged.woff2", "woff2", set()),
):
    font = TTFont(f"{out}/plain.ttf.bin", recalcBBoxes=False, recalcTimestamp=False)
    if tables is not None:
        font.flavorData = WOFF2FlavorData(transformedTables=tables)
    font.flavor = flavour
    font.save(f"{out}/{file}.bin")
