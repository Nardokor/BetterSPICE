// The web app's reader of the user's own model files (src/web/modelParse.ts): normal files, + continuation lines, comments, case,
// parameter expressions, encrypted blocks, malformed text and a 5 MB pathological line that must be read within a time bound.
// Run: node --test ui/tests/web-models-parse.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from './vite-server.mjs';
const here = path.dirname(fileURLToPath(import.meta.url));
const vite = await createServer({ root: path.join(here, '..'), appType: 'custom', logLevel: 'silent', server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
after(() => vite.close());
const P = await vite.ssrLoadModule('/src/web/modelParse.ts');

test('a plain file: models, a subcircuit and its nodes', () => {
  const r = P.parseModelFile([
    '* sample library', '.MODEL 1N4148 D (IS=2.52n RS=.568 N=1.752 CJO=4p M=.4 TT=20n BV=100 IBV=100u)',
    '.model Q2N3904 NPN(Is=6.7f Bf=416 Vaf=74)', '.subckt AMP1 in out vcc gnd', 'R1 in out 1k', '.ends AMP1', '',
  ].join('\n'));
  assert.equal(r.models.length, 2);
  assert.deepEqual(r.models[0], { name: '1N4148', type: 'D', params: r.models[0].params });
  assert.equal(r.models[0].params.is, '2.52n');
  assert.equal(r.models[0].params.rs, '.568');
  assert.equal(r.models[1].type, 'NPN');
  assert.equal(r.models[1].params.bf, '416');
  assert.deepEqual(r.subckts.map(s => [s.name, s.nodes.join(',')]), [['AMP1', 'in,out,vcc,gnd']]);
  assert.equal(r.encrypted, false);
  assert.equal(r.tooMany, false);
});

test('+ continuation lines, comments, upper and lower case, spaces around =', () => {
  const r = P.parseModelFile('.MODEL dx d\n+ is = 1e-14 ; comment here\n+ rs= 0.5 cjo =2p\n* a comment\n+ bv=60\n.SUBCKT  Opa  1 2\n+ 3 4  PARAMS: gain=10\n.ENDS\n');
  assert.equal(r.models.length, 1);
  assert.deepEqual({ ...r.models[0].params }, { is: '1e-14', rs: '0.5', cjo: '2p', bv: '60' });
  assert.deepEqual(r.subckts[0].nodes, ['1', '2', '3', '4']);
  assert.equal(r.subckts[0].name, 'Opa');
});

test('a subckt line with PARAMS: or name=value stops the node list; a model inside a subckt is marked', () => {
  const r = P.parseModelFile('.subckt reg in out gnd params: v=5 r=1k\n.model dloc d(is=1f)\n.ends\n.subckt two a b c=3\n.ends\n');
  assert.deepEqual(r.subckts.map(s => s.nodes), [['in', 'out', 'gnd'], ['a', 'b']]);
  assert.equal(r.models[0].in, 'reg');
});

test('parameter expressions and numbers', () => {
  assert.equal(P.spiceNumber('2.2u'), 2.2e-6);
  assert.equal(P.spiceNumber('1meg'), 1e6);
  assert.equal(P.spiceNumber('10pF'), 10e-12);
  assert.equal(P.spiceNumber('1e-14'), 1e-14);
  assert.equal(P.spiceNumber('-.5'), -0.5);
  assert.equal(P.spiceNumber('abc'), null);
  assert.equal(P.spiceNumber('1e'), 1);
  const g = { rb: '10', k: '{rb*2}' };
  assert.equal(P.evalParam('{2*(3+4)}'), 14);
  assert.equal(P.evalParam("'1k/4'"), 250);
  assert.equal(P.evalParam('{rb*k}', g), 200);
  assert.equal(P.evalParam('{2^3}'), 8);
  assert.equal(P.evalParam('{sqrt(16)+max(1,2)}'), 6);
  assert.equal(P.evalParam('{missing+1}', g), null);
  assert.equal(P.evalParam('{1/0}'), null);
  assert.equal(P.evalParam('{process.exit(1)}'), null);
  assert.equal(P.evalParam('{constructor}'), null);
  assert.equal(P.evalParam('{__proto__}', g), null);
  assert.equal(P.evalParam('{(((((((((((((((((((((((((((((((((((((((((((1)))))))))))))))))))))))))))))))))))))))))))}'), null);
  const r = P.parseModelFile('.param rb=2k scale=3\n.model q npn(bf={100*scale} rb={rb} re=oops ikf=1e-1)\n');
  const n = P.numericParams(r.models[0].params, r.globals);
  assert.equal(n.values.bf, 300);
  assert.equal(n.values.rb, 2000);
  assert.deepEqual(n.unresolved, ['re']);
});

// AT1: PSpice 23.1 reads `3.01789E-04A`, `1A`, `991.093a` without a scale (A is the ampere unit); ngspice reads `a` as atto.
// The desktop hands the text to ngspice with the ampere letters dropped, except the engineering-notation atto of a card
// with no unit letters (Vishay VGSOT05: IS = 991.093 A is no diode, 991.093 aA gives the datasheet's 0.94 V at 1 A).
test('ampere unit letters and the engineering-notation atto', () => {
  const r = P.parseModelFile([
    '.MODEL DMOD D(IS=3.01789428908089E-04A,N=1.12506549677918,BV=35V, IBV=0.40837541124234A)',
    '.model DF D IS=991.093a N=980.509m IKF=98.9938m BV=6.67797 TBV1=1a BV2=1T',
    '.model DU D(IS=5a BV=5V)',
  ].join('\n'));
  const [a, b, c] = r.models.map((m) => P.numericParams(m.params, r.globals).values);
  assert.equal(a.is, 3.01789428908089e-4);
  assert.equal(a.ibv, 0.40837541124234);
  assert.equal(a.bv, 35);
  assert.equal(b.is, 991.093e-18);
  assert.equal(b.tbv1, 1e-18);
  assert.equal(b.n, 0.980509);
  assert.equal(c.is, 5, 'a card with units (5V) writes amperes');
});

test('a name that is a self reference or a loop does not hang', () => {
  assert.equal(P.evalParam('{a}', { a: '{b}', b: '{a}' }), null);
});

test('encrypted markers, per file and per subcircuit', () => {
  const r = P.parseModelFile('* encrypted\n.SUBCKT AMP2 IN OUT\n$CDNENCSTART\nabcdef0123456789\n$CDNENCFINISH\n.ENDS\n.SUBCKT PLAIN A B\nR1 A B 1\n.ENDS\n');
  assert.equal(r.encrypted, true);
  assert.equal(r.subckts.find(s => s.name === 'AMP2').encrypted, true);
  assert.equal(r.subckts.find(s => s.name === 'PLAIN').encrypted, undefined);
  assert.equal(P.parseModelFile('.subckt x a b\n*$ENCRYPTED\n.ends\n').encrypted, true);
  assert.equal(P.parseModelFile('.subckt x a b\n`protect begin_protected\n.ends\n').encrypted, true);
  assert.equal(P.parseModelFile('* not an encrypted file really\n.model d1 d(is=1f)\n').encrypted, false);
});

test('malformed text gives what it can and never throws', () => {
  const bad = ['.model', '.model x', '.model = =', '.subckt', '.subckt =', '.model a b c = = =', '.param =', '+ stray', '(((((', '.model m d(is={1', '.model m d(is=\'1', '\u0000\u0001\u0002', '.model a d(' + 'x='.repeat(3000) + ')'];
  for (const t of bad) assert.doesNotThrow(() => P.parseModelFile(t), t.slice(0, 30));
  const r = P.parseModelFile('.model good d(is=1f)\n.model\n.subckt\n.model alsogood npn(bf=100)\n');
  assert.deepEqual(r.models.map(m => m.name), ['good', 'alsogood']);
  assert.equal(P.parseModelFile('').models.length, 0);
  assert.equal(P.parseModelFile('\r\n\r\n.MODEL X D(IS=1f)\r\n').models.length, 1);
  assert.equal(P.parseModelFile('﻿.MODEL X D(IS=1f)\n').models.length, 1);
});

test('more than 2000 cards: the read stops and says so', () => {
  let t = '';
  for (let i = 0; i < 2100; i++) t += `.model d${i} d(is=1f)\n`;
  const r = P.parseModelFile(t);
  assert.equal(r.tooMany, true);
  assert.ok(r.models.length <= 2001);
  let u = '';
  for (let i = 0; i < 2000; i++) u += `.model d${i} d(is=1f)\n`;
  assert.equal(P.parseModelFile(u).tooMany, false);
});

test('a 5 MB line is cut and read in well under a second; so are other hostile shapes', () => {
  const big = 5 * 1024 * 1024;
  const shapes = {
    'one 5 MB model line': '.model D1 D(' + 'is=1e-14 '.repeat(Math.ceil(big / 9)) + ')\n.model after d(is=1f)\n',
    'a 5 MB comment line': '*' + 'x'.repeat(big) + '\n.model after d(is=1f)\n',
    'a 5 MB line of spaces': ' '.repeat(big) + '\n.model after d(is=1f)\n',
    'a 5 MB token with no spaces': '.model ' + 'a'.repeat(big) + ' d\n.model after d(is=1f)\n',
    'a 5 MB brace that never closes': '.model m d(is={' + '('.repeat(big) + '\n.model after d(is=1f)\n',
    '1 MB of continuation lines': '.model m d\n' + '+ is=1 \n'.repeat(130000) + '.model after d(is=1f)\n',
    'half a million blank lines': '\n'.repeat(500000) + '.model after d(is=1f)\n',
    '5 MB of + only': '+'.repeat(big) + '\n.model after d(is=1f)\n',
    'a 5 MB expression': '.param p={' + '1+'.repeat(big / 2) + '1}\n.model after d(is={p})\n',
    '5 MB of dollar signs': '$'.repeat(big) + '\n.model after d(is=1f)\n',
  };
  for (const [name, text] of Object.entries(shapes)) {
    const t0 = performance.now();
    const r = P.parseModelFile(text);
    const ms = performance.now() - t0;
    console.log(`  ${name}: ${ms.toFixed(0)} ms, ${r.models.length} models, long lines ${r.longLines}, timed out ${r.timedOut}`);
    assert.ok(ms < 1000, `${name} took ${ms} ms`);
    assert.equal(r.timedOut, false, name);
    if (!/continuation/.test(name)) assert.ok(r.models.some(m => m.name === 'after'), `${name}: the card after it is still read`);
  }
  const t0 = performance.now();
  assert.equal(P.evalParam('{' + '1+'.repeat(200000) + '1}'), null);
  assert.ok(performance.now() - t0 < 200);
});

test('a 20 MB normal file is read inside the deadline', () => {
  const line = '.model D1N4148 D (IS=2.52n RS=.568 N=1.752 CJO=4p M=.4 TT=20n BV=100 IBV=100u)\n* padding padding padding padding padding padding padding padding\n';
  const t = line.repeat(Math.floor(20 * 1024 * 1024 / line.length));
  const t0 = performance.now();
  const r = P.parseModelFile(t);
  const ms = performance.now() - t0;
  console.log(`  20 MB: ${ms.toFixed(0)} ms, tooMany ${r.tooMany}, lines ${r.lines}`);
  assert.equal(r.tooMany, true);
  assert.ok(ms < 3000);
});

test('a 20 MB file of mostly comments with a few cards is read whole', () => {
  const pad = '* padding padding padding padding padding padding padding padding padding\n';
  const half = pad.repeat(Math.floor(10 * 1024 * 1024 / pad.length));
  const t = half + '.model a d(is=1f)\n.subckt s 1 2\n.ends\n' + half + '.model b npn(bf=100)\n';
  const t0 = performance.now();
  const r = P.parseModelFile(t);
  const ms = performance.now() - t0;
  console.log(`  20 MB of comments: ${ms.toFixed(0)} ms, ${r.models.length} models, ${r.subckts.length} subckts`);
  assert.equal(r.models.length, 2);
  assert.equal(r.subckts.length, 1);
  assert.ok(ms < 3000);
});
