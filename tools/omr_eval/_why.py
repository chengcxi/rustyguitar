import sys, pymupdf, decode_real as D, rhythm as R, decide as DEC
from collections import Counter
path=sys.argv[1]
doc=pymupdf.open(path); carried=(0,0); c=Counter()
for pno,pg in enumerate(doc):
    for si,s in enumerate(D.classify(D.staff_rows(pg))):
        if not s.staff: continue
        m=R.meter_of(pg,s.staff)
        if m[0] and m[1]: carried=m
        m=carried if carried[0] else (4,4)
        beats=m[0]*4.0/m[1]
        for bi,b in enumerate(R.bars_of(pg,s,m)):
            r=DEC.solve(b.chords,beats,rests=b.rests)
            key = "none" if r is None else r[0]
            c[key]+=1
            if key not in (0,):
                ink=sorted(round(x.dur,2) for x in b.chords)
                if bi<2 and si<2:
                    print(f" p{pno}s{si}b{bi} cost={key} beats={beats} ink={ink} rests={[round(x.dur,2) for x in b.rests]}")
print(path.split('/')[-1],"cost histogram:",dict(sorted(c.items(),key=lambda kv:str(kv[0]))))
