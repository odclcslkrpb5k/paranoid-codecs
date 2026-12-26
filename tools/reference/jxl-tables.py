#!/usr/bin/env python3
"""Checks every number of crates/jxl/src/tables.rs, and the colours of a palette in modular.rs, against libjxl's own source:
    python3 -I tools/reference/jxl-tables.py LIBJXL        (a checkout at 191cf7e134add38459a460624ddb5fe7a16a176c)
"""
import re
import struct
import sys

LIB = sys.argv[1] + "/lib/jxl/"
NUMBER = r"(?<![\w.])-?\d+\.?\d*(?:[eE]-?\d+)?"
wrong = []


def single(v):
    return struct.unpack("<f", struct.pack("<f", v))[0]


def numbers(text):
    text = re.sub(r"//.*", "", text).replace("0xBAD", "0")
    text = re.sub(r"(?<=\d)f\b", "", text)
    return [single(float(v)) for v in re.findall(NUMBER, text)]


def theirs(file, begin, end):
    text = open(LIB + file).read()
    return re.search(begin + r"(.*?)" + end, text, re.S).group(1)


ours = re.sub(r"(?<=\d)_(?=\d)", "", open("crates/jxl/src/tables.rs").read())
seen = 0


def same(name, own, source):
    global seen
    seen += len(own)
    if own != source:
        wrong.append(name)


def named(name):
    return numbers(re.search(r"const %s: [^=]*= (.*?);\n" % name, ours, re.S).group(1))


for name, k in ("UP2", 2), ("UP4", 4), ("UP8", 8):
    same(name, named(name), numbers(theirs("image_metadata.cc", r"kWeights%d\[\d+\] = \{" % k, r"\}")))
same("CORNER", named("CORNER"), numbers(theirs("dec_transforms-inl.h", r"k4x4AFVBasis\[16\]\[16\] = \{", r"\n  \};")))
high = numbers(theirs("quant_weights.cc", r"kFreqs\[\] = \{", r"\};"))
same("CORNER_HIGH", named("CORNER_HIGH"), high)
same("CORNER_LEAST and _MOST", named("CORNER_LEAST") + named("CORNER_MOST"), [high[2], high[15]])
same("FREQUENCY", named("FREQUENCY"), numbers(theirs("ac_context.h", r"kCoeffFreqContext\[64\] = \{", r"\}")))
same("LEFT", named("LEFT"), numbers(theirs("ac_context.h", r"kCoeffNumNonzeroContext\[64\] = \{", r"\}")))
same("OPSIN", named("OPSIN"), numbers(theirs("cms/opsin_params.h", r"kDefaultInverseOpsinAbsorbanceMatrix\{", r";")))
same("BIAS", named("BIAS"), [-v for v in numbers(theirs("cms/opsin_params.h", r"kOpsinAbsorbanceBias0 = ", r";"))])
one, x, one, y, one, b, rest = numbers(theirs("quantizer.h", r"kDefaultQuantBias\[4\] = \{", r"\}"))
same("LEAN", named("LEAN"), [single(one - x), single(one - y), single(one - b), rest])
near = re.findall(r"F16\(1\.1 \* ([\d.]+)f, &gab_x", open(LIB + "loop_filter.cc").read())
same("BREAD", named("BREAD_NEXT") + named("BREAD_ACROSS"), [single(1.1 * single(float(v))) for v in near])

ours_deltas = re.search(r"const DELTAS: [^=]*= (.*?);\n", open("crates/jxl/src/modular.rs").read(), re.S).group(1)
same("DELTAS", numbers(ours_deltas), numbers(theirs("modular/transform/palette.h", r"kDeltaPalette = \{", r"\};")))

# What each table of steps is made of, in the order of the format's numbers for them.
KINDS = """DCT IDENTITY DCT2X2 DCT4X4 DCT16X16 DCT32X32 DCT8X16 DCT8X32 DCT16X32 DCT4X8 AFV0 DCT64X64 DCT32X64 DCT128X128
DCT64X128 DCT256X256 DCT128X256""".split()
source = re.sub(r"//.*", "", open(LIB + "quant_weights.cc").read())
source = source[source.index("struct DequantMatricesLibraryDef"):]
arms = dict(re.findall(r"\n        (\d+|_) => (Recipe.*?)(?=\n        (?:\d+|_) =>|\n    \}\n)", ours, re.S))


def kind(name):
    out = []
    body = re.search(r"QuantEncodingInternal %s\(\) \{(.*?)\n  \}" % name, source, re.S).group(1)
    for product in re.findall(r"\bV\(([^)]*)\)", body):
        v = 1.0
        for part in product.split("*"):
            v *= float(part)
        out.append(single(v))
    return out


for i, name in enumerate(KINDS):
    own, whole = numbers(arms.get(str(i), arms["_"])), kind(name)
    # (Written short: three times two ones, and three; and that of corners has two others in it.)
    if name == "DCT4X4":
        own = own[:-3] + [1.0] * 6
    if name == "DCT4X8":
        own = own[:-2] + [1.0] * 3
    if name == "AFV0":
        whole = kind("DCT4X8")[:12] + kind("DCT4X4")[:12] + whole
    same(name, own, whole)

print(f"{seen} numbers; wrong: {', '.join(wrong) or 'none'}")
sys.exit(bool(wrong))
