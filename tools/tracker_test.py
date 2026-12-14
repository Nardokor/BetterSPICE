#!/usr/bin/env python3
"""Tests of tools/tracker.py on a small tracker file of its own (TRACKER_FILE), never the real one.

Run: python -I tools/tracker_test.py
"""
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TRACKER = os.path.join(HERE, 'tracker.py')


def fixture():
    item = lambda iid, **kw: dict({'id': iid, 'phase': '1', 'lane': 'C', 'title': f'Item {iid}', 'tags': [], 'audit': [],
                                   'release': None, 'plan': [1, 1], 'needs': [], 'status': 'todo', 'agent': None, 'agents': [],
                                   'runs_used': 0, 'proof': {'text': 'x', 'before': 'pending', 'after': 'pending', 'test': None,
                                                             'reason': None},
                                   'commits': [], 'started_at': None, 'done_at': None, 'note': None, 'left': None,
                                   'left_by': None, 'left_at': None, 'waits': [], 'updated_at': None}, **kw)
    return {
        'schema': 1,
        'meta': {'title': 'Test plan', 'start_date': None, 'days': 14, 'runs_planned': '2', 'runs_used': 0,
                 'created': '2026-12-05T10:00:00+01:00', 'updated': '2026-12-05T10:00:00+01:00', 'updated_by': 'test'},
        'items': [item('1.1'), item('1.2'), item('0.1', no_code=True), item('0.3', children=['Q1', 'Q2']),
                  item('Q1', parent='0.3'), item('Q2', parent='0.3')],
        'decisions': [{'id': 'D1', 'title': 't', 'rec': 'r', 'state': 'open', 'answer': None, 'at': None, 'by': None, 'blocks': []}],
        'rules': [{'id': 'RL-1.01', 'group': 'brief', 'state': 'open', 'via': None, 'note': None, 'at': None, 'by': None}],
        'security': [{'id': 'S-1', 'line': 'one line', 'state': 'todo'}],
        'activity': [{'t': '2026-12-05T10:00:00+01:00', 'who': 'test', 'item': None, 'kind': 'created', 'text': 'created'}],
        'notes': [],
        'schedule': [{'day': 1, 'H': ['night run']}, {'day': 2, 'H': []}],
        'phases': [{'id': '0', 'name': 'Now'}, {'id': '1', 'name': 'Trust'}],
        'lanes': [{'id': 'A', 'name': 'Security'}, {'id': 'C', 'name': 'Accuracy'}],
        'releases': [{'id': '1.1.0', 'state': 'open'}, {'id': '1.2.0', 'state': 'open'}, {'id': 'later', 'state': 'open'}],
    }


