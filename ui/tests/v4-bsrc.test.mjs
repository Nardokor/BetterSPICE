// V4: the JS fallback's behavioural source (j6/bsrc.ts) is bs-engine's devices/bsrc.rs: the same grammar and precedence,
// ngspice-47's numbers (each value below was printed by the ngspice dll, ngbehavior=ltpsa, for `b1 n1 0 v=<expr>`), exact
// derivatives, and in a circuit the same answers as the closed forms bsrc.rs's tests check (tests/v4_bsrc.rs).
// Run: node --test ui/tests/v4-bsrc.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const { compileExpr, evalProg } = await vite.ssrLoadModule('/src/engine/js/j6/bsrc.ts');
const { JsEngine } = await vite.ssrLoadModule('/src/engine/js/JsEngine.ts');

const val = (s) => evalProg(compileExpr(s, 2, 0), [], 0, []);

test('numbers and precedence are ngspice-47 (ltpsa) ones', () => {
  const table = [
    ['-2^2', -4], ['2^-1', 0.5], ['(-8)^(1/3)', 0], ['(-2)^2', 4], ['(-2)^3', -8], ['(-2)^1.5', 0], ['2**3', 8], ['pow(-2,2)', 4], ['pow(0,-1)', 0],
    ['u(0)', 0.5], ['u(-1)', 0], ['uramp(-1)', 0], ['sgn(0)', 0], ['1>0?2:3', 2], ['2-1>0?5:6', 5], ['1/0', 1e32], ['-1/0', -1e32], ['0/0', 0],
    ['1/(-1e-40)', -1e32], ['1 && 0', 0], ['!2', 0], ['floor(-2.5)', -3], ['int(-2.7)', -2], ['nint(2.5)', 2], ['nint(3.5)', 4], ['nint(-2.5)', -2],
    ['2*-3^2', -18], ['-3^2*2', -18], ['1+2*3^2^0.5', 7], ['(1?2:3)+1', 3], ['1+(0?2:3)', 4], ['2>1==1', 1], ['limit(5,0,3)', 3], ['if(1,2,3)', 2],
    ['1--1', 2], ['ln(0)', -1e99], ['(-2)^2.00000000000001', 4], ['(-2)^2.00000000004', 4], ['(-2)^2.00000000005', 0], ['(-2)^4.00000000006', 0],
    ['(-2)^2.0000000001', 0], ['pwl(5, 0,0, 1,1, 2,3)', 9], ['tanh(1)', 0.7615942], ['1/(-1e-30)', -9.90099e29], ['expl(15)', 2.405209e6], ['expl(1000)', 1.186970e9], ['expl(14)', 1.202604e6],
  ];
  for (const [e, want] of table) {
    const got = val(e);
    assert.ok(Math.abs(got - want) <= 1e-6 * Math.max(Math.abs(want), 1), `${e}: ${got} (ngspice ${want})`);
  }
});

test('the derivatives are the slopes', () => {
  const exprs = ['exp(2*v(2,3))*v(3)', 'uramp(v(2,3))^1.5/2133.33', '(1+tanh(20*(v(2,3)-1.56)))/2', 'v(2)/v(3)', 'max(v(2),v(3))-min(v(2),2*v(3))',
    'pwl(v(2), -1,0, 0,1, 2,5)', 'ln(1+exp(3*v(2)))/sqrt(4+v(3)*v(3))', 'atan(v(2,3)/0.7)*pow(abs(v(3)),1.2)', 'v(2)>0.3 ? v(2)*v(2) : 3*v(3)', 'expl(9*v(2))', 'expl(30*v(3))*1e-6'];
  for (const e of exprs) {
    const p = compileExpr(e, 4, 0), nv = p.pins.length;
    for (const [a, b] of [[0.37, 1.21], [-0.8, 0.45], [1.9, -0.6], [0.05, 2.5]]) {
      const x = [a, b].slice(0, nv), g = new Array(nv).fill(0);
      evalProg(p, x, 0, g);
      for (let k = 0; k < nv; k++) {
        const h = 1e-6, xp = x.slice(), xm = x.slice(); xp[k] += h; xm[k] -= h;
        const d = (evalProg(p, xp, 0, new Array(nv).fill(0)) - evalProg(p, xm, 0, new Array(nv).fill(0))) / (2 * h);
        assert.ok(Math.abs(d - g[k]) <= 1e-5 * Math.max(Math.abs(d), 1), `${e} at ${x}: d/dx${k} ${g[k]} vs ${d}`);
      }
    }
  }
});

