"""Seven QM/MM boundaries of the alanine dipeptide, to see where ORCA puts the link atoms.
Writes one job folder per case into the working directory (use a local disk); run each with
2026-12-21_orca_syntax/run_one.sh, then analyse.py in the same directory."""
import math,pathlib,shutil,re
R=pathlib.Path('/home/ruigengji/ORCAview/experiments'); base=(R/'2026-12-22_opi_input/orca611/qmmm/qmmm.pdb').read_text().splitlines()
at=[i for i,l in enumerate(base) if l[:4] in('ATOM','HETA')]
for k,i in enumerate(at): print(k,base[i][12:16],end='; ')
print()
def shift(lines,ids,v):
    out=list(lines)
    for k in ids:
        l=out[at[k]]; p=[float(l[a:a+8])+d for a,d in zip((30,38,46),v)]; out[at[k]]=l[:30]+''.join('%8.3f'%x for x in p)+l[54:]
    return out
# name: qm atoms, (qm,mm) pair stretched by 0.1 Å (moves the QM side)
cases={'cb':([10,11,12,13],None),'cb_str':([10,11,12,13],(10,8)),'nca':([18,19,20,21],None),'ace':([0,1,2,3],None),'pep':(list(range(6,16)),None),'co':([0,1,2,3,4,5],None),'nme':([16,17,18,19,20,21],None)}
for n,(qm,st) in cases.items():
    d=pathlib.Path(n); d.mkdir(exist_ok=True); L=base
    if st:
        g=lambda k:[float(base[at[k]][a:a+8]) for a in(30,38,46)]; a,b=g(st[0]),g(st[1]); r=math.dist(a,b)
        L=shift(base,qm,[0.1*(x-y)/r for x,y in zip(a,b)])
    (d/f'{n}.pdb').write_text('\n'.join(L)+'\n'); shutil.copy(R/'2026-12-21_orca_syntax/qmmm_ff/ala2_el.ORCAFF.prms',d)
    (d/f'{n}.inp').write_text(f'! QMMM SP HF-3c\n%maxcore 1000\n%qmmm\n ORCAFFFilename "ala2_el.ORCAFF.prms"\n QMAtoms {{{" ".join(map(str,qm))}}} end\n ActiveAtoms {{{" ".join(map(str,qm))}}} end\nend\n* pdbfile 0 1 {n}.pdb\n')
