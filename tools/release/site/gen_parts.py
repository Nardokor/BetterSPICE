"""Writes the SPICE model pages of the website: part/<slug>.html, parts/<kind>.html and parts.html (12,000 pages).

    SITE_ROOT=D:/BetterSPICE-temp/site-staging-130 SITE_VERSION=1.3.0 python tools/release/site/gen_parts.py

Reads the catalog of this checkout (ui/public/catalog, or CATALOG=<folder>) and the chrome of SITE_ROOT/kicad-simulation.html
(so run sync_chrome.py on SITE_ROOT first), and writes only under SITE_ROOT (part/ is cleared first). CAP=n sets the page
count (default 12,000: the free Cloudflare plan allows 20,000 files in a deploy). The version in the download button and the
model count in the lede come from SITE_VERSION and tools/release/facts.json, so run it again after the catalog freeze.
LIVE_LIST names the JSON of the live count of the same catalog (live, total, ids.not_live by reason, ids.dead): a page promises
the live view only for a part that has it. Without that list, or with the list of another catalog, nothing is written.
Only pages whose model passed its datasheet check (or was rebuilt from its datasheet) get a page.
"""
import json,glob,re,html,collections,os,shutil,sys
HERE=os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0,HERE)
from fixclean import clean
R=os.path.normpath(os.path.join(HERE,'..','..','..')).replace(os.sep,'/')+'/'
if not os.environ.get('SITE_ROOT'): sys.exit('SITE_ROOT is not set: name the staging copy of the site')
W=os.environ['SITE_ROOT'].replace(os.sep,'/').rstrip('/')+'/'
if W.endswith('/website-v4/'): sys.exit('SITE_ROOT must be a staging copy, not the site source')
CAT=(os.environ.get('CATALOG') or R+'ui/public/catalog').replace(os.sep,'/').rstrip('/')+'/'
VERSION=os.environ.get('SITE_VERSION') or sys.exit('SITE_VERSION is not set')
FACTS=json.load(open(R+'tools/release/facts.json',encoding='utf-8'))['releases'][VERSION]
MODELS=f"{FACTS['models']:,}"
CAP=int(os.environ.get('CAP','12000'))
LIVE=json.load(open(os.environ.get('LIVE_LIST') or sys.exit('LIVE_LIST is not set: name the JSON of the live count of this catalog'),encoding='utf-8'))
NOT_LIVE={i for l in LIVE['ids']['not_live'].values() for i in l}|set(LIVE['ids']['dead'])
LBL={}
for k,v in re.findall(r"(\w+): '([^']+)'",open(R+'ui/src/panels/library/dsCheckStore.ts',encoding='utf-8').read().split('export const SPEC_LABEL')[1].split('};')[0]): LBL[k]=v
KIND={'nmos':'N-channel MOSFET','pmos':'P-channel MOSFET','zener':'Zener diode','diode':'diode','npn':'NPN transistor','pnp':'PNP transistor','opamp':'op-amp','schottky':'Schottky diode','logic':'logic IC','regulator':'voltage regulator','led':'LED','jfet':'JFET','comparator':'comparator','reference':'voltage reference','timer':'timer IC','other':'part'}
KINDP={'nmos':'N-channel MOSFETs','pmos':'P-channel MOSFETs','zener':'Zener diodes','diode':'Diodes','npn':'NPN transistors','pnp':'PNP transistors','opamp':'Op-amps','schottky':'Schottky diodes','logic':'Logic ICs','regulator':'Voltage regulators','led':'LEDs','jfet':'JFETs','comparator':'Comparators','reference':'Voltage references','timer':'Timer ICs','other':'Other parts'}
cat={}
for f in glob.glob(CAT+'models-*.json'):
    d=json.load(open(f,encoding='utf-8')); items=d if isinstance(d,list) else d.get('models',d.get('items',[]))
    for m in items: cat[m['id']]=m
