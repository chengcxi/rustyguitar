#!/usr/bin/env python3
"""Emit serenade_core/src/data.rs from a verified song JSON.

Usage: python3 tools/json2data.py <song.json> [out.rs]
"""
import sys, json

def esc(s):
    return s.replace('\\', '\\\\').replace('"', '\\"')

def fnum(x):
    s = repr(float(x))
    return s if ('.' in s or 'e' in s) else s + '.0'

def main():
    song = json.load(open(sys.argv[1]))
    out = sys.argv[2] if len(sys.argv) > 2 else 'serenade_core/src/data.rs'
    L = []
    L.append('// AUTO-GENERATED from schubert_serenade.pdf via tools/pdf2song.py. Do not edit by hand.')
    L.append('use crate::model::{Song, Measure, Event, Note};')
    L.append('')
    L.append('pub fn schubert_serenade() -> Song {')
    L.append('    Song {')
    L.append(f'        title: "{esc("Serenade")}".to_string(),')
    L.append(f'        composer: "{esc("Franz Schubert")}".to_string(),')
    L.append(f'        arrangement: "{esc(song.get("arrangement", ""))}".to_string(),')
    L.append(f'        key: "{esc(song.get("key", ""))}".to_string(),')
    L.append(f'        time_signature: "{esc(song.get("time_signature", ""))}".to_string(),')
    L.append('        measures: vec![')
    for m in song['measures']:
        L.append(f'            Measure {{ num: {m["num"]}, events: vec![')
        for ev in m['events']:
            ns = ','.join(
                f'Note{{string:{n["string"]},fret:{n["fret"]},midi:{n["midi"]},'
                f'name:"{esc(n["name"])}".into(),finger:"{esc(n.get("finger", ""))}".into()}}'
                for n in ev['notes'])
            L.append(
                f'                Event{{start:{fnum(ev["start"])},dur:{fnum(ev["dur"])},'
                f'detect_midi:{ev["detect_midi"]},howto:"{esc(ev["howto"])}".into(),'
                f'notes:vec![{ns}]}},')
        L.append('            ]},')
    L.append('        ]}')
    L.append('}')
    L.append('')
    open(out, 'w').write('\n'.join(L))
    print('wrote', out, 'measures:', len(song['measures']))

if __name__ == '__main__':
    main()
