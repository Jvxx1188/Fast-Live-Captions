import gzip,orjson,sys,pickle,re
src,out,langs=sys.argv[1],sys.argv[2],sys.argv[3].split(',')
BAD={'obsolete','archaic','rare','dated','historical','nonstandard','misspelling','dialectal','Internet','abbreviation','initialism','slur','ethnic'}
SKIP={'character','symbol','suffix','prefix','affix','infix','punct','letter','diacritic','romanization','combining_form','interfix','proverb'}
R=[]
for l in gzip.open(src):
    if out!='en' and not any(b'"lang_code": "'+x.encode()+b'"' in l or b'"lang_code":"'+x.encode()+b'"' in l for x in langs): continue
    d=orjson.loads(l)
    if d.get('lang_code') not in langs or not d.get('word') or d.get('pos') in SKIP: continue
    w=d['word']
    if ' ' in w or len(w)>30: continue
    S=[];F=[];T=[]
    gl=[]
    for s in d.get('senses',[]):
        g=s.get('glosses') or ['']
        gl.append((g[-1] if len(g)>1 and (len(g[0])>150 or g[0].endswith(':')) else g[0])[:400])
    ix={}
    for i,s in enumerate(d.get('senses',[])): ix.setdefault(str(s.get('sense_index') or i+1),gl[i])
    def tr(L,at=None):
        for t in L or []:
            c=t.get('lang_code') or t.get('code')
            if c==('en' if d['lang_code']=='es' else 'es') and t.get('word'):
                g=at or ''
                if not g and t.get('_dis1'):
                    v=[int(x) for x in t['_dis1'].split()]
                    if len(v)==len(gl): g=gl[v.index(max(v))]
                if not g and t.get('sense_index'): g=ix.get(re.split(r'[,\s–-]+',str(t['sense_index']))[0],'')
                T.append((t['word'],g))
    tr(d.get('translations'))
    for s in d.get('senses',[]):
        g=s.get('glosses') or []
        tr(s.get('translations'),g[-1][:400] if g else None)
        fo=[x['word'] for x in (s.get('form_of') or [])+(s.get('alt_of') or []) if x.get('word')]
        if fo: F+=fo; continue
        if not g: continue
        g=g[-1] if len(g)>1 and (len(g[0])>150 or g[0].endswith(':')) else g[0]
        S.append((g[:400],bool(BAD&set(s.get('tags') or []))))
    R.append((w,d['lang_code'],d.get('pos'),S[:8],F[:3],list(dict.fromkeys(T))[:40]))
pickle.dump(R,open(out+'.pkl','wb')); print(out,len(R))