if LIVE.get('adds_up') is not True or LIVE['live']+len(NOT_LIVE)!=LIVE['total']: sys.exit('LIVE_LIST does not add up: live and not live are not its total')
if LIVE['total']!=len(cat) or not NOT_LIVE<=set(cat):
    sys.exit(f"LIVE_LIST is not of this catalog: it counts {LIVE['total']:,} models, the catalog has {len(cat):,}")
chk=json.load(open(CAT+'datasheet-check.json',encoding='utf-8'))['models']
cand={}
def base(x): return re.sub(r'_L\d+$','',x.upper())
def score(c): return c[0]
for i,v in chk.items():
    m=cat.get(i)
    if not m or v['o']=='FLAG' or not v['u'].startswith('http'): continue
    ps=[s for s in v.get('s',[]) if s['r']=='PASS' and s['i'] in LBL]
    if not ps: continue
    sc=(2 if v['o']=='PASS' else 1)*100+len(ps)
    key=base(m['mpn'])
    if key not in cand or sc>cand[key][0]: cand[key]=(sc,'check',m,v,ps)
for i,m in cat.items():
    fx=((m.get('audit') or {}).get('fix') or {})
    if m.get('source')=='rawfix' and fx.get('datasheet','').startswith('http') and fx.get('changed'):
        key=base(m['mpn'])
        if key not in cand or cand[key][1]!='check': cand[key]=(150,'fix',m,fx,None)
# Pages Google already knows stay, while their model still qualifies: the datasheet checks keep moving the order, and
# 213 pages of the 12 Dec deploy were gone on 13 Dec (Search Console 404s, 21 Dec). The ledger is written by the deploy
# build (the design mockup), which also redirects every page that still drops out.
LEDGER=os.environ.get('PARTS_LEDGER') or R+'the design mockup'
pub=set()
if os.path.isfile(LEDGER):
    pub={l.split('\t')[0].strip() for l in open(LEDGER,encoding='utf-8') if l.strip() and not l.startswith('#')}
def _slug0(s): return re.sub(r'-+','-',re.sub(r'[^a-z0-9]+','-',s.lower())).strip('-')
sel=sorted(cand.values(),key=lambda c:(-(_slug0(re.sub(r'_L\d+$','',c[2]['mpn'],flags=re.I)) in pub),-c[0]))[:CAP]
print('kept from earlier deploys',sum(1 for c in sel if _slug0(re.sub(r'_L\d+$','',c[2]['mpn'],flags=re.I)) in pub),'of',len(pub))
print('candidates',len(cand),'pages',len(sel))
def slug(s): return re.sub(r'-+','-',re.sub(r'[^a-z0-9]+','-',s.lower())).strip('-')
used=collections.Counter(); pages=[]
for c in sel:
    m=c[2]; s=slug(re.sub(r'_L\d+$','',m['mpn'],flags=re.I)) or m['id']
    if used[s]: s=f"{s}-{slug(m.get('manufacturer') or '')}" or s
    while used[s]: s=s+'-'+str(used[s])
    used[s]+=1; pages.append((s,c))
def eng(v,u):
    if v is None: return ''
    u={'ohm':'Ω','Ohm':'Ω','ohms':'Ω'}.get(u,u)
    a=abs(v)
    if u in ('','%') or a==0: return (f'{v:.4g}'+(' '+u if u else '')).strip()
    for f,p in ((1e9,'G'),(1e6,'M'),(1e3,'k'),(1,''),(1e-3,'m'),(1e-6,'µ'),(1e-9,'n'),(1e-12,'p')):
        if a>=f*0.9999: return f'{v/f:.3g} {p}{u}'
    return f'{v:.3g} {u}'
