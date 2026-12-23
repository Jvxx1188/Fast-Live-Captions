import pickle,bz2,re,collections,sys,random
from wordfreq import top_n_list,zipf_frequency as zf
tok=lambda s: re.findall(r"[^\W\d_]+(?:['’-][^\W\d_]+)*",s.lower().replace('’',"'"))
ent={'en':collections.defaultdict(list),'es':collections.defaultdict(list)}   # own language: (pos,senses,forms,trans)
other={'en':collections.defaultdict(list),'es':collections.defaultdict(list)} # the other Wiktionary's entry
for w,l,p,s,f,t in pickle.load(open('en.pkl','rb')): ent['en'][w].append((p,s,f,t))
for w,l,p,s,f,t in pickle.load(open('es.pkl','rb')): other['es'][w].append((p,s,f,t))
for w,l,p,s,f,t in pickle.load(open('eswikt.pkl','rb')): (ent if l=='es' else other)[l][w].append((p,s,f,t))
def forms(l,w):
    o=[]
    for D in(ent[l],other[l]):
        for e in D.get(w,()): o+=e[2]
    return list(dict.fromkeys(x for x in o if x!=w))
# example pairs
S1=dict((a,c) for a,_,c in (x.rstrip('\n').split('\t') for x in bz2.open('eng_sentences.tsv.bz2','rt',encoding='utf8')))
S2=dict((a,c) for a,_,c in (x.rstrip('\n').split('\t') for x in bz2.open('spa_sentences.tsv.bz2','rt',encoding='utf8')))
pairs=[]
for x in bz2.open('eng-spa_links.tsv.bz2','rt'):
    a,b=x.split()[:2]
    if a in S1 and b in S2 and len(S1[a])<110 and len(S2[b])<110: pairs.append((S1[a],S2[b]))
random.Random(1).shuffle(pairs); print('pairs',len(pairs))
lem={}
def lemmas(l,w):
    k=(l,w)
    if k not in lem: lem[k]={w,*forms(l,w)}
    return lem[k]
idx={'en':collections.defaultdict(list),'es':collections.defaultdict(list)}; T=[]
for i,(a,b) in enumerate(pairs):
    A,B=set(tok(a)),set(tok(b)); T.append((A,B))
    for l,W in(('en',A),('es',B)):
        for w in W:
            if len(idx[l][w])<400: idx[l][w].append(i)
base={'en':collections.Counter(),'es':collections.Counter()}
NB=20000
for A,B in T[:NB]:
    for l,W in(('en',A),('es',B)):
        L=set()
        for w in W: L|=lemmas(l,w)
        base[l].update(L)
def clean(s): return re.sub(r'\s+',' ',re.sub('[₀-₉]+','',s)).strip()
def split_gloss(g):  # "to run, to jog" -> run, jog
    g=re.sub(r'\([^)]*\)','',g); o=[]
    for x in re.split(r'[,;/]',g):
        x=re.sub(r'^(to|a|an|the)\s+','',x.strip().rstrip('.').strip(),flags=re.I)
        if x and len(x.split())<=3: o.append(x[0].lower()+x[1:] if x[1:].islower() else x)
    return o
good=lambda S:[g for g,b in S if not b] or [g for g,b in S]
PG=lambda p:{'proper noun':'name','proper':'name','intj':'intj','interj':'intj'}.get(p,p)
def groups(l,w):
    """entries of a lemma merged by part of speech"""
    G={}
    for D,own in((ent[l],1),(other[l],0)):
        for p,s,f,t in D.get(w,()):
            if not s: continue
            g=G.setdefault(PG(p),dict(own=[],oth=[],t=[]))
            g['own' if own else 'oth']+=good(s); g['t']+=t
    return G
def defn(l,w,pos,src=''):
    '''definition of w; the sense that is a translation of src wins'''
    E=[e for e in ent[l].get(w,()) if PG(e[0])==pos and e[1]] or [e for e in ent[l].get(w,()) if e[1] and e[0]!='name']
    for p,s,f,t in E:
        for x,g in t:
            if x==src and g: return g
    return good(E[0][1])[0] if E else ''
def short(d): 
    d=clean(d); return d if len(d)<=230 else d[:228].rsplit(' ',1)[0]+'…'
