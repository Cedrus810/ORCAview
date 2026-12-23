import re,math,pathlib
for n in 'cb cb_str nca ace pep co nme'.split():
    t=pathlib.Path(n,n+'.out').read_text(errors='replace'); pdb=[(l[12:16].strip(),[float(l[a:a+8]) for a in(30,38,46)]) for l in open(f'{n}/{n}.pdb') if l[:4] in('ATOM','HETA')]
    m=re.search(r'CARTESIAN COORDINATES \(ANGSTROEM\)\n-+\n(.*?)\n\s*\n',t,re.S)
    if not m: print(n,'no coords',t[-300:]); continue
    for l in m[1].splitlines():
        r=l.split(); p=list(map(float,r[1:4])); d=sorted((math.dist(p,q[1]),i) for i,q in enumerate(pdb))
        if d[0][0]<0.02: continue
        best=None
        for d1,i in d[:6]:
            for d2,j in d[:6]:
                if i!=j and d1>.8:
                    b=math.dist(pdb[i][1],pdb[j][1])
                    if abs(d1+d2-b)<0.002 and b<1.8: best=(i,pdb[i][0],j,pdb[j][0],round(b,4),round(d1,4),round(d1/b,5))
        print(n,best)
