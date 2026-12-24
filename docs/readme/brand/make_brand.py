"""Marketing artwork for the GitHub README: the BetterSPICE banner, the badges and the download button.

Run: python docs/readme/brand/make_brand.py   (writes the .svg files next to this script)

The letterforms are Barlow from ui/public/fonts, converted to outlines, so the files carry no font dependency and
render the same on GitHub, in a browser or at a printer. Colours: #0D0D0D ground,
#FF6B00 the one accent. The app's own mark (src-tauri/icons, ui/public/favicon.svg) is not touched.

The idea: BETTER in Regular, SPICE in Bold, and an orange rule under the word.
Here the rule is the trace that runs through the waveform symbol, so the symbol and the rule are one line.
"""
import os
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.misc.transform import Transform

HERE = os.path.dirname(os.path.abspath(__file__))
FONTS = os.path.join(HERE, '..', '..', '..', 'ui', 'public', 'fonts')
ORANGE, GROUND, TEXT, DIM = '#FF6B00', '#0D0D0D', '#F2F2F2', '#8C8C8C'
EDGE = '#3D444D'  # hairline that reads on GitHub's dark page (#0D1117) and on its light one


def num(v):
    s = f'{v:.2f}'.rstrip('0').rstrip('.')
    return '0' if s in ('-0', '') else s


class Face:
    def __init__(self, weight):
        self.font = TTFont(os.path.join(FONTS, f'barlow-latin-{weight}-normal.woff2'))
        self.upm = self.font['head'].unitsPerEm
        self.cap = self.font['OS/2'].sCapHeight
        self.gs = self.font.getGlyphSet()
        self.cmap = self.font.getBestCmap()
        self.hmtx = self.font['hmtx']

    def adv(self, ch):
        return self.hmtx[self.cmap[ord(ch)]][0]


FACES = {w: Face(w) for w in (400, 500, 600, 700)}


def run(weight, text, cap, x, baseline, track=0.0):
    """Outline `text` with its cap height `cap` at (x, baseline). Returns (path d, width)."""
    f = FACES[weight]
    k = cap / f.cap
    t = track * f.upm * k
    out, cur = [], x
    for ch in text:
        if ch != ' ':
            pen = SVGPathPen(f.gs, ntos=num)
            f.gs[f.cmap[ord(ch)]].draw(TransformPen(pen, Transform(k, 0, 0, -k, cur, baseline)))
            if pen.getCommands():
                out.append(pen.getCommands())
        cur += f.adv(ch) * k + t
    return ' '.join(out), cur - x - t


def width(weight, text, cap, track=0.0):
    return run(weight, text, cap, 0, 0, track)[1]


def write(name, svg):
    with open(os.path.join(HERE, name), 'w', encoding='utf-8', newline='\n') as fh:
        fh.write(svg)
    print('wrote', name)


