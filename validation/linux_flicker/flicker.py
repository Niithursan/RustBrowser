"""Judge one capture from grab.c: runs of what the screen showed, and flicker.

A read is flicker when any sample point shows neither the colour it started
with nor the colour it ended on. With --changes, the capture must also end on
another colour than it started with (the step was carried out).
"""
import sys


def rgb(hex_colour):
    value = int(hex_colour[1:], 16)
    return value >> 16, (value >> 8) & 255, value & 255


def same(a, b):
    return all(abs(x - y) <= 12 for x, y in zip(rgb(a), rgb(b)))


def main():
    name, path = sys.argv[1], sys.argv[2]
    changes = "--changes" in sys.argv[3:]
    rows = [line.split() for line in open(path) if line.strip()]
    first, last = rows[0][1:], rows[-1][1:]
    runs = []
    for row in rows:
        if runs and all(same(a, b) for a, b in zip(runs[-1][2], row[1:])):
            runs[-1][1] = row[0]
            runs[-1][3] += 1
        else:
            runs.append([row[0], row[0], row[1:], 1])
    describe = lambda r: f"{r[0]}-{r[1]} ms ({r[3]} reads): {' '.join(r[2])}"
    print(name + ":")
    for run in runs:
        print("  " + describe(run))
    bad = [
        run
        for run in runs
        if any(not same(c, f) and not same(c, l) for c, f, l in zip(run[2], first, last))
    ]
    failed = False
    if bad:
        print(f"FLICKER in {name}: " + "; ".join(map(describe, bad)))
        failed = True
    if changes and same(first[0], last[0]):
        print(f"STUCK in {name}: still shows {first[0]}")
        failed = True
    sys.exit(1 if failed else 0)


main()