def build(l,surface):
    o='es' if l=='en' else 'en'
    ex=idx[l].get(surface.lower(),[])
    other_sets=[T[i][1 if l=='en' else 0] for i in ex[:250]]
    cnt=collections.Counter()
    for W in other_sets:
        L=set()
        for w in W: L|=lemmas(o,w)
        cnt.update(L)
    N=len(other_sets)
    cnt=collections.Counter({k:v-1.3*N*base[o][k]/NB for k,v in cnt.items()})
    out=[]
    cands=[surface]+forms(l,surface)[:4]
    if not any(c in ent[l] or c in other[l] for c in cands) : cands=[surface.capitalize()]
    for c in dict.fromkeys(cands):
        for pos,g in groups(l,c).items():
            sense={}
            for x,y in g['t']:
                if y: sense.setdefault(clean(x),y)
            tr=[x for x,_ in g['t']]
            for x in g['oth'][:4]: tr+=split_gloss(x)
            tr=list(dict.fromkeys(t for t in map(clean,tr) if len(t)<32))
            if not tr and not g['own']: continue
            def sc(t):
                q=tok(t); q=[x for x in q if len(q)==1 or zf(x,o)<6.3] or q
                return max(0,min((cnt.get(x,0) for x in q),default=0))
            r=sorted(range(len(tr)),key=lambda i:(-sc(tr[i])*(1 if len(tr[i].split())<3 else .5),i)); tr=[tr[i] for i in r]
            best=sc(tr[0]) if tr else 0
            if best: tr=[t for i,t in enumerate(tr) if i==0 or sc(t)>=max(1,best*.08)]
            tr=tr[:3]
            own=(sense.get(tr[0],'') if tr else '') or (g['own'][0] if g['own'] else '')
            d_other=''
            long=[x for x in g['oth'] if len(split_gloss(x))==0 and len(x.split())>4]
            for t in tr:
                d_other=defn(o,t,pos,c)
                if d_other: break
            d_other=d_other or (long[0] if long else (g['oth'][0] if g['oth'] else ''))
            d={l:short(own),o:short(d_other)}
            out.append((best/max(1,len(other_sets)),-len(out),c,pos,tr,d))
    out.sort(key=lambda x:(x[3]=='name',-round(x[0],2),-x[1]))
    if out and out[0][0]>0: out=[x for i,x in enumerate(out) if i==0 or x[0]>=max(.02,out[0][0]*.08)]
    # drop groups that say the same thing twice
    seen=set();res=[]
    for x in out:
        k=tuple(x[4][:1]) or x[5][l]
        if k in seen: continue
        seen.add(k); res.append(x)
    res=res[:2]
    if not res: return None
    row=[]
    for k,(s,_,c,pos,tr,d) in enumerate(res):
        want=[x for t in tr[:1] for x in tok(t)]; e=('','')
        pool=[]
        for i in ex[:400]:
            a,b=pairs[i]; q,z=(a,b) if l=='en' else (b,a)
            n=len(tok(q))
            if n<3: continue
            W=T[i][1 if l=='en' else 0]
            hit=bool(want) and any(want[-1] in lemmas(o,w) for w in W)
            pool.append((not hit,abs(n-8),i,q,z))
        if pool:
            m=min(pool)
            if not m[0] or k==0: e=(m[3],m[4])
        row+=[c,pos,', '.join(tr),d['en'],d['es'],e[0],e[1]]
    return '\t'.join(clean(x) if x else '' for x in row)
def vocab(l):
    V=set(top_n_list(l,60000))|{w for w in idx[l]}
    for D in(ent[l],other[l]): V|={w.lower() for w in D if zf(w,l)>=1.6}
    return {v for v in V if re.fullmatch(r"[^\W\d_]+(?:['-][^\W\d_]+)*",v)}
rows=[]
ONLY=sys.argv[1] if len(sys.argv)==2 and ':' not in sys.argv[1] else None
if len(sys.argv)>1 and not ONLY:
    for a in sys.argv[1:]:
        l,w=a.split(':'); print('##',a); r=build(l,w); r=r.split('\t') if r else []
        for i in range(0,len(r),7): print('  ',r[i:i+7])
    sys.exit()
for l in(ONLY,):
    V=vocab(l); n=0
    for v in V:
        r=build(l,v)
        if r: rows.append((l+':'+v).encode()+b'\t'+r.encode()); n+=1
    print(l,len(V),n)
rows.sort(key=lambda r:r.split(b'\t',1)[0])
open('d_'+ONLY+'.tsv','wb').write(b'\n'.join(rows)+b'\n')
import os;print(os.path.getsize('d_'+ONLY+'.tsv')/1e6,'MB',len(rows))