# ---- banner -------------------------------------------------------------------------------------------------
def banner():
    W, H = 1280, 320
    cap, track, rule = 84, 0.06, 10
    s = 11                      # the symbol is the favicon's zigzag (16 x 12 units) at 11 units per unit
    lead, gapz = 44, 30         # thick flat trace before the zigzag, and between the zigzag and the word
    wB = width(400, 'BETTER', cap, track)
    wS = width(700, 'SPICE', cap, track)
    kern = track * 1000 * cap / 700  # one tracking step between the two words, as inside them
    word = wB + kern + wS
    total = lead + 16 * s + gapz + word
    x0 = (W - total) / 2 + lead  # zigzag start
    wx = x0 + 16 * s + gapz      # word start
    gap = cap * 0.22
    # vertical: centre the ink (zigzag peaks to descriptor baseline) in the card
    dcap = 17
    top_rel = min(-rule / 2 - gap - cap, -6 * s - rule / 2)
    bot_rel = max(6 * s + rule / 2, rule / 2 + 36)
    yc = H / 2 - (top_rel + bot_rel) / 2
    base = yc - rule / 2 - gap
    dB, _ = run(400, 'BETTER', cap, wx, base, track)
    dS, _ = run(700, 'SPICE', cap, wx + wB + kern, base, track)
    dD, wD = run(500, 'LIVE CIRCUIT SIMULATOR', dcap, wx, yc + rule / 2 + 36, 0.18)
    end = wx + word
    zig = [(x0 - lead, yc), (x0, yc), (x0 + 2 * s, yc - 6 * s), (x0 + 6 * s, yc + 6 * s), (x0 + 10 * s, yc - 6 * s),
           (x0 + 14 * s, yc + 6 * s), (x0 + 16 * s, yc), (end, yc)]
    trace = 'M' + ' L'.join(f'{num(x)} {num(y)}' for x, y in zig)
    m = 28  # hairline ends, with a pin dot like a schematic terminal
    # a faint sine behind everything, like a second scope channel: one period per 320 units, 90 units peak
    import math
    ghost = 'M' + ' L'.join(f'{num(x)} {num(yc + 90 * math.sin(2 * math.pi * (x - 40) / 320))}' for x in range(8, W - 7, 8))
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" aria-label="BetterSPICE">
<title>BetterSPICE</title>
<defs>
<pattern id="dots" width="20" height="20" patternUnits="userSpaceOnUse"><circle cx="10" cy="10" r="1.1" fill="#FFFFFF" fill-opacity="0.12"/></pattern>
<radialGradient id="fade" cx="50%" cy="50%" r="60%"><stop offset="0" stop-color="#fff"/><stop offset="0.55" stop-color="#fff" stop-opacity="0.55"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient>
<mask id="m"><rect width="{W}" height="{H}" fill="url(#fade)"/></mask>
<linearGradient id="inL" gradientUnits="userSpaceOnUse" x1="{m}" x2="{num(x0 - lead)}" y1="0" y2="0"><stop offset="0" stop-color="{ORANGE}" stop-opacity="0.2"/><stop offset="1" stop-color="{ORANGE}" stop-opacity="0.8"/></linearGradient>
<linearGradient id="inR" gradientUnits="userSpaceOnUse" x1="{num(end)}" x2="{W - m}" y1="0" y2="0"><stop offset="0" stop-color="{ORANGE}" stop-opacity="0.8"/><stop offset="1" stop-color="{ORANGE}" stop-opacity="0.2"/></linearGradient>
</defs>
<rect x="0.5" y="0.5" width="{W - 1}" height="{H - 1}" rx="6" fill="{GROUND}" stroke="{EDGE}"/>
<rect x="1" y="1" width="{W - 2}" height="{H - 2}" rx="6" fill="url(#dots)" mask="url(#m)"/>
<path d="{ghost}" stroke="{ORANGE}" stroke-opacity="0.09" stroke-width="2" fill="none" mask="url(#m)"/>
<path d="M{m + 4} {num(yc)} H{num(x0 - lead)}" stroke="url(#inL)" stroke-width="2" fill="none"/>
<path d="M{num(end)} {num(yc)} H{W - m - 4}" stroke="url(#inR)" stroke-width="2" fill="none"/>
<circle cx="{m}" cy="{num(yc)}" r="4" fill="{GROUND}" stroke="{ORANGE}" stroke-opacity="0.5" stroke-width="2"/>
<circle cx="{W - m}" cy="{num(yc)}" r="4" fill="{GROUND}" stroke="{ORANGE}" stroke-opacity="0.5" stroke-width="2"/>
<path d="{trace}" stroke="{ORANGE}" stroke-width="{rule}" fill="none" stroke-linejoin="round" stroke-linecap="butt"/>
<path d="{dB}" fill="{TEXT}"/>
<path d="{dS}" fill="{ORANGE}"/>
<path d="{dD}" fill="{DIM}"/>
</svg>
'''


# ---- badges -------------------------------------------------------------------------------------------------
def badge(label, value):
    h, pad, cap = 26, 10, 8.4
    wl = width(600, label, cap, 0.08) + 2 * pad
    wv = width(600, value, cap, 0.04) + 2 * pad
    W = wl + wv
    base = h / 2 + cap / 2
    dl, _ = run(600, label, cap, pad, base, 0.08)
    dv, _ = run(600, value, cap, wl + pad, base, 0.04)
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {num(W)} {h}" width="{num(W)}" height="{h}" role="img" aria-label="{label.lower()}: {value}">
<title>{label.lower()}: {value}</title>
<clipPath id="c"><rect width="{num(W)}" height="{h}" rx="3"/></clipPath>
<g clip-path="url(#c)"><rect width="{num(wl)}" height="{h}" fill="#161616"/><rect x="{num(wl)}" width="{num(wv)}" height="{h}" fill="{ORANGE}"/></g>
<rect x="0.5" y="0.5" width="{num(W - 1)}" height="{h - 1}" rx="2.5" fill="none" stroke="{EDGE}"/>
<path d="{dl}" fill="#C8C8C8"/>
<path d="{dv}" fill="{GROUND}"/>
</svg>
'''


