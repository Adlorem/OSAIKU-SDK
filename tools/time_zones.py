#!/usr/bin/env python3
"""Write runtime/src/wall_clock/places.rs from the IANA time zone database.

The database: https://data.iana.org/time-zones/releases/ (public domain).
Unpack tzdataVERSION.tar.gz and compile it with the system's own compiler:

    zic -b fat -d COMPILED africa antarctica asia australasia europe \\
        northamerica southamerica etcetera backward
    python tools/time_zones.py UNPACKED COMPILED

A saved choice is the number of a place. The numbers of an existing places.rs
are kept, and new places get the next ones.
"""
import calendar
import datetime
import re
import struct
import sys
import textwrap
from pathlib import Path

SINCE = calendar.timegm((2000, 1, 1, 0, 0, 0))
TARGET = Path(__file__).resolve().parent.parent / "runtime/src/wall_clock/places.rs"


def compiled(path):
    """Changes as (UTC second, minutes east), the first offset and the rule."""
    data = path.read_bytes()

    def head(at):
        assert data[at : at + 4] == b"TZif", path
        return struct.unpack(">6I", data[at + 20 : at + 44])

    utc, std, leap, changes, types, names = head(0)
    at = 44 + changes * 5 + types * 6 + names + leap * 8 + std + utc
    utc, std, leap, changes, types, names = head(at)
    at += 44
    times = struct.unpack(f">{changes}q", data[at : at + changes * 8])
    kinds = data[at + changes * 8 : at + changes * 9]
    at += changes * 9
    offsets = [struct.unpack(">i", data[at + i * 6 : at + i * 6 + 4])[0] for i in range(types)]
    rule = data[at + types * 6 + names + leap * 12 + std + utc :].decode().strip("\n")
    return [(t, offsets[k]) for t, k in zip(times, kinds)], offsets[0], rule


def posix(rule):
    """(standard, None) or (standard, (summer, start, end)), minutes east."""
    name = r"(?:<[^>]+>|[A-Za-z]+)"
    clock = r"([+-]?\d+(?::\d+)?)"
    m = re.fullmatch(f"{name}{clock}(?:{name}{clock}?,([^,]+),([^,]+))?", rule)
    assert m, rule

    def minutes(text):
        hours, _, rest = text.lstrip("+-").partition(":")
        value = int(hours) * 60 + int(rest or 0)
        return -value if text.startswith("-") else value

    def change(text):
        day, _, at = text.partition("/")
        month, week, weekday = map(int, re.fullmatch(r"M(\d+)\.(\d)\.(\d)", day).groups())
        return month, week, weekday, minutes(at) if at else 120

    first = -minutes(m[1])
    if m[3] is None:
        return first, None
    second = -minutes(m[2]) if m[2] else first + 60
    start, end = change(m[3]), change(m[4])
    if second < first:  # Ireland names its winter time as the exception.
        return second, (first, end, start)
    return first, (second, start, end)


def turn(year, change, offset):
    month, week, weekday, at = change
    first = datetime.date(year, month, 1)
    day = 1 + (weekday - (first.weekday() + 1)) % 7 + (week - 1) * 7
    if day > calendar.monthrange(year, month)[1]:
        day -= 7
    return calendar.timegm((year, month, day, 0, 0, 0)) + (at - offset) * 60


def by_rule(rule, t):
    standard, summer = rule
    if summer is None:
        return standard
    offset, start, end = summer
    year = datetime.datetime.fromtimestamp(t + standard * 60, datetime.timezone.utc).year
    start, end = turn(year, start, standard), turn(year, end, offset)
    lit = start <= t < end if start < end else not end <= t < start
    return offset if lit else standard


def rules(path):
    """What the table keeps: changes before the rule holds, and the rule."""
    changes, first, text = compiled(path)
    rule = posix(text)
    before = [offset for t, offset in changes if t <= SINCE]
    kept = [(0, before[-1] if before else first)] + [c for c in changes if c[0] > SINCE]
    assert all(offset % 60 == 0 for _, offset in kept), path
    kept = [(t, offset // 60) for t, offset in kept]
    # Every stretch of one offset, checked at each change of the rule in it.
    ends = [t for t, _ in kept[1:]] + [calendar.timegm((2100, 1, 1, 0, 0, 0))]
    wrong = 0
    for i, ((t, offset), end) in enumerate(zip(kept, ends)):
        t = max(t, SINCE)
        moments = {t, end - 1}
        if rule[1] is not None:
            for year in range(time_year(t), time_year(end) + 1):
                for change, base in ((rule[1][1], rule[0]), (rule[1][2], rule[1][0])):
                    at = turn(year, change, base)
                    moments |= {m for m in (at - 1, at) if t <= m < end}
        last = i == len(kept) - 1
        if not last and any(by_rule(rule, m) != offset for m in moments):
            wrong = i + 1
    return tuple(kept[:wrong]), kept[wrong][0] if wrong else 0, rule


def time_year(t):
    return datetime.datetime.fromtimestamp(t, datetime.timezone.utc).year


def main():
    source, zones = map(Path, sys.argv[1:3])
    target = Path(sys.argv[3]) if len(sys.argv) > 3 else TARGET
    rows = [l.split("\t") for l in (source / "zone.tab").read_text("utf-8").splitlines() if l and l[0] != "#"]
    known = re.findall(r'^    "([^"]+)",', target.read_text("utf-8"), re.M) if target.exists() else ["Europe/Warsaw"]
    names = known + sorted({row[2] for row in rows} - set(known))
    sets = []
    numbers = []
    for name in names:
        entry = rules(zones / name)
        if entry not in sets:
            sets.append(entry)
        numbers.append(sets.index(entry))
    assert len(sets) <= 256
    out = [
        "//! Time zones of the world from the IANA time zone database",
        f"//! {(source / 'version').read_text().strip()} (public domain), written by `tools/time_zones.py`.",
        "//! Exact since 2000; an earlier date gets the offset or the rule of 2000.",
        "use super::rules::{Change, Rules};",
        "",
        "/// The place of a number, and a saved choice is the number: never reorder.",
        f"pub(super) static NAMES: [&str; {len(names)}] = [",
        *(f'    "{name}",' for name in names),
        "];",
        f"pub(super) static PLACE_RULES: [u8; {len(names)}] = [",
        *("    " + " ".join(f"{n}," for n in numbers[i : i + 16]) for i in range(0, len(numbers), 16)),
        "];",
        f"pub(super) static RULES: [Rules; {len(sets)}] = [",
    ]
    for past, since, (standard, summer) in sets:
        out.append(f"    Rules {{ since: {since}, standard: {standard}, summer: " + ("None" if summer is None else "Some(({}, {}, {}))".format(summer[0], *("Change({}, {}, {}, {})".format(*c) for c in summer[1:]))) + ", past: &[" + ", ".join(f"({t}, {o})" for t, o in past) + "] },")
    out.append("];")
    lines = [l for line in out for l in (textwrap.wrap(line, 100, subsequent_indent=" " * 8) or [""])]
    target.write_text("\n".join(lines) + "\n", "utf-8", newline="\n")
    print(len(names), "places", len(sets), "rules", sum(len(s[0]) for s in sets), "past changes")


if __name__ == "__main__":
    main()
