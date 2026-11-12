#!/usr/bin/env python3
"""Sample pixels of a P6 PPM and print one 'PIXEL x y = r g b' line each.

usage: ppm-check.py <file.ppm> <x,y,er,eg,eb> [...]

Exits 1 if any sampled pixel differs from the expectation (the printed
MISMATCH line simply does not match the lit CHECK lines).
"""
import sys


def main(argv):
    if len(argv) < 3:
        sys.exit(__doc__)
    with open(argv[1], "rb") as f:
        data = f.read()
    # P6 header: magic, width, height, maxval — whitespace separated
    fields = []
    i = 0
    while len(fields) < 4:
        while i < len(data) and data[i:i + 1].isspace():
            i += 1
        if data[i:i + 1] == b"#":
            while data[i:i + 1] not in (b"\n", b""):
                i += 1
            continue
        j = i
        while j < len(data) and not data[j:j + 1].isspace():
            j += 1
        fields.append(data[i:j])
        i = j
    i += 1  # single whitespace after maxval
    if fields[0] != b"P6":
        sys.exit(f"ppm-check: not a P6 PPM: {fields[0]!r}")
    w, h = int(fields[1]), int(fields[2])
    pix = data[i:]
    rc = 0
    for spec in argv[2:]:
        x, y, er, eg, eb = (int(v) for v in spec.split(","))
        o = (y * w + x) * 3
        r, g, b = pix[o], pix[o + 1], pix[o + 2]
        if (r, g, b) == (er, eg, eb):
            print(f"PIXEL {x} {y} = {r} {g} {b}")
        else:
            print(f"PIXEL {x} {y} MISMATCH got {r} {g} {b} want {er} {eg} {eb}")
            rc = 1
    sys.exit(rc)


if __name__ == "__main__":
    main(sys.argv)