def button(text):
    h, cap, ring = 42, 11, 4
    tw = width(700, text, cap, 0.12)
    icon = 14
    W = tw + icon + 12 + 2 * 22
    X, Y = ring, ring
    base = Y + h / 2 + cap / 2
    d, _ = run(700, text, cap, X + 22 + icon + 12, base, 0.12)
    ix, iy = X + 22, Y + h / 2 - icon / 2
    arrow = (f'M{num(ix + icon / 2)} {num(iy)} V{num(iy + icon - 5)} M{num(ix + icon / 2 - 4.5)} {num(iy + icon - 9.5)} '
             f'L{num(ix + icon / 2)} {num(iy + icon - 5)} L{num(ix + icon / 2 + 4.5)} {num(iy + icon - 9.5)} '
             f'M{num(ix)} {num(iy + icon)} H{num(ix + icon)}')
    TW, TH = W + 2 * ring, h + 2 * ring
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {num(TW)} {TH}" width="{num(TW)}" height="{TH}" role="img" aria-label="{text.title()}">
<title>{text.title()}</title>
<rect x="0.5" y="0.5" width="{num(TW - 1)}" height="{TH - 1}" rx="5" fill="none" stroke="{ORANGE}" stroke-opacity="0.45"/>
<rect x="{X}" y="{Y}" width="{num(W)}" height="{h}" rx="3" fill="{ORANGE}"/>
<path d="{arrow}" stroke="{GROUND}" stroke-width="2" stroke-linecap="square" fill="none"/>
<path d="{d}" fill="{GROUND}"/>
</svg>
'''


BADGES = [
    ('badge-engine.svg', 'ENGINE', 'Rust + WebAssembly'),
    ('badge-systems.svg', 'RUNS ON', 'Windows · macOS · Linux'),
    ('badge-status.svg', 'STATUS', '1.3.0'),
    ('badge-ngspice.svg', 'CHECKED AGAINST NGSPICE', '4,735 of 4,735 signals'),
    ('badge-models.svg', 'VENDOR MODELS', '160,527'),
    ('badge-examples.svg', 'EXAMPLES', '1,007'),
]

# ---- compact wordmark: the banner's lockup without its card (app menu bar, documents, installer) -----------------
def wordmark_geo():
    """The banner's symbol, rule and word at their own scale, moved so the ink starts at (0, 0)."""
    cap, track, rule, s, gapz = 84, 0.06, 10, 11, 30
    wB = width(400, 'BETTER', cap, track)
    kern = track * 1000 * cap / 700
    wS = width(700, 'SPICE', cap, track)
    gap = cap * 0.22
    top = min(-rule / 2 - gap - cap, -6 * s - rule / 2)   # relative to the trace's centre line
    yc = -top
    x0 = rule / 2
    wx = x0 + 16 * s + gapz
    end = wx + wB + kern + wS
    base = yc - rule / 2 - gap
    dB, _ = run(400, 'BETTER', cap, wx, base, track)
    dS, _ = run(700, 'SPICE', cap, wx + wB + kern, base, track)
    pts = [(x0, yc), (x0 + 2 * s, yc - 6 * s), (x0 + 6 * s, yc + 6 * s), (x0 + 10 * s, yc - 6 * s), (x0 + 14 * s, yc + 6 * s), (x0 + 16 * s, yc), (end, yc)]
    trace = 'M' + ' L'.join(f'{num(x)} {num(y)}' for x, y in pts)
    W, H = end + rule / 2, yc + 6 * s + rule / 2 + rule / 2
    return {'w': W, 'h': H, 'better': dB, 'spice': dS, 'trace': trace, 'rule': rule}


def wordmark_svg(text=TEXT, accent=ORANGE):
    g = wordmark_geo()
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {num(g['w'])} {num(g['h'])}" role="img" aria-label="BetterSPICE">
<title>BetterSPICE</title>
<path d="{g['trace']}" stroke="{accent}" stroke-width="{g['rule']}" fill="none" stroke-linejoin="round" stroke-linecap="butt"/>
<path d="{g['better']}" fill="{text}"/>
<path d="{g['spice']}" fill="{accent}"/>
</svg>
'''