BU={'ic':'A','ib':'A','vce':'V','vds':'V','vgs':'V','id':'A','if':'A','ir':'A','vr':'V','iz':'A','vs':'V','io':'A','il':'A','iout':'A','vin':'V','vcc':'V','vdd':'V','rl':'Ω','cl':'F','f':'Hz','t':'°C','temp':'°C','ta':'°C','tj':'°C'}
def cond(b):
    if not b: return ''
    out=[]
    for k,v in b.items():
        if isinstance(v,(int,float)):
            u=BU.get(k.lower(),''); nm=k.upper() if len(k)<=3 else k
            out.append(f'{nm} = {eng(v,u)}' if u else f'{nm} = {v:g}')
    return ', '.join(out)
def lim(s):
    u=s['u']; parts=[]
    if 'lo' in s: parts.append('min '+eng(s['lo'],u))
    if 'ty' in s: parts.append('typ '+eng(s['ty'],u))
    if 'hi' in s: parts.append('max '+eng(s['hi'],u))
    return ', '.join(parts)
src=open(W+'kicad-simulation.html',encoding='utf-8').read()
hs=src.index('</head>');ms=src.index('<main id="top">');me=src.index('</main>')+7
headT=src[:hs]; mid=src[hs:ms]; tail=src[me:]
headT=re.sub(r'<script type="application/ld\+json">.*?</script>','',headT,flags=re.S)
headT=re.sub(r'<style>\.faq.*?</style>','',headT,flags=re.S)
def rewrite_rel(s,depth):
    pre='../'*depth
    s=re.sub(r'(href|src)="(?!https?:|#|mailto:|/|data:)([^"]+)"',lambda m:f'{m.group(1)}="{pre}{m.group(2)}"',s)
    return s
def page(title,desc,url,crumbs,main,depth):
    h=headT
    h=re.sub(r'<title>.*?</title>',f'<title>{html.escape(title)}</title>',h)
    for pat in (r'(name="description" content=")[^"]*',r'(property="og:description" content=")[^"]*',r'(name="twitter:description" content=")[^"]*'):
        h=re.sub(pat,lambda m:m.group(1)+html.escape(desc,quote=True),h)
    for k in ('og:title','twitter:title','og:image:alt'):
        h=re.sub(rf'((?:property|name)="{k}" content=")[^"]*',lambda m:m.group(1)+html.escape(title,quote=True),h)
    h=h.replace('https://bspicesim.com/kicad-simulation.html',url)
    h=h.replace('content="article"','content="website"')
    ld={"@context":"https://schema.org","@type":"BreadcrumbList","itemListElement":[{"@type":"ListItem","position":i+1,"name":n,"item":u} for i,(n,u) in enumerate(crumbs)]}
    h=h.replace('</head>','')+'<script type="application/ld+json">'+json.dumps(ld,ensure_ascii=False,separators=(',',':'))+'</script>\n'
    out=h+mid+main+tail
    return rewrite_rel(out,depth)
