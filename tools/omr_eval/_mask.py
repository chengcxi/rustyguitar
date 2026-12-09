import sys, pymupdf, decode_real as D, rhythm as R, decide as DEC
path=sys.argv[1]
doc=pymupdf.open(path); carried=(0,0); n=0
for pno,pg in enumerate(doc):
    for si,s in enumerate(D.classify(D.staff_rows(pg))):
        if not s.staff: continue
        m=R.meter_of(pg,s.staff)
        if m[0] and m[1]: carried=m
        m=carried if carried[0] else (4,4)
        beats=m[0]*4.0/m[1]
        for bi,bar in enumerate(R.bars_of(pg,s,m)):
            r0=DEC.solve(bar.chords,beats,rests=bar.rests)
            r1=DEC.solve(bar.chords,beats,rests=bar.rests,trailing=True)
            if (r0 is None or r0[0]>0) and r1 and r1[0]==0:
                n+=1
                if n<=10:
                    print(f" p{pno} sys{si} bar{bi} beats={beats} strict={r0 and r0[0]} trailing={r1[1]}")
print("bars that pass ONLY with trailing:",n)