def ts_module():
    g = wordmark_geo()
    return ('// Generated by docs/readme/brand/make_brand.py: the BetterSPICE wordmark (Barlow outlines, the banner\'s lockup\n'
            '// without its card). BETTER takes the text colour, SPICE and the trace the accent, so it follows the theme.\n'
            f"export const WORDMARK = {{ w: {num(g['w'])}, h: {num(g['h'])}, rule: {g['rule']},\n"
            f"  trace: '{g['trace']}',\n  better: '{g['better']}',\n  spice: '{g['spice']}' }};\n")


def release_models(version):
    """The model count of this release from tools/release/facts.json (never typed here: the installer pictures must not go stale)."""
    import json
    facts = os.path.join(HERE, '..', '..', '..', 'tools', 'release', 'facts.json')
    with open(facts, encoding='utf-8') as fh:
        rel = json.load(fh)['releases'].get(version)
    if not rel:
        raise SystemExit(f'facts.json has no figures for {version}: run tools/release/version_sweep.py --facts-update --to {version}')
    return rel['models']


def installer_svgs(version, models):
    """NSIS header (150 x 57), app sidebar and Model Library sidebar (164 x 314) as SVG, rendered to BMP by render_bmp()."""
    g = wordmark_geo()
    def mark(x, y, w):
        k = w / g['w']
        return (f'<g transform="translate({num(x)} {num(y)}) scale({k:.5f})">'
                f'<path d="{g["trace"]}" stroke="{ORANGE}" stroke-width="{g["rule"]}" fill="none" stroke-linejoin="round"/>'
                f'<path d="{g["better"]}" fill="{TEXT}"/><path d="{g["spice"]}" fill="{ORANGE}"/></g>'), g['h'] * k
    hm, hh = mark(10, 0, 128)
    header = (f'<svg xmlns="http://www.w3.org/2000/svg" width="150" height="57" viewBox="0 0 150 57"><rect width="150" height="57" fill="{GROUND}"/>'
              f'{hm.replace("translate(10 0)", f"translate(10 {num((57 - hh) / 2)})")}</svg>')
    sm, sh = mark(14, 0, 136)
    d4, _ = run(600, f'VERSION {version}', 7.2, 14, 296, 0.14)

    def side(label, line1, line2):
        d1, _ = run(500, label, 6.4, 14, 160, 0.14)
        d2, _ = run(400, line1, 8.2, 14, 186, 0.0)
        d3, _ = run(400, line2, 8.2, 14, 202, 0.0)
        return (f'<svg xmlns="http://www.w3.org/2000/svg" width="164" height="314" viewBox="0 0 164 314"><rect width="164" height="314" fill="{GROUND}"/>'
               f'{sm.replace("translate(14 0)", "translate(14 70)")}'
               f'<path d="{d1}" fill="{DIM}"/><path d="{d2}" fill="#C8C8C8"/><path d="{d3}" fill="#C8C8C8"/>'
               f'<path d="M0 250 H164" stroke="{EDGE}" stroke-width="1"/><path d="{d4}" fill="{DIM}"/></svg>')

    return (header, side('LIVE CIRCUIT SIMULATOR', 'Checked against ngspice.', f'{models:,} vendor models.'),
            side('MODEL LIBRARY', f'{models:,} vendor models', 'ready for Simulate.'))


