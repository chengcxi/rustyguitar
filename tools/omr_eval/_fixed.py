import sys, pymupdf, decode_real as D, rhythm as R
from collections import Counter
for path in sys.argv[1:]:
    doc=pymupdf.open(path); carried=(0,0); exact=0; tot=0; c=Counter()
    for pno,pg in enumerate(doc):
        for si,s in enumerate(D.classify(D.staff_rows(pg))):
            if not s.staff: continue
            m=R.meter_of(pg,s.staff)
            if m[0] and m[1]: carried=m
            m=carried if carried[0] else (4,4)
            beats=m[0]*4.0/m[1]
            for bi,bar in enumerate(R.bars_of(pg,s,m)):
                tot+=1
                sums={}
                for ch in bar.chords: sums[ch.voice]=sums.get(ch.voice,0)+ch.dur
                for r in bar.rests:  sums[r.voice]=sums.get(r.voice,0)+r.dur
                ok=all(abs(v-beats)<1e-6 for v in sums.values()) and sums
                if ok: exact+=1
                else: c[tuple(sorted(round(v,2) for v in sums.values()))]+=1
    print(f"{path.split('/')[-1]}: every ink-voice sums to the metre: {exact}/{tot}")
    for k,v in c.most_common(6): print("    sums",k,"x",v)