test('bad expressions are refused as bsrc.rs refuses them', () => {
  for (const e of ['', 'v(9)', 'foo(1)', '1 +', '2.5k', 'i(0)', 'max(1,2,3)', 'pwl(v(2), 1,0, 0,1)']) assert.throws(() => compileExpr(e, 4, 0), undefined, e);
  compileExpr('i(0)*2', 4, 1);
  assert.throws(() => compileExpr('v(2)', 4, 1));
});

/** parts: [id, type, params, [net names]]; every pin its own grid point and a label, net "0" a ground */
function doc(parts, sim = {}) {
  const P = [], L = [];
  parts.forEach(([id, type, p, nets], k) => {
    const pins = nets.map((_, j) => [8 * k, 4 * j]);
    P.push({ id, type, pins, p });
    nets.forEach((nt, j) => { if (nt === '0') P.push({ id: `G${k}_${j}`, type: 'gnd', pins: [pins[j]] }); else L.push({ name: nt, at: pins[j] }); });
  });
  return { bsc: 1, name: 't', parts: P, wires: [], labels: L, probes: [], sim: { dt: 1e-6, ...sim } };
}
function op(d) {
  const e = new JsEngine();
  assert.deepEqual(e.load(d).filter(x => x.severity === 'error'), []);
  return (name) => { const f = e.frame(); const l = d.labels.find(l => l.name === name); return f.nodeV[f.netOfPoint.get(l.at.join(','))]; };
}

test('in a circuit: a tube law at Kirchhoff, a sensed current, a linear expression', () => {
  const t = op(doc([['V1', 'vdc', { v: 50 }, ['IN', '0']], ['R1', 'res', { r: 10000 }, ['IN', 'A']], ['B1', 'bsrc', { out: 'i', expr: 'uramp(v(2,3))^1.5/2133.33' }, ['A', '0', 'A', '0']]]));
  const va = t('A'), ir = (50 - va) / 1e4, ib = Math.max(va, 0) ** 1.5 / 2133.33;
  assert.ok(va > 1 && va < 50, `${va}`);
  assert.ok(Math.abs(ir - ib) <= 1e-6 * ir, `R1 ${ir} tube ${ib}`);
  const h = op(doc([['V1', 'vdc', { v: 2 }, ['IN', '0']], ['R1', 'res', { r: 1000 }, ['IN', 'S']], ['H1', 'bsrc', { out: 'v', ns: 1, expr: '100*i(0)+tanh(i(0)*1000)' }, ['O', '0', 'S', '0']], ['RL', 'res', { r: 50 }, ['O', '0']]]));
  const i = 2 / 1000;
  assert.ok(Math.abs(h('O') - (100 * i + Math.tanh(i * 1000))) < 1e-9, `${h('O')}`);
  const g = op(doc([['V1', 'vdc', { v: 1.7 }, ['C', '0']], ['B1', 'bsrc', { out: 'i', expr: '1e-3*v(2,3)' }, ['O', '0', 'C', '0']], ['RL', 'res', { r: 1000 }, ['O', '0']]]));
  assert.ok(Math.abs(g('O') + 1.7) < 1e-9, `${g('O')}`);
});

// V7 (1.0.0): ngspice-47's B source knows the constants pi and e (the dll prints 17.0794684 for `V=2*pi*e`); the parser
// refused them ("`(` expected"), as bs-engine's did (tests/v7_signals.rs a_behavioural_source_reads_pi_and_e)
test('pi and e are the constants of ngspice', () => {
  assert.ok(Math.abs(val('2*pi*e') - 2 * Math.PI * Math.E) < 1e-12, String(val('2*pi*e')));
  assert.ok(Math.abs(val('PI + E^2 + exp(1)') - (Math.PI + Math.E * Math.E + Math.E)) < 1e-12);
  assert.ok(Math.abs(val('sin(pi/2)') - 1) < 1e-15);
});