def render_bmp(svg, w, h, out):
    """SVG -> BMP: the QA browser draws it (render.mjs), Pillow writes the 24-bit BMP NSIS wants, exact size."""
    import subprocess, tempfile
    from PIL import Image
    tmp = tempfile.mkdtemp(dir='D:/BetterSPICE-temp')
    sv = os.path.join(tmp, 'p.svg'); png = os.path.join(tmp, 'p.png')
    open(sv, 'w', encoding='utf-8').write(svg)
    r = subprocess.run(['node', os.path.join(HERE, 'render.mjs'), sv, str(w), str(h), png], timeout=120, capture_output=True, text=True)
    if r.returncode: raise SystemExit(r.stderr[-800:])
    Image.open(png).convert('RGB').resize((w, h)).save(out, 'BMP')
    print('wrote', out)

if __name__ == '__main__':
    import sys, re
    write('betterspice-banner.svg', banner())
    for name, l, v in BADGES:
        write(name, badge(l, v))
    write('download.svg', button('DOWNLOAD BETTERSPICE'))
    write('betterspice-wordmark-on-dark.svg', wordmark_svg(TEXT, ORANGE))
    write('betterspice-wordmark-on-light.svg', wordmark_svg('#0D0D0D', ORANGE))
    ROOT = os.path.join(HERE, '..', '..', '..')
    os.makedirs(os.path.join(ROOT, 'ui', 'public', 'brand'), exist_ok=True)
    with open(os.path.join(ROOT, 'ui', 'public', 'brand', 'betterspice-banner.svg'), 'w', encoding='utf-8', newline='\n') as fh:
        fh.write(banner())   # the startup splash (ui/index.html)
    with open(os.path.join(ROOT, 'ui', 'src', 'shell', 'wordmark.ts'), 'w', encoding='utf-8', newline='\n') as fh:
        fh.write(ts_module())
    print('wrote ui/src/shell/wordmark.ts')
    if '--installer' in sys.argv:
        ver = re.search(r'\[workspace\.package\][^\[]*?version = "([^"]+)"', open(os.path.join(ROOT, 'Cargo.toml'), encoding='utf-8').read(), re.S).group(1)
        models = release_models(ver)
        hdr, side, model_side = installer_svgs(ver, models)
        write('installer-header.svg', hdr)
        write('installer-sidebar.svg', side)
        write('installer-model-sidebar.svg', model_side)
        inst = os.path.join(ROOT, 'src-tauri', 'installer')
        render_bmp(hdr, 150, 57, os.path.join(inst, 'header.bmp'))
        render_bmp(side, 164, 314, os.path.join(inst, 'sidebar.bmp'))
        render_bmp(model_side, 164, 314, os.path.join(inst, 'model-sidebar.bmp'))
        import json   # the stamp version_sweep.py reads: it cannot read the pictures themselves
        with open(os.path.join(inst, 'installer-images.json'), 'w', encoding='utf-8', newline='\n') as fh:
            json.dump({'version': ver, 'models': models}, fh)
            fh.write('\n')