e=html.escape
byk=collections.defaultdict(list)
for s,c in pages: byk[c[2]['kind']].append((s,c))
for k in byk: byk[k].sort(key=lambda x:x[1][2]['mpn'].upper())
OUT=W+'part/'; shutil.rmtree(OUT,ignore_errors=True); os.makedirs(OUT)
os.makedirs(W+'parts',exist_ok=True)
CTA='<div class="art-more"><a class="btn pri sm" href="index.html#download">Download BetterSPICE '+VERSION+'</a> <a class="btn sm" href="https://app.bspicesim.com" target="_blank" rel="noopener">Run in browser</a></div><p>The browser app lists the whole catalog. A part with a Generic tag runs there. The desktop app simulates the vendor models.</p>'
off=0
for k,lst in byk.items():
    idx=[x[0] for x in lst]
    for n,(s,c) in enumerate(lst):
        sc,typ,m,v,ps=c; mpn=re.sub(r'_L\d+$','',m['mpn'],flags=re.I); mk=m.get('manufacturer') or ''; kl=KIND.get(k,'part')
        rows=[('Part',f'{e(mpn)}, {e(kl)}')]
        if mk: rows.append(('Maker',e(mk)))
        if m.get('pins'): rows.append(('Pins',e(', '.join(m['pins']))))
        if typ=='check':
            rows.append(('Model label','Checked against its datasheet'))
            rows.append(('Datasheet',f'<a href="{e(v["u"],quote=True)}" rel="nofollow noopener" target="_blank">{e(v["t"] or "Datasheet")}</a>'))
            trs=''.join(f'<tr><td><b>{e(LBL[x["i"]])}</b></td><td>{e(lim(x))}</td><td>{e(eng(x["m"],x["u"]))}</td><td>{e(cond(x.get("b")))}</td></tr>' for x in ps)
            sec=f'<h2>Checked against the datasheet</h2><p>Each figure was measured on the model and compared with the datasheet{", on "+e(v["d"]) if v.get("d") else ""}. All of these are inside the datasheet limits.</p><div class="tbl-scroll" tabindex="0" role="region" aria-label="Datasheet check"><table class="t vs-t"><thead><tr><th>Figure</th><th>Datasheet</th><th>Model</th><th>Conditions</th></tr></thead><tbody>{trs}</tbody></table></div>'
            first=ps[0]; dsum=f'{LBL[first["i"]]} {eng(first["m"],first["u"])} on the model, datasheet {lim(first)}'
        else:
            rows.append(('Model label','Corrected from its datasheet'))
            rows.append(('Datasheet',f'<a href="{e(v["datasheet"].split(" ")[0],quote=True)}" rel="nofollow noopener" target="_blank">Datasheet</a>'))
            ch=clean(re.sub(r'^new behavioural ','A behavioural ',v['changed'])); ch=ch[0].upper()+ch[1:]
            sec=f'<h2>Built from the datasheet</h2><p>{e(ch)}.</p>'
            dsum='built from its datasheet'
        live=m['id'] not in NOT_LIVE; off+=not live
        use=', and runs it live in a circuit as you draw.' if live else ". Simulate it with the vendor's model." if typ=='check' else '. Press F5 to simulate it.'
        wired='It runs as soon as it is wired.' if live else 'Press F5 to simulate it.'
        tb=''.join(f'<tr><td><b>{a}</b></td><td>{b}</td></tr>' for a,b in rows)
        near=[x for x in idx[max(0,n-4):n+5] if x!=s][:8]
        rel=''.join(f'<li><a href="part/{x}.html">{e(byk_m[x])}</a></li>' for x in near) if False else ''
        relitems=[]
        for x in near:
            mm=next(cc for ss,cc in lst[max(0,n-4):n+5] if ss==x)[2]
            relitems.append(f'<li><a href="part/{x}.html">{e(re.sub(r"_L[0-9]+$","",mm["mpn"],flags=re.I))}</a></li>')
        main=f'''<main id="top"><section class="hero pg-hero art-hero"><div class="wrap"><p class="eyebrow"><a href="parts.html">SPICE models</a> / <a href="parts/{k}.html">{e(KINDP[k])}</a></p>
<h1 class="h1-sm">{e(mpn)} SPICE model</h1>
<div class="art"><p class="lede">{e(mpn)}{" from "+e(mk) if mk else ""}, {e(kl)}. BetterSPICE has its SPICE model, {"checked against" if typ=="check" else "built from"} the datasheet{use}</p></div></div></section>
<section class="art-sec"><div class="wrap art-grid"><div class="art"><h2>The model</h2>
<div class="tbl-scroll" tabindex="0" role="region" aria-label="The model"><table class="t vs-t" style="table-layout:fixed;width:100%"><colgroup><col style="width:32%"><col></colgroup><tbody>{tb}</tbody></table></div></div>
<div class="art"><h2>Use it</h2><ul class="plus">
<li><b>In the app.</b> Open the library, search <code>{e(mpn)}</code>, and drop it on the schematic. {wired}</li>
<li><b>On a part you already placed.</b> Select it and press <kbd>Ctrl</kbd> <kbd>M</kbd>.</li>
<li><b>From an imported schematic.</b> <a href="open-ltspice-kicad-easyeda.html">KiCad, LTspice and EasyEDA files</a> open with an Import report that lists the parts without a model. Assign it there.</li></ul>
{CTA}</div></div></section>
<section class="art-sec"><div class="wrap"><div class="art">{sec}</div></div></section>
<section class="art-sec art-last"><div class="wrap"><div class="art"><h2>Related parts</h2><ul class="plus">{"".join(relitems)}<li><a href="parts/{k}.html">Every page in {e(KINDP[k])}</a></li></ul></div></div></section></main>'''
        title=f'{mpn} SPICE model: {kl}{", "+mk if mk else ""}'
        desc=f'{mpn} SPICE model{" from "+mk if mk else ""}: {dsum}. {"Run it live" if live else "Simulate it"} in BetterSPICE, a free circuit simulator.'
        url=f'https://bspicesim.com/part/{s}.html'
        crumbs=[('BetterSPICE','https://bspicesim.com/'),('SPICE models','https://bspicesim.com/parts.html'),(KINDP[k],f'https://bspicesim.com/parts/{k}.html'),(mpn,url)]
        open(OUT+s+'.html','w',encoding='utf-8',newline='').write(page(title,desc,url,crumbs,main,1))
    li=''.join(f'<li><a href="part/{s}.html">{e(re.sub(r"_L[0-9]+$","",c[2]["mpn"],flags=re.I))}</a>{" ("+e(c[2]["manufacturer"])+")" if c[2].get("manufacturer") else ""}</li>' for s,c in lst)
    main=f'''<main id="top"><section class="hero pg-hero art-hero"><div class="wrap"><p class="eyebrow"><a href="parts.html">SPICE models</a></p><h1 class="h1-sm">{e(KINDP[k])}: SPICE models</h1>
<div class="art"><p class="lede">{len(lst):,} {e(KINDP[k].lower())} whose SPICE models were checked against or built from their datasheets, each with its own page.</p></div></div></section>
<section class="art-sec art-last"><div class="wrap"><ul class="plus" style="columns:3 240px">{li}</ul></div></section></main>'''
    open(W+f'parts/{k}.html','w',encoding='utf-8',newline='').write(page(f'{KINDP[k]}: SPICE models checked against datasheets',f'{len(lst):,} {KINDP[k].lower()} with SPICE models checked against their datasheets. Free to simulate in BetterSPICE.',f'https://bspicesim.com/parts/{k}.html',[('BetterSPICE','https://bspicesim.com/'),('SPICE models','https://bspicesim.com/parts.html'),(KINDP[k],f'https://bspicesim.com/parts/{k}.html')],main,1))