class _Base(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix='tracker-test-')
        self.file = os.path.join(self.dir, 'tracker.json')
        with open(self.file, 'w', encoding='utf-8') as f:
            json.dump(fixture(), f)

    def run_t(self, *args):
        env = dict(os.environ, TRACKER_FILE=self.file)
        r = subprocess.run([sys.executable, TRACKER, *args], capture_output=True, text=True, env=env, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def data(self):
        with open(self.file, encoding='utf-8') as f:
            return json.load(f)

    def edit(self, fn):
        D = self.data()
        fn(D)
        with open(self.file, 'w', encoding='utf-8') as f:
            json.dump(D, f)

    def setitem(self, iid, **kw):
        self.edit(lambda D: next(i for i in D['items'] if i['id'] == iid).update(kw))

    def it(self, iid):
        return next(i for i in self.data()['items'] if i['id'] == iid)


class TrackerTest(_Base):
    def test_flow_and_done_rules(self):
        self.assertEqual(self.run_t('start', '1.1', '--agent', 'A1')[0], 0)
        self.assertEqual(self.it('1.1')['status'], 'doing')
        code, out = self.run_t('done', '1.1', '--agent', 'A1')
        self.assertEqual(code, 1, out)  # no proof, no commit
        self.assertIn('fail before', out)
        self.run_t('proof', '1.1', '--agent', 'A1', '--before', 'pass', '--after', 'pass', '--test', 't1')
        code, out = self.run_t('done', '1.1', '--agent', 'A1')
        self.assertEqual(code, 1, out)  # a check that passed before proves nothing
        self.assertEqual(self.run_t('proof', '1.1', '--agent', 'A1', '--before', 'none', '--after', 'pass', '--test', 't1')[0], 2)
        self.run_t('proof', '1.1', '--agent', 'A1', '--before', 'fail', '--after', 'pass', '--test', 't1')
        self.assertEqual(self.it('1.1')['status'], 'proving')
        code, out = self.run_t('done', '1.1', '--agent', 'A1')
        self.assertEqual(code, 1, out)
        self.assertIn('no commit', out)
        self.assertEqual(self.run_t('commit', '1.1', 'abc1234def', '--agent', 'A1')[0], 0)
        self.assertEqual(self.run_t('done', '1.1', '--agent', 'A1')[0], 0)
        i = self.it('1.1')
        self.assertEqual((i['status'], i['commits']), ('done', ['abc1234de']))
        kinds = [e['kind'] for e in self.data()['activity'] if e['item'] == '1.1']
        self.assertEqual(sorted(kinds), sorted(['start', 'proof', 'proof', 'commit', 'done']))
        self.assertTrue(os.path.exists(os.path.join(self.dir, 'tracker.js')))

    def test_no_code_item_and_umbrella(self):
        self.run_t('start', '0.1', '--agent', 'A2')
        self.run_t('proof', '0.1', '--agent', 'A2', '--before', 'none', '--reason', 'nothing to fail', '--after', 'pass', '--test', 'read')
        self.assertEqual(self.run_t('done', '0.1', '--agent', 'A2')[0], 1)
        self.assertEqual(self.run_t('done', '0.1', '--agent', 'A2', '--no-commit', 'owner reading only')[0], 0)
        self.assertEqual(self.run_t('progress', '0.3', '--agent', 'A2', '--note', 'x')[0], 1)  # the umbrella follows its children
        self.assertEqual(self.run_t('start', '0.3', '--agent', 'A2')[0], 0)  # starts each quick win
        self.assertEqual((self.it('Q1')['status'], self.it('Q2')['status']), ('doing', 'doing'))
        self.run_t('start', 'q1', '--agent', 'A2')
        self.assertEqual(self.it('0.3')['status'], 'doing')

    def test_start_is_idempotent_and_needs_agent(self):
        self.assertEqual(self.run_t('start', '1.2')[0], 2)
        self.run_t('start', '1.2', '--agent', 'A3')
        self.run_t('start', '1.2', '--agent', 'A3', '--auto')
        starts = [e for e in self.data()['activity'] if e['kind'] == 'start']
        self.assertEqual(len(starts), 1)
        self.assertEqual(self.data()['meta']['runs_used'], 1)
        self.assertEqual(self.run_t('start', '9.9', '--agent', 'A3')[0], 4)

    def test_check_agent(self):
        self.run_t('start', '1.1', '--agent', 'A4')
        code, out = self.run_t('check-agent', 'A4', '--items', '1.1')
        self.assertEqual(code, 1, out)
        self.assertIn('nothing recorded', out)
        self.run_t('progress', '1.1', '--agent', 'A4', '--note', 'half way')
        code, out = self.run_t('check-agent', 'A4', '--items', '1.1')
        self.assertEqual(code, 1, out)
        self.assertIn('still In progress', out)
        self.run_t('progress', '1.1', '--agent', 'A4', '--note', 'half way', '--left', 'the second case')
        self.assertEqual(self.run_t('check-agent', 'A4', '--items', '1.1')[0], 0)
        code, out = self.run_t('check-agent', 'A4', '--items', '1.1', '--commits', 'feedbeef12')
        self.assertEqual(code, 1, out)
        self.assertIn('commit feedbeef1', out)
        self.run_t('commit', '1.1', 'feedbeef12', '--agent', 'A4')
        self.assertEqual(self.run_t('check-agent', 'A4', '--items', '1.1', '--commits', 'feedbeef12')[0], 0)
        # another agent's entries do not count for A5
        self.run_t('start', '1.2', '--agent', 'A5')
        self.run_t('block', '1.2', '--agent', 'A4', '--waits', 'D1', '--note', 'x')
        self.assertEqual(self.run_t('check-agent', 'A5', '--items', '1.2')[0], 1)

    def test_waiting_is_not_blocked(self):
        # Waiting (blue) goes on later by itself; Blocked (red) cannot go on until fixed or decided
        self.run_t('wait', '1.1', '--agent', 'L', '--waits', '1.2', '--note', 'after 1.2')
        self.run_t('block', '1.2', '--agent', 'L', '--waits', 'D1', '--note', 'needs D1')
        st = {i['id']: i['status'] for i in self.data()['items']}
        self.assertEqual((st['1.1'], st['1.2']), ('waiting', 'blocked'))
        code, out = self.run_t('status')
        self.assertIn('1 waiting, 1 blocked', out)
        self.run_t('unblock', '1.1', '--agent', 'L')
        self.assertEqual(next(i for i in self.data()['items'] if i['id'] == '1.1')['status'], 'todo')

    def test_plan_moves_an_item_to_other_waves(self):
        self.assertEqual(self.run_t('plan', '1.1', '3', '4', '--agent', 'L')[0], 0)
        self.assertEqual(next(i for i in self.data()['items'] if i['id'] == '1.1')['plan'], [3, 4])
        self.assertNotEqual(self.run_t('plan', '1.1', '4', '3', '--agent', 'L')[0], 0)
        self.assertNotEqual(self.run_t('plan', '1.1', '0', '1', '--agent', 'L')[0], 0)

    def test_wave_rename(self):
        D = self.data(); D['meta']['waves'] = [{'n': 1, 'name': 'One', 'hours': 3, 'started_at': None, 'closed_at': None}]
        with open(self.file, 'w', encoding='utf-8') as f:
            f.write(json.dumps(D))
        self.assertNotEqual(self.run_t('wave', 'rename', '1', '--agent', 'L')[0], 0)
        self.assertEqual(self.run_t('wave', 'rename', '1', '--agent', 'L', '--name', 'New name')[0], 0)
        self.assertEqual(next(w for w in self.data()['meta']['waves'] if w['n'] == 1)['name'], 'New name')

    def test_add_step_with_parent(self):
        base = ['--title', 'step', '--what', 'w', '--phase', '0', '--lane', 'A', '--wave', '3',
                '--release', '1.2.0', '--tier', 'sonnet', '--proof', 'p', '--agent', 'L']
        self.assertEqual(self.run_t('add', 'F1', *base, '--parent', '1.1')[0], 0)
        self.assertEqual(next(i for i in self.data()['items'] if i['id'] == 'F1')['parent'], '1.1')
        self.assertNotEqual(self.run_t('add', 'F2', *base, '--parent', 'F1')[0], 0)   # a step is not a parent
        self.assertNotEqual(self.run_t('add', 'F3', *base, '--parent', '9.9')[0], 0)  # unknown parent

    def test_decision_rule_lead_plan(self):
        self.assertEqual(self.run_t('decision', 'd1', '--state', 'decided')[0], 2)
        self.assertEqual(self.run_t('decision', 'D1', '--state', 'decided', '--answer', '(a)', '--by', 'owner')[0], 0)
        self.assertEqual(self.run_t('rule', '1.01', '--state', 'adopted')[0], 0)
        self.assertEqual(self.run_t('lead', 's-1', '--state', 'doing')[0], 0)
        self.assertEqual(self.run_t('plan-start', '2026-12-07')[0], 0)
        self.assertEqual(self.run_t('release', '1.2', '2.0')[0], 2)
        D = self.data()
        self.assertEqual((D['decisions'][0]['state'], D['rules'][0]['state'], D['security'][0]['state'], D['meta']['start_date']),
                         ('decided', 'adopted', 'doing', '2026-12-07'))

    def test_wave_add(self):
        D = self.data(); D['meta']['waves'] = [{'n': 1, 'name': 'One', 'hours': 3, 'started_at': None, 'closed_at': None}]
        with open(self.file, 'w', encoding='utf-8') as f:
            f.write(json.dumps(D))
        n = 1
        self.assertEqual(self.run_t('wave', 'add', str(n + 2), '--name', 'skip')[0], 1)
        self.assertEqual(self.run_t('wave', 'add', str(n + 1))[0], 1)
        self.assertEqual(self.run_t('wave', 'add', str(n + 1), '--name', 'Release 1.3.0')[0], 0)
        w = self.data()['meta']['waves'][-1]
        self.assertEqual((w['n'], w['name'], w.get('started_at')), (n + 1, 'Release 1.3.0', None))
        self.assertEqual(self.run_t('wave', 'add', str(n + 1), '--name', 'again')[0], 1)

    def test_release_add(self):
        # a release the plan does not have is refused, then added before "later", then usable
        self.assertEqual(self.run_t('release', '1.2', '1.3.0')[0], 2)
        self.assertEqual(self.run_t('release-add', '1.3.1')[0], 2)          # patch releases are not plan releases
        self.assertEqual(self.run_t('release-add', '1.3.0', '--note', 'models')[0], 0)
        self.assertEqual(self.run_t('release-add', '1.3.0')[0], 1)          # exists
        self.assertEqual([r['id'] for r in self.data()['releases']], ['1.1.0', '1.2.0', '1.3.0', 'later'])
        self.assertEqual(self.run_t('release', '1.2', '1.3.0')[0], 0)
        self.assertEqual(self.it('1.2')['release'], '1.3.0')
        self.assertEqual(self.run_t('release-set', '9.9.0', '--state', 'shipped')[0], 4)
        self.assertEqual(self.run_t('release-set', '1.2.0', '--state', 'shipped', '--date', '2026-12-13')[0], 0)
        r = next(x for x in self.data()['releases'] if x['id'] == '1.2.0')
        self.assertEqual((r['state'], r['shipped_at']), ('shipped', '2026-12-13'))
        self.assertEqual(self.run_t('release-set', '1.2.0', '--state', 'open')[0], 0)
        self.assertNotIn('shipped_at', next(x for x in self.data()['releases'] if x['id'] == '1.2.0'))

    def test_add_item(self):
        base = ['--title', 'Mac ngspice', '--what', 'w', '--phase', '0', '--lane', 'A', '--wave', '3',
                '--release', '1.1.0', '--tier', 'opus', '--proof', 'p']
        self.assertEqual(self.run_t('add', 'u1', *base, '--source', 'user report')[0], 0)
        u = self.it('U1')
        self.assertEqual((u['status'], u['plan'], u['release'], u['source']), ('todo', [3, 3], '1.1.0', 'user report'))
        self.assertEqual(self.run_t('add', 'U1', *base)[0], 1)  # exists
        bad_phase = list(base); bad_phase[bad_phase.index('--phase') + 1] = '9'
        self.assertEqual(self.run_t('add', 'U2', *bad_phase)[0], 4)
        self.assertEqual(self.run_t('add', 'U3', *base, '--needs', 'ZZ9')[0], 4)
        self.assertEqual(self.run_t('add', 'U4', *[x if x != '1.1.0' else '1.0.1' for x in base])[0], 2)
        self.assertEqual(self.run_t('start', 'u1', '--agent', 'X')[0], 0)

    def test_jobs(self):
        self.assertEqual(self.run_t('job', 'set', 'night run', '--state', 'doing')[0], 0)
        self.assertEqual(self.data()['meta']['jobs']['night run']['state'], 'doing')
        self.assertEqual(self.run_t('job', 'set', 'night run', '--state', 'running')[0], 2)
        self.assertEqual(self.run_t('job', 'set', 'no such job', '--state', 'done')[0], 4)
        self.assertEqual(self.run_t('job', 'add', 'second run')[0], 2)  # no --day
        self.assertEqual(self.run_t('job', 'add', 'second run', '--day', '2')[0], 0)
        self.assertEqual(self.data()['schedule'][1]['H'], ['second run'])
        self.assertEqual(self.run_t('job', 'add', 'second run', '--day', '2')[0], 1)  # exists
        self.assertEqual(self.run_t('job', 'remove', 'night run')[0], 0)
        self.assertEqual(self.data()['schedule'][0]['H'], [])
        self.assertNotIn('night run', self.data()['meta']['jobs'])

    def test_waves_and_tiers(self):
        F = self.file
        D = self.data(); D['meta']['waves'] = [{'n': 1, 'name': 'One', 'hours': 3, 'started_at': None, 'closed_at': None}]
        with open(F, 'w', encoding='utf-8') as f:
            f.write(json.dumps(D))
        self.assertEqual(self.run_t('wave', 'close', '1')[0], 1)
        self.assertEqual(self.run_t('wave', 'open', '9')[0], 4)
        self.assertEqual(self.run_t('wave', 'open', '1')[0], 0)
        self.assertEqual(self.run_t('wave', 'close', '1', '--note', 'ok')[0], 0)
        w = self.data()['meta']['waves'][0]
        self.assertTrue(w['started_at'] and w['closed_at'] and self.data()['meta']['start_date'])
        self.assertEqual(self.run_t('tier', '1.1', 'gpt')[0], 2)
        self.assertEqual(self.run_t('tier', '1.1', 'haiku')[0], 0)
        rc, out = self.run_t('tier', '1.1', 'sonnet', '--note', 'first try failed review')
        self.assertIn('escalated', out)
        self.assertEqual(self.it('1.1')['tier'], 'sonnet')

    def test_parallel_writers_lose_nothing(self):
        errs = []

        def worker(n):
            code, out = self.run_t('note', '-', '--agent', f'W{n}', '--note', f'note {n}')
            if code:
                errs.append(out)
        ts = [threading.Thread(target=worker, args=(n,)) for n in range(8)]
        [t.start() for t in ts]
        [t.join() for t in ts]
        self.assertEqual(errs, [])
        self.assertEqual(len(self.data()['notes']), 8)

    def test_stale_lock_is_taken_over(self):
        lock = self.file + '.lock'
        with open(lock, 'w') as f:
            f.write('dead')
        old = time.time() - 60
        os.utime(lock, (old, old))
        self.assertEqual(self.run_t('note', '-', '--agent', 'A6', '--note', 'after a stale lock')[0], 0)
        self.assertFalse(os.path.exists(lock))


class PlanTest(_Base):
    """Plan check, ready list, writes and decision authority. Each test plants one fault on a TRACKER_FILE copy."""

    def test_check_clean_copy_passes(self):
        code, out = self.run_t('check')
        self.assertEqual(code, 0, out)
        self.assertIn('Longest chain', out)
        self.assertIn('wave 1', out)

    def test_check_dangling_need(self):
        self.setitem('1.2', needs=['9.9'])
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('1.2', out)
        self.assertIn('9.9', out)

    def test_check_external_need_is_not_dangling(self):
        self.setitem('1.2', needs=['ext:mockup approval'])
        self.assertEqual(self.run_t('check')[0], 0)

    def test_check_cycle(self):
        self.setitem('1.1', needs=['1.2'])
        self.setitem('1.2', needs=['1.1'])
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('cycle', out)
        self.assertIn('1.1', out)

    def test_check_wave_order(self):
        self.setitem('1.1', plan=[2, 2])
        self.setitem('1.2', plan=[1, 1], needs=['1.1'])
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('1.2', out)
        self.assertIn('wave', out)

    def test_check_no_proof_text(self):
        D = self.data()
        next(i for i in D['items'] if i['id'] == '1.2')['proof']['text'] = ''
        with open(self.file, 'w', encoding='utf-8') as f:
            json.dump(D, f)
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('proof', out)

    def test_check_decision_that_does_not_exist(self):
        self.setitem('1.2', needs=['D9'])
        self.edit(lambda D: D['decisions'][0].update(blocks=['7.7']))
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('D9', out)
        self.assertIn('7.7', out)

    def test_check_overlapping_writes(self):
        self.setitem('1.1', writes=['crates/a/**'])
        self.setitem('1.2', writes=['crates/a/src/x.rs'])
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('1.1', out)
        self.assertIn('1.2', out)
        self.assertIn('overlap', out)
        self.setitem('1.2', writes=['crates/b/**'])
        self.assertEqual(self.run_t('check')[0], 0)
        self.setitem('1.2', writes=['crates/a/src/x.rs'], plan=[2, 2])  # another wave: no conflict
        self.assertEqual(self.run_t('check')[0], 0)

    def test_ready_list(self):
        self.setitem('1.1', plan=[1, 1], writes=['crates/a/**'], status='doing', agent='A1')
        self.setitem('1.2', writes=['crates/a/x.rs'], plan=[2, 2])
        self.setitem('0.1', needs=['D1'])
        self.setitem('Q1', needs=['1.1'])
        code, out = self.run_t('ready')
        self.assertEqual(code, 0, out)
        ready = [l.split()[0] for l in out.splitlines() if l.strip() and not l.startswith(' ')]
        self.assertNotIn('1.1', ready)  # in progress
        self.assertNotIn('1.2', ready)  # overlaps the in-progress 1.1
        self.assertNotIn('0.1', ready)  # waits for an open decision
        self.assertNotIn('Q1', ready)   # needs 1.1, not Done
        self.assertIn('Q2', ready)
        self.assertEqual(self.run_t('ready', '--wave', '2')[0], 0)
        self.assertNotIn('Q2', self.run_t('ready', '--wave', '2')[1])
        self.run_t('decision', 'D1', '--state', 'decided', '--answer', 'x', '--by', 'owner')
        self.assertIn('0.1', self.run_t('ready')[1])

    def test_writes_command(self):
        self.assertEqual(self.run_t('writes', '1.1', '--add', 'a/**', '--add', 'b/x.rs')[0], 0)
        self.assertEqual(self.it('1.1')['writes'], ['a/**', 'b/x.rs'])
        self.assertEqual(self.run_t('writes', '1.1', '--add', 'a/**')[0], 0)  # no duplicate
        self.assertEqual(self.it('1.1')['writes'], ['a/**', 'b/x.rs'])
        self.assertEqual(self.run_t('writes', '1.1', '--add', 'a/**', '--remove')[0], 0)
        self.assertEqual(self.it('1.1')['writes'], ['b/x.rs'])
        self.assertEqual(self.run_t('writes', '9.9', '--add', 'a')[0], 4)
        self.assertEqual(self.run_t('writes', '0.3', '--add', 'a')[0], 1)  # umbrella

    def test_needs_command(self):
        self.assertEqual(self.run_t('needs', '1.2', '--add', '1.1')[0], 0)
        self.assertEqual(self.it('1.2')['needs'], ['1.1'])
        self.assertEqual(self.run_t('needs', '1.2', '--add', '1.1', '--remove')[0], 0)
        self.assertEqual(self.it('1.2')['needs'], [])

    def test_agent_cannot_decide_for_the_owner(self):
        self.edit(lambda D: D['decisions'][0].update(authority='owner'))
        code, out = self.run_t('decision', 'D1', '--state', 'decided', '--answer', '(a)', '--agent', 'IA1')
        self.assertEqual(code, 1, out)
        self.assertIn('owner', out)
        self.assertEqual(self.run_t('decision', 'D1', '--state', 'decided', '--answer', '(a)')[0], 1)  # no --by: still refused
        self.assertEqual(self.run_t('decision', 'D1', '--state', 'decided', '--answer', '(a)', '--by', 'lead')[0], 1)
        self.assertEqual(self.data()['decisions'][0]['state'], 'open')
        self.assertEqual(self.run_t('decision', 'D1', '--state', 'asked', '--agent', 'IA1')[0], 0)  # asking is fine
        self.assertEqual(self.run_t('decision', 'D1', '--state', 'decided', '--answer', '(a)', '--by', 'owner')[0], 0)
        d = self.data()['decisions'][0]
        self.assertEqual((d['state'], d['by']), ('decided', 'owner'))

    def test_lead_decision_and_fields(self):
        self.assertEqual(self.run_t('decision', 'D1', '--authority', 'lead', '--default', 'take (b)', '--blocked', 'Q8 waits',
                                    '--before-wave', '3')[0], 0)
        d = self.data()['decisions'][0]
        self.assertEqual((d['authority'], d['default_if_unanswered'], d['blocked_behavior'], d['needed_before_wave']),
                         ('lead', 'take (b)', 'Q8 waits', 3))
        self.assertEqual(self.run_t('decision', 'D1', '--state', 'decided', '--answer', 'b', '--agent', 'IA1')[0], 1)  # an agent
        self.assertEqual(self.run_t('decision', 'D1', '--state', 'decided', '--answer', 'b')[0], 0)  # the lead
        self.assertEqual(self.run_t('decision', 'D1', '--authority', 'nobody')[0], 2)
        self.assertEqual(self.run_t('decision', 'D1')[0], 2)  # nothing to do

    def test_stop_hook_warns_on_files_outside_writes(self):
        import shutil
        if not (shutil.which('node') and shutil.which('git')):
            self.skipTest('needs node and git')
        repo = os.path.join(self.dir, 'repo')
        os.makedirs(os.path.join(repo, 'src'))
        os.makedirs(os.path.join(repo, 'other'))
        git = lambda *a: subprocess.run(['git', '-c', 'user.name=t', '-c', 'user.email=t@t', *a], cwd=repo, capture_output=True,
                                        text=True, timeout=30)
        git('init', '-q')
        for rel in ('src/a.rs', 'other/b.rs', 'src/README.md'):
            with open(os.path.join(repo, rel), 'w') as f:
                f.write('x')
        git('add', '.')
        git('commit', '-q', '-m', 'work')
        sha = git('rev-parse', '--short=9', 'HEAD').stdout.strip()
        self.assertEqual(self.run_t('writes', '1.1', '--add', 'src/**')[0], 0)
        hookdir = os.path.join(self.dir, 'hook')
        sub = os.path.join(self.dir, 'sess', 'subagents')
        os.makedirs(sub)
        os.makedirs(hookdir)
        ts = '2026-12-04T10:00:00.000Z'
        tr = os.path.join(sub, 'agent-fx.jsonl')
        with open(tr, 'w', encoding='utf-8') as f:
            f.write(json.dumps({'type': 'user', 'timestamp': ts, 'message': {'role': 'user', 'content': 'You are ZW1.\nTRACKER: 1.1'}}) + '\n')
            f.write(json.dumps({'type': 'assistant', 'timestamp': ts, 'message': {'role': 'assistant', 'content': [
                {'type': 'tool_use', 'id': 'u1', 'name': 'Bash', 'input': {'command': 'git commit -m work'}}]}}) + '\n')
            f.write(json.dumps({'type': 'user', 'timestamp': ts, 'message': {'role': 'user', 'content': [
                {'type': 'tool_result', 'tool_use_id': 'u1', 'content': f'[main {sha}] work\n 3 files changed', 'is_error': False}]}}) + '\n')
        self.run_t('start', '1.1', '--agent', 'ZW1', '--at', ts)
        self.run_t('commit', '1.1', sha, '--agent', 'ZW1')
        self.run_t('progress', '1.1', '--agent', 'ZW1', '--note', 'did it', '--left', 'nothing')
        env = dict(os.environ, TRACKER_FILE=self.file, TRACKER_HOOK_DIR=hookdir, TRACKER_GIT_DIR=repo)
        inp = {'hook_event_name': 'SubagentStop', 'session_id': 's', 'transcript_path': os.path.join(self.dir, 'sess.jsonl'),
               'agent_id': 'fx', 'agent_transcript_path': tr}
        hook = os.path.join(HERE, '..', '.claude', 'hooks', 'tracker-gate.mjs')
        r = subprocess.run(['node', hook], input=json.dumps(inp), capture_output=True, text=True, env=env, timeout=60)
        self.assertNotIn('"decision":"block"', r.stdout, r.stdout + r.stderr)  # a warning, never a block
        with open(os.path.join(hookdir, 'tracker-gate.log'), encoding='utf-8') as f:
            log = f.read()
        self.assertIn('WARN', log)
        self.assertIn('other/b.rs', log)
        self.assertNotIn('src/a.rs', log.split('WARN', 1)[1])
        self.assertNotIn('src/README.md', log.split('WARN', 1)[1])
        self.assertIn('other/b.rs', r.stdout)
        self.assertIn('PASS', log)


class TraceTest(_Base):
    """Requirements, checks, gates and failure paths (the plan template's traceability)."""

    def setUp(self):
        super().setUp()
        self.ok = lambda *a: self.assertEqual(self.run_t(*a)[0], 0, self.run_t(*a)[1])
        self.ok('req', 'add', 'R01', '--text', 'Trust the numbers', '--why', 'claims')
        self.ok('check-def', 'add', 'V01', '--text', 'rate', '--how', 'run it', '--pass', 'detection_rate >= 0.9 ratio and survivors == 0')
        self.ok('req', 'edit', 'R01', '--checks', 'V01')
        self.ok('link', '1.1', '--gates', 'V01')

    def prove(self, iid):
        self.run_t('proof', iid, '--agent', 'A', '--before', 'fail', '--after', 'pass', '--test', 't')
        self.run_t('commit', iid, 'abc1234def', '--agent', 'A')

    def test_seeded_data_checks_clean(self):
        code, out = self.run_t('check')
        self.assertEqual(code, 0, out)
        self.assertIn('1 requirements, 1 checks, 1 gates', out)
        self.assertEqual(self.data()['checks'][0]['metrics']['detection_rate'], {'op': '>=', 'threshold': 0.9, 'unit': 'ratio'})

    def test_requirement_with_no_check_is_an_error(self):
        self.ok('req', 'add', 'R02', '--text', 'Nothing proves this')
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('R02: no check', out)

    def test_check_no_item_closes_is_an_error(self):
        self.ok('check-def', 'add', 'V02', '--text', 'orphan', '--how', 'x', '--pass', 'n == 0')
        self.ok('req', 'edit', 'R01', '--checks', 'V01,V02')
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('V02: no item gates on it', out)

    def test_dangling_ids_are_errors(self):
        def plant(D):
            D['requirements'][0]['checks'].append('V77')
            D['items'][0]['contributes_to'] = ['V88']
        self.edit(plant)
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('V77', out)
        self.assertIn('V88', out)

    def test_check_without_numeric_rule_is_an_error_unless_human(self):
        self.edit(lambda D: D['checks'][0].update({'pass': 'looks fine'}))
        self.assertIn('no numeric pass rule', self.run_t('check')[1])
        self.assertEqual(self.run_t('check-def', 'add', 'V03', '--text', 't', '--how', 'h')[0], 2)  # no rule, not human
        self.ok('check-def', 'add', 'V04', '--text', 'screenshot', '--how', 'look', '--kind', 'human_required')

    def test_done_needs_the_gated_check_passed(self):
        self.prove('1.1')
        code, out = self.run_t('done', '1.1', '--agent', 'A')
        self.assertEqual(code, 1, out)
        self.assertIn('check V01 is open', out)
        self.run_t('measure', 'V01', '--agent', 'A', '--metric', 'detection_rate=0.5', '--metric', 'survivors=3', '--commit', 'abc1234def')
        self.assertEqual(self.data()['checks'][0]['state'], 'failed')
        self.assertIn('check V01 is failed', self.run_t('done', '1.1', '--agent', 'A')[1])
        code, out = self.run_t('measure', 'V01', '--agent', 'A', '--metric', 'detection_rate=1', '--metric', 'survivors=0', '--commit', 'abc1234def')
        self.assertEqual(code, 0, out)
        self.assertEqual(self.data()['checks'][0]['state'], 'passed')
        self.assertEqual(self.data()['checks'][0]['evidence']['commit'], 'abc1234de')
        self.assertEqual(self.run_t('done', '1.1', '--agent', 'A')[0], 0)

    def test_measure_needs_every_metric_and_a_commit_and_cannot_move_a_threshold(self):
        self.assertEqual(self.run_t('measure', 'V01', '--agent', 'A', '--metric', 'survivors=0', '--commit', 'abc1234def')[0], 2)
        self.assertEqual(self.run_t('measure', 'V01', '--agent', 'A', '--metric', 'detection_rate=1', '--metric', 'survivors=0')[0], 2)
        self.run_t('measure', 'V01', '--agent', 'A', '--metric', 'detection_rate=0.2', '--metric', 'survivors=0', '--commit', 'abc1234def',
                   '--metric', 'detection_rate_min=0.1')  # a made-up lower bar changes nothing
        c = self.data()['checks'][0]
        self.assertEqual((c['state'], c['pass']), ('failed', 'detection_rate >= 0.9 ratio and survivors == 0'))

    def test_threshold_changes_only_by_the_owner(self):
        before = self.data()['checks'][0]['pass']
        code, out = self.run_t('check-def', 'edit', 'V01', '--threshold', 'detection_rate=0.1', '--agent', 'A')
        self.assertEqual(code, 1, out)
        self.assertIn('owner', out)
        self.assertEqual(self.run_t('check-def', 'edit', 'V01', '--pass', 'detection_rate >= 0.1', '--by', 'lead')[0], 1)
        self.assertEqual(self.data()['checks'][0]['pass'], before)
        self.run_t('measure', 'V01', '--agent', 'A', '--metric', 'detection_rate=1', '--metric', 'survivors=0', '--commit', 'abc1234def')
        self.assertEqual(self.data()['checks'][0]['state'], 'passed')
        self.ok('check-def', 'edit', 'V01', '--threshold', 'detection_rate=0.95', '--by', 'owner')
        c = self.data()['checks'][0]
        self.assertEqual((c['state'], c['metrics']['detection_rate']['threshold']), ('open', 0.95))  # old evidence no longer counts
        self.assertIn('owner', c['threshold_changed']['by'])

    def test_hand_edited_threshold_is_caught(self):
        self.edit(lambda D: D['checks'][0]['metrics']['detection_rate'].update(threshold=0.1))
        code, out = self.run_t('check')
        self.assertEqual(code, 1, out)
        self.assertIn('differ from its pass rule', out)

    def test_human_and_mixed_checks_need_the_owner(self):
        self.ok('check-def', 'add', 'V04', '--text', 'screenshot', '--how', 'look', '--kind', 'human_required')
        code, out = self.run_t('measure', 'V04', '--agent', 'A', '--no-commit', 'screenshot', '--result', 'pass')
        self.assertEqual(code, 1, out)
        self.assertIn('pending', out)
        self.ok('measure', 'V04', '--agent', 'A', '--no-commit', 'screenshot', '--result', 'pass', '--by', 'owner')
        self.assertEqual(self.data()['checks'][1]['state'], 'passed')
        self.ok('check-def', 'add', 'V05', '--text', 'm', '--how', 'h', '--kind', 'mixed', '--pass', 'n == 0')
        self.ok('measure', 'V05', '--agent', 'A', '--metric', 'n=0', '--no-commit', 'x')
        self.assertEqual(self.data()['checks'][2]['state'], 'open')  # numbers fine, owner has not signed

    def test_ready_waits_for_a_needed_check(self):
        self.setitem('Q1', needs=['V01'])
        self.setitem('Q2', needs=['1.1'])
        self.setitem('1.1', status='done', commits=['abc1234de'])
        out = self.run_t('ready')[1]
        self.assertNotIn('Q1 ', out)
        self.assertNotIn('Q2 ', out)  # 1.1 is Done but the check it gates on is not passed
        self.run_t('measure', 'V01', '--agent', 'A', '--metric', 'detection_rate=1', '--metric', 'survivors=0', '--commit', 'abc1234def')
        out = self.run_t('ready')[1]
        self.assertIn('Q1 ', out)
        self.assertIn('Q2 ', out)

    def test_failure_paths_warn_when_missing(self):
        code, out = self.run_t('check')
        self.assertEqual(code, 0, out)
        self.assertIn('open items have no failure path', out)
        self.assertIn('open items gate on no check', out)
        self.ok('fail-path', '1.1', '--if', 'a model is wrong', '--then', 'fix it', '--holds', '1.2', '--proceeds', 'Q1')
        self.assertEqual(self.run_t('fail-path', '1.1', '--if', 'x', '--then', 'y', '--holds', '9.9')[0], 4)
        fp = self.it('1.1')['failure_paths'][0]
        self.assertEqual((fp['holds'], fp['proceeds']), (['1.2'], ['Q1']))
        self.assertNotIn('1.1,', self.run_t('check')[1].split('no failure path')[1].split('\n')[0].split(':')[1][:6])

    def test_link_remove_and_unknown_check(self):
        self.assertEqual(self.run_t('link', '1.2', '--gates', 'V99')[0], 4)
        self.ok('link', '1.2', '--contributes', 'V01')
        self.assertEqual(self.it('1.2')['contributes_to'], ['V01'])
        self.ok('link', '1.2', '--contributes', 'V01', '--remove')
        self.assertEqual(self.it('1.2')['contributes_to'], [])


if __name__ == '__main__':
    unittest.main()
