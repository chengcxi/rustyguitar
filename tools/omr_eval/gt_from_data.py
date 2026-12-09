#!/usr/bin/env python3
"""Recover the ground-truth song model from the embedded Rust data.rs.

The app ships the Schubert example as generated Rust source
(`serenade_core/src/data.rs`) rather than JSON.  For evaluating parsers we want
the exact same model as JSON plus the geometry it was cut from, so this script
turns data.rs back into the `Song` JSON schema.
"""
import json, os, re, sys

SRC = "serenade_core/src/data.rs"

NOTE_RE = re.compile(
    r'Note\{string:(?P<string>\d+),fret:(?P<fret>\d+),midi:(?P<midi>-?\d+),'
    r'name:"(?P<name>[^"]*)"\.into\(\),finger:"(?P<finger>[^"]*)"\.into\(\)\}')
EVENT_RE = re.compile(
    r'Event\{start:(?P<start>[-\d.]+),dur:(?P<dur>[-\d.]+),'
    r'detect_midi:(?P<detect>-?\d+),howto:"(?P<howto>[^"]*)"\.into\(\),notes:vec!\[(?P<notes>.*?)\]\}')


MEASURE_RE = re.compile(r'Measure \{ num: (?P<num>\d+), events: vec!\[')


def main() -> int:
    text = open(SRC).read()
    song_meta = dict(
        title=re.search(r'title: "([^"]*)"', text).group(1),
        composer=re.search(r'composer: "([^"]*)"', text).group(1),
        arrangement=re.search(r'arrangement: "([^"]*)"', text).group(1),
        key=re.search(r'key: "([^"]*)"', text).group(1),
        time_signature=re.search(r'time_signature: "([^"]*)"', text).group(1),
    )
    # Walk measures by splitting on the Measure constructor.
    parts = MEASURE_RE.split(text)
    measures = []
    for i in range(1, len(parts), 2):
        num = int(parts[i])
        body = parts[i + 1]
        events = []
        for m in EVENT_RE.finditer(body):
            notes = [dict(string=int(n["string"]), fret=int(n["fret"]),
                          midi=int(n["midi"]), name=n["name"], finger=n["finger"])
                     for n in NOTE_RE.finditer(m["notes"])]
            events.append(dict(start=float(m["start"]), dur=float(m["dur"]),
                               notes=notes, howto=m["howto"],
                               detect_midi=int(m["detect"])))
        measures.append(dict(num=num, events=events))
    song = dict(song_meta, measures=measures)
    out = sys.argv[1] if len(sys.argv) > 1 else "work/omr_eval/gt_schubert.json"
    os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
    with open(out, "w") as f:
        json.dump(song, f, indent=1)
    nev = sum(len(m["events"]) for m in measures)
    nn = sum(len(e["notes"]) for m in measures for e in m["events"])
    print(f"{out}: {len(measures)} measures, {nev} events, {nn} notes, "
          f"{sum(e['dur'] for m in measures for e in m['events']):.1f} beats")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