tot=len(pages)
li=''.join(f'<li><a href="parts/{k}.html">{e(KINDP[k])}</a>: {len(byk[k]):,}</li>' for k in sorted(byk,key=lambda k:-len(byk[k])))
main=f'''<main id="top"><section class="hero pg-hero art-hero"><div class="wrap"><p class="eyebrow">Library</p><h1 class="h1-sm">SPICE models, one page per part</h1>
<div class="art"><p class="lede">{tot:,} SPICE models from the BetterSPICE library that were checked against their datasheets or built from them, each with its own page: the pins, the datasheet, and the figures measured on the model. The desktop app has {MODELS} vendor models in all.</p></div></div></section>
<section class="art-sec art-last"><div class="wrap"><div class="art"><ul class="plus">{li}</ul>{CTA}</div></div></section></main>'''
open(W+'parts.html','w',encoding='utf-8',newline='').write(page('SPICE models: one page per part, checked against datasheets',f'{tot:,} SPICE models with their own page: pins, datasheet and the figures measured on the model. Free to simulate in BetterSPICE.','https://bspicesim.com/parts.html',[('BetterSPICE','https://bspicesim.com/'),('SPICE models','https://bspicesim.com/parts.html')],main,0))
print('written',tot,'not live',off,{k:len(v) for k,v in byk.items()})
