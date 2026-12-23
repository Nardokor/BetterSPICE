// "My models" (src/web/userModelCards.ts): which .MODEL cards become engine parts, with what parameters, and which are refused with a reason.
// Run: node --test ui/tests/web-models-cards.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const P = await vite.ssrLoadModule('/src/web/modelParse.ts');
const U = await vite.ssrLoadModule('/src/web/userModels.ts');
const C = await vite.ssrLoadModule('/src/web/userModelCards.ts');

/** The first model card of `text` as a library entry. */
function entry(text, name) {
  const r = P.parseModelFile(text);
  const file = { id: 'f:x', name: 'x.lib', size: text.length, hash: 'x', kind: 'file', added: 0, encrypted: r.encrypted, subckts: r.subckts, models: r.models, globals: { ...r.globals }, notes: [] };
  U.userFiles.value = [file];
  return U.userEntries.value.find(e => e.name === name);
}

test('a diode card: the engine type, the card numbers under their ngspice names, parameters it does not read are listed', () => {
  const p = C.cardPlan(entry('.MODEL D1 D(IS=2.52n RS=.568 N=1.752 CJO=4p M=.4 TT=20n BV=100 IBV=100u MFG=Acme Vceo=40)', 'D1'));
  assert.equal(p.ok, true);
  assert.equal(p.type, 'diode');
  assert.equal(p.params.is, 2.52e-9);
  assert.equal(p.params.rs, 0.568);
  assert.equal(p.params.n, 1.752);
  assert.equal(p.params.cjo, 4e-12);
  assert.equal(p.params.ibv, 1e-4);
  assert.equal(p.params.mfg, undefined);
  assert.deepEqual([...p.ignored].sort(), ['mfg', 'vceo']);
  // what the card does not set is cleared so the engine uses its own default, as ngspice does
  assert.equal(p.params.kf, null);
  assert.equal(p.params.vj, null);
});

test('bipolar, JFET and MOSFET cards', () => {
  assert.equal(C.cardPlan(entry('.model Q npn(is=6.7f bf=416 vaf=74)', 'Q')).type, 'npn');
  assert.equal(C.cardPlan(entry('.model Q pnp(is=1f bf=100)', 'Q')).type, 'pnp');
  const j = C.cardPlan(entry('.model J njf(vto=-2 beta=1m lambda=2m)', 'J'));
  assert.equal(j.type, 'njf'); assert.equal(j.params.vto, -2); assert.equal(j.params.beta, 1e-3);
  assert.equal(C.cardPlan(entry('.model J pjf(vto=2 beta=1m)', 'J')).type, 'pjf');
  const m = C.cardPlan(entry('.model M nmos(level=3 vto=0.7 kp=50u tox=20n)', 'M'));
  assert.equal(m.type, 'nmos'); assert.equal(m.level, 3); assert.equal(m.params.level, 3); assert.equal(m.params.vto, 0.7);
  assert.equal(C.cardPlan(entry('.model M pmos(vto=-0.7 kp=20u)', 'M')).type, 'pmos');
  const v = C.cardPlan(entry('.model V VDMOS(Vto=3 Kp=20 Rd=10m pchan)', 'V'));
  assert.equal(v.type, 'pmos'); assert.equal(v.variant, 'power'); assert.equal(v.params.vdmos, 1);
  assert.equal(C.cardPlan(entry('.model V VDMOS(Vto=3 Kp=20)', 'V')).type, 'nmos');
});

test('expressions and .param values reach the part as numbers', () => {
  const p = C.cardPlan(entry('.param k=2\n.model Q npn(is={1f*k} bf={100*k} rb=oops)', 'Q'));
  assert.equal(p.params.is, 2e-15); assert.equal(p.params.bf, 200);
  assert.deepEqual(p.unresolved, ['rb']);
});

test('cards the engine does not have are refused with a reason, never replaced by a generic device', () => {
  for (const [text, re] of [
    ['.model M nmos(level=14 vto=.5)', /MOSFET level 14.*levels 1, 2 and 3 only/],
    ['.model M nmos(level=54)', /level 54/],
    ['.model Q npn(level=4)', /Bipolar level 4/],
    ['.model D d(level=3)', /Diode level 3/],
    ['.model S sw(vt=1 vh=0.1 ron=1 roff=1meg)', /SW cards are not in the built-in engine/],
    ['.model C ltra(r=1)', /LTRA cards/],
  ]) {
    const p = C.cardPlan(entry(text, text.split(/\s+/)[1]));
    assert.equal(p.ok, false, text);
    assert.match(p.reason, re, text);
    assert.match(p.reason, /desktop app/, text);
  }
});

test('the status line of an entry: runs, stored, encrypted, refused', () => {
  assert.equal(C.entryStatus(entry('.model D1 d(is=1f)', 'D1')).kind, 'ok');
  assert.equal(C.entryStatus(entry('.subckt A in out\nR1 in out 1\n.ends', 'A')).kind, 'stored');
  assert.equal(C.entryStatus(entry('.subckt A in out\n$CDNENCSTART\nxx\n.ends', 'A')).kind, 'enc');
  assert.equal(C.entryStatus(entry('.model M nmos(level=14)', 'M')).kind, 'no');
});

test('a placed part remembers its file and name in one string, and the notices follow it', () => {
  const part = id => ({ id, type: 'subckt', pins: [[0, 0]], p: { userModel: 'sub|amp.sub|AMP1' } });
  assert.deepEqual(C.refOf(part('X1')), { kind: 'sub', file: 'amp.sub', name: 'AMP1' });
  assert.equal(C.refOf({ id: 'R1', type: 'res', pins: [], p: { r: 1 } }), null);
  assert.equal(C.refOf({ id: 'R1', type: 'res', pins: [], p: { userModel: 'garbage' } }), null);
  U.userFiles.value = [];
  const ds = C.userModelNotices([part('X1'), { id: 'D1', type: 'diode', pins: [], p: { userModel: 'card|d.lib|D1' } }]);
  assert.equal(ds.length, 1);
  assert.equal(ds[0].code, 'W_WEB_USERSUB');
  assert.match(ds[0].message, /does not run in the browser yet/);
  assert.match(ds[0].message, /not in this browser/);
  const enc = C.userModelNotices([{ id: 'X2', type: 'subckt', pins: [[0, 0]], p: { userModel: 'enc|v.lib|AMP2' } }]);
  assert.equal(enc[0].code, 'W_WEB_ENCRYPTED');
  assert.match(enc[0].message, /encrypted PSpice model\. It only runs in the desktop app/);
  assert.equal(C.userModelParts([part('X1'), { id: 'R1', type: 'res', pins: [], p: {} }]).length, 1);
});
