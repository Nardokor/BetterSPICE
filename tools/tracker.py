#!/usr/bin/env python3
"""The one writer of the plan tracker.

Agents and the lead change the tracker only through this script, never by editing the JSON by hand. The data file is
projects/audit-tracker/data/tracker.json in the MAIN working tree (found through `git rev-parse --git-common-dir`, so
an agent in a worktree updates the same file). TRACKER_FILE overrides the path (tests use a copy). Each change takes a
lock (exclusive create of <file>.lock, retried, stale after 30 s), writes atomically (temp file, then replace), appends
one line to the activity log (time, agent, item, kind, text) and regenerates <file stem>.js for pages opened from disk.

  start ITEM --agent NAME [--note TEXT]            an agent starts work (In progress)
  progress ITEM --agent NAME --note TEXT [--left TEXT]   what was done, and what is left if the agent stops here
  proof ITEM --agent NAME --before fail|pass|none --after fail|pass|pending --test NAME [--reason TEXT]
  commit ITEM SHA --agent NAME [--note TEXT]       record a commit on the item
  done ITEM --agent NAME [--note TEXT] [--no-commit REASON]
        refused unless the proof failed before (or has no before check, with --reason given to proof), passes after,
        the item has a commit (items marked no_code may give --no-commit REASON instead) and every check in its
        gates_on is passed (tracker.py measure)
  wait ITEM --agent NAME --waits X --note TEXT     Waiting: can go on later by itself, once X happens (another item,
        a run, a build, a scheduled job, a later release step). Nothing is wrong. Shown blue.
  block ITEM --agent NAME --waits X --note TEXT    Blocked: cannot be done at all until X is fixed or decided (a bug in
        the way, a missing decision, a tool that does not work). Shown red. --note says what must change.
  unblock ITEM --agent NAME [--note TEXT]          ends Waiting or Blocked
  note ITEM|- --agent NAME --note TEXT              a note on an item, or a general note with -
  decision D# [--state open|asked|decided] [--answer TEXT] [--by owner|lead] [--agent NAME]
        [--authority owner|lead] [--default TEXT] [--blocked TEXT] [--before-wave N]
        deciding a decision whose authority is owner (or has none set) is refused unless --by owner is given
  rule RL-x.yy --state adopted|later|rejected|open [--note TEXT] [--agent NAME]
  release ITEM 1.2.0|1.3.0|later|none [--agent NAME]   (a release from release-add)
  release-add 1.3.0 [--note TEXT] [--wave N]
  release-set 1.2.0 --state shipped|open [--date YYYY-MM-DD] [--note TEXT]
  lead S-# --state todo|doing|proving|done [--agent NAME]   state of a private lead (one line only, never details)
  plan-start YYYY-MM-DD [--agent NAME]              date of wave 1 (the plan runs in waves, not calendar days)
  wave open|close N [--agent NAME] [--note TEXT]    the lead opens a wave (a batch of agents run together) and closes it after review
  tier ITEM haiku|sonnet|opus [--agent NAME] [--note TEXT]   the model tier of an item; raising it records the escalation
  add ITEM --title T --what T --phase P --lane L --wave N --release R --tier T --proof T [--tags a,b] [--needs X,Y]
        [--source TEXT] [--note TEXT]   a new item (the lead adds work found after the plan was written, e.g. a user
        report as U1, U2...); refused if the id exists or the phase or lane is unknown
  job add|set|remove TEXT [--day N] [--lane H] [--state todo|doing|done]   a scheduled job (night runs in lane H): add it
        to a wave's schedule, set its state (the timeline colours it), or take it out
  req add|edit R## [--text T] [--why T] [--checks V01,V02]   a requirement: what the owner must get and the checks that prove it
  check-def add|edit V## [--text T] [--how T] [--kind automated|human_required|mixed] [--pass RULE]
        a check: its command or procedure and a numeric pass rule over named metrics, e.g. "detection_rate >= 0.9 ratio".
        Changing the rule or a number (--pass, --threshold name=value) needs --by owner and resets the check to open
  measure V## --metric name=value [--metric ...] (--commit SHA | --no-commit REASON) [--by owner --result pass|fail]
        records what was measured, computes passed or failed from the rule, never edits a threshold. A human_required
        check is passed only by --by owner; a mixed check also needs --by owner on top of its numbers
  link ITEM --gates V## [--gates ...] | --contributes V## [--remove]   checks the item must make pass (done needs them) or feeds
  fail-path ITEM --if TEXT --then TEXT [--holds A,B] [--proceeds C,D]   what to do when an item fails and what holds or goes on
  check                                             validate the plan: dangling needs, cycles, wave order, proof text, decisions, writes; exit 1 on an error
  ready [--wave N]                                  items that can start now (To do, needs Done, no open decision, no writes overlap)
  writes ITEM --add GLOB [--add GLOB ...] [--remove]   the files an item may change (globs, repo-relative); --remove takes them off
  needs ITEM --add ID [--add ID ...] [--remove]     plan dependencies (item or decision IDs, or ext:TEXT for something outside the plan)
  check-writes --items A,B --commits SHA,...        files the commits touched outside the items' writes (exit 1 when there are some)
  status                                            a short summary
  show ITEM                                         one item as JSON
  check-agent NAME [--items A,B] [--since ISO] [--commits SHA,...]
        exit 0 when the agent has a progress, proof, commit, done or block entry on each item since its start, left no
        item In progress or Proving without --left, and every listed commit is recorded. Used by the stop hook.

Exit codes: 0 done, 1 refused (a rule of the tracker is not met), 2 wrong arguments, 3 lock or file error,
4 unknown item, decision, rule or lead.
"""
import argparse
import datetime as dt
import fnmatch
import json
import os
import re
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REL = os.path.join('projects', 'audit-tracker', 'data', 'tracker.json')
KINDS_WORK = ('progress', 'proof', 'commit', 'done', 'block')
ST_NAME = {'todo': 'To do', 'doing': 'In progress', 'proving': 'Proving', 'done': 'Done', 'waiting': 'Waiting', 'blocked': 'Blocked'}


class Refused(Exception):
    def __init__(self, msg, code=1):
        super().__init__(msg)
        self.code = code


def main_root():
    try:
        r = subprocess.run(['git', 'rev-parse', '--git-common-dir'], cwd=HERE, capture_output=True, text=True, timeout=10)
        common = r.stdout.strip()
        if r.returncode == 0 and common:
            common = common if os.path.isabs(common) else os.path.join(HERE, common)
            return os.path.dirname(os.path.normpath(common))
    except (OSError, subprocess.SubprocessError):
        pass
    return os.path.dirname(HERE)


def data_file():
    return os.environ.get('TRACKER_FILE') or os.path.join(main_root(), REL)


def now():
    return dt.datetime.now().astimezone().replace(microsecond=0).isoformat()


def parse_t(s):
    t = dt.datetime.fromisoformat(s.replace('Z', '+00:00'))
    return t if t.tzinfo else t.astimezone()


# ---------- file access: lock, read, atomic write ----------

class Locked:
    def __init__(self, path):
        self.lock = path + '.lock'

    def __enter__(self):
        deadline = time.time() + 15
        while True:
            try:
                fd = os.open(self.lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
                os.write(fd, f'{os.getpid()} {now()}\n'.encode())
                os.close(fd)
                return self
            except (FileExistsError, PermissionError):
                try:
                    if time.time() - os.path.getmtime(self.lock) > 30:
                        os.remove(self.lock)  # stale: its writer died
                        continue
                except OSError:
                    pass
                if time.time() > deadline:
                    raise Refused(f'the tracker stays locked by another writer ({self.lock}); try again', 3)
                time.sleep(0.05)

    def __exit__(self, *a):
        try:
            os.remove(self.lock)
        except OSError:
            pass


def read(path):
    try:
        with open(path, encoding='utf-8') as f:
            return json.load(f)
    except FileNotFoundError:
        raise Refused(f'no tracker file at {path}', 3)
    except (OSError, ValueError) as e:
        raise Refused(f'cannot read {path}: {e}', 3)


def replace_retry(tmp, dst):
    deadline = time.time() + 5
    while True:
        try:
            os.replace(tmp, dst)
            return
        except PermissionError:  # Windows: a reader holds the file open for a moment
            if time.time() > deadline:
                raise
            time.sleep(0.05)


def write(path, D):
    derive(D)
    body = json.dumps(D, ensure_ascii=False, indent=1) + '\n'
    js = '// Generated by tools/tracker.py from ' + os.path.basename(path) + '. Do not edit.\nwindow.AUDIT_TRACKER = ' + \
        json.dumps(D, ensure_ascii=False) + ';\n'
    stem = os.path.splitext(path)[0]
    for dst, text in ((path, body), (stem + '.js', js)):
        tmp = f'{dst}.{os.getpid()}.tmp'
        with open(tmp, 'w', encoding='utf-8', newline='\n') as f:
            f.write(text)
        replace_retry(tmp, dst)


def derive(D):
    """Fields computed from the others: umbrella items, agent runs, activity order."""
    by = {i['id']: i for i in D['items']}
    for i in D['items']:
        kids = [by[k] for k in i.get('children') or [] if k in by]
        if not kids:
            continue
        sts = [k['status'] for k in kids]
        i['status'] = 'done' if all(s == 'done' for s in sts) else 'todo' if all(s == 'todo' for s in sts) else 'doing'
        i['commits'] = sorted({c for k in kids for c in k['commits']})
        i['agents'] = sorted({a for k in kids for a in k['agents']})
        i['agent'] = next((k['agent'] for k in kids if k['agent'] and k['status'] not in ('todo', 'done')), i['agents'][-1] if i['agents'] else None)
        starts = sorted(k['started_at'] for k in kids if k.get('started_at'))
        i['started_at'] = starts[0] if starts else None
        i['done_at'] = max(k['done_at'] for k in kids) if i['status'] == 'done' else None
    D['activity'].sort(key=lambda a: parse_t(a['t']), reverse=True)
    starters = {a['who'] for a in D['activity'] if a['kind'] == 'start' and a['who'] not in ('owner', 'lead')}
    D['meta']['runs_used'] = len(starters)


# ---------- lookups ----------

def norm_item(s):
    s = s.strip()
    return s.upper() if re.fullmatch(r'[qpbuQPBU]\d+', s) else s


def item(D, iid):
    iid = norm_item(iid)
    for i in D['items']:
        if i['id'] == iid:
            return i
    raise Refused(f'unknown item {iid!r}. Items: ' + ', '.join(i['id'] for i in D['items']), 4)


def find(lst, key, what):
    for x in lst:
        if x['id'] == key:
            return x
    raise Refused(f'unknown {what} {key!r}. Known: ' + ', '.join(x['id'] for x in lst), 4)


def need_agent(a):
    if not a.agent:
        raise Refused('give --agent NAME (the name from your brief, the same on every call)', 2)
    return a.agent


def log(D, who, iid, kind, text, **extra):
    e = {'t': now(), 'who': who, 'item': iid, 'kind': kind, 'text': text}
    e.update({k: v for k, v in extra.items() if v is not None})
    D['activity'].insert(0, e)
    D['meta']['updated'] = e['t']
    D['meta']['updated_by'] = who
    return e


def touch(i, who):
    i['updated_at'] = now()
    if who not in i['agents'] and who not in ('lead', 'owner'):
        i['agents'].append(who)


def no_umbrella(i):
    if i.get('children'):
        raise Refused(f"{i['id']} is the umbrella of {', '.join(i['children'])}: record the work on those items, its state follows them")


# ---------- commands ----------

def c_start(D, a):
    who = need_agent(a)
    i = item(D, a.item)
    if i.get('children'):  # the umbrella: start each of its items that is not done yet
        changed = False
        for k in i['children']:
            if item(D, k)['status'] != 'done':
                changed = c_start(D, argparse.Namespace(**dict(vars(a), item=k))) or changed
        return changed
    if i['status'] == 'done':
        raise Refused(f"{i['id']} is already Done. Ask the lead before reopening it")
    at = parse_t(a.at).astimezone().replace(microsecond=0).isoformat() if a.at else now()
    for e in D['activity']:
        if e['kind'] == 'start' and e['who'] == who and e['item'] == i['id'] and i['status'] in ('doing', 'proving', 'waiting', 'blocked'):
            print(f"{i['id']} already started by {who} at {e['t']}")
            return False
    i['status'] = i['status'] if i['status'] in ('waiting', 'blocked') else 'doing'
    i['agent'] = who
    i['started_at'] = i['started_at'] or at
    i['runs_used'] = i.get('runs_used', 0) + 1
    i['left'] = None
    touch(i, who)
    text = a.note or ('Started' + (' (recorded by the start hook)' if a.auto else ''))
    e = log(D, who, i['id'], 'start', text, agent_id=a.agent_id)
    e['t'] = at
    print(f"{i['id']} In progress, agent {who}")
    return True


def c_progress(D, a):
    who = need_agent(a)
    i = item(D, a.item)
    no_umbrella(i)
    if not a.note:
        raise Refused('give --note with what was done', 2)
    if i['status'] == 'todo':
        i['status'] = 'doing'
        i['agent'] = who
        i['started_at'] = i['started_at'] or now()
    i['note'] = a.note
    if a.left is not None:
        i['left'], i['left_by'], i['left_at'] = a.left, who, now()
    touch(i, who)
    log(D, who, i['id'], 'progress', a.note + (f' Left: {a.left}' if a.left else ''))
    print(f"{i['id']} progress recorded")
    return True


def c_proof(D, a):
    who = need_agent(a)
    i = item(D, a.item)
    no_umbrella(i)
    if a.before == 'none' and not a.reason:
        raise Refused('--before none needs --reason (why there is no check that fails on the old code)', 2)
    p = i['proof']
    p.update({'before': a.before, 'after': a.after, 'test': a.test, 'reason': a.reason})
    if i['status'] in ('todo', 'doing') and a.after == 'pass':
        i['status'] = 'proving'
    elif i['status'] == 'todo':
        i['status'] = 'doing'
    i['agent'] = i['agent'] or who
    touch(i, who)
    txt = f'Proof {a.test}: before {a.before}, after {a.after}' + (f' ({a.reason})' if a.reason else '') + (f'. {a.note}' if a.note else '')
    log(D, who, i['id'], 'proof', txt, test=a.test)
    print(f"{i['id']} proof recorded: before {a.before}, after {a.after}")
    return True


def resolve_sha(sha):
    if not re.fullmatch(r'[0-9a-fA-F]{7,40}', sha):
        raise Refused(f'{sha!r} is not a commit hash (7 to 40 hex digits)', 2)
    try:
        r = subprocess.run(['git', 'rev-parse', '--verify', '--quiet', sha + '^{commit}'], cwd=main_root(),
                           capture_output=True, text=True, timeout=10)
        if r.returncode == 0 and r.stdout.strip():
            full = r.stdout.strip()
            s = subprocess.run(['git', 'log', '-1', '--format=%s', full], cwd=main_root(), capture_output=True, text=True, timeout=10)
            return full[:9], s.stdout.strip()[:120]
        if os.environ.get('TRACKER_FILE'):
            return sha.lower()[:9], None  # test copies may name made-up commits
        raise Refused(f'commit {sha} is not in the repository (commit first, then record it)')
    except (OSError, subprocess.SubprocessError):
        return sha.lower()[:9], None


def c_commit(D, a):
    who = need_agent(a)
    i = item(D, a.item)
    no_umbrella(i)
    short, subj = resolve_sha(a.sha)
    if short in i['commits']:
        print(f'{short} already recorded on {i["id"]}')
        return False
    i['commits'].append(short)
    if i['status'] == 'todo':
        i['status'] = 'doing'
    i['agent'] = i['agent'] or who
    touch(i, who)
    log(D, who, i['id'], 'commit', f'Commit {short}' + (f': {subj}' if subj else '') + (f'. {a.note}' if a.note else ''), sha=short)
    print(f"{i['id']} commit {short} recorded")
    return True


def done_problems(i, no_commit):
    p, bad = i['proof'], []
    if not (p['before'] == 'fail' or (p['before'] == 'none' and p.get('reason'))):
        bad.append(f"the proof must fail before the change (now: before {p['before']}). Record it: tracker.py proof {i['id']} --before fail --after pass --test NAME")
    if p['after'] != 'pass':
        bad.append(f"the proof must pass after the change (now: after {p['after']})")
    if not i['commits']:
        if i.get('no_code') and no_commit:
            pass
        elif i.get('no_code'):
            bad.append(f"no commit recorded: give tracker.py commit {i['id']} SHA, or --no-commit REASON (this item makes no code)")
        else:
            bad.append(f"no commit recorded: tracker.py commit {i['id']} SHA")
    return bad


def gate_problems(D, i):
    """Checks in gates_on that are not passed (an unknown id counts)."""
    cs = {c['id']: c for c in D.get('checks') or []}
    bad = []
    for v in i.get('gates_on') or []:
        c = cs.get(v)
        if not c:
            bad.append(f'it gates on {v}, which does not exist')
        elif c['state'] != 'passed':
            bad.append(f"check {v} is {c['state']} ({c['text'][:60]}): tracker.py measure {v} --metric ... --commit SHA")
    return bad


def c_done(D, a):
    who = need_agent(a)
    i = item(D, a.item)
    no_umbrella(i)
    if i['status'] == 'done':
        print(f"{i['id']} is already Done")
        return False
    bad = done_problems(i, a.no_commit) + gate_problems(D, i)
    if bad:
        raise Refused(f"{i['id']} cannot be Done yet:\n  - " + '\n  - '.join(bad))
    i['status'] = 'done'
    i['done_at'] = now()
    i['left'] = None
    if a.note:
        i['note'] = a.note
    touch(i, who)
    log(D, who, i['id'], 'done', (a.note or 'Done') + (f' (no commit: {a.no_commit})' if a.no_commit and not i['commits'] else ''))
    print(f"{i['id']} Done")
    return True


def c_block(D, a, status='blocked'):
    who = need_agent(a)
    i = item(D, a.item)
    no_umbrella(i)
    if i['status'] == 'done':
        raise Refused(f"{i['id']} is already Done")
    i['status'] = status
    w = [x.strip() for x in a.waits.split(',') if x.strip()]
    i['waits'] = sorted(set(i.get('waits', [])) | set(w))
    i['note'] = a.note
    touch(i, who)
    log(D, who, i['id'], 'block' if status == 'blocked' else 'wait', f"{'Blocked until' if status == 'blocked' else 'Waits for'} {', '.join(w)}. {a.note}")
    print(f"{i['id']} {ST_NAME[status]}, {'blocked until' if status == 'blocked' else 'waits for'} {', '.join(w)}")
    return True


def c_wait(D, a):
    return c_block(D, a, 'waiting')


def c_unblock(D, a):
    who = need_agent(a)
    i = item(D, a.item)
    no_umbrella(i)
    if i['status'] not in ('blocked', 'waiting'):
        raise Refused(f"{i['id']} is not Waiting or Blocked (it is {ST_NAME[i['status']]})")
    i['status'] = 'doing' if i['agent'] else 'todo'
    i['waits'] = []
    if a.note:
        i['note'] = a.note
    touch(i, who)
    log(D, who, i['id'], 'unblock', a.note or 'Unblocked')
    print(f"{i['id']} {ST_NAME[i['status']]}")
    return True


def c_note(D, a):
    who = need_agent(a)
    if not a.note:
        raise Refused('give --note TEXT', 2)
    if a.item == '-':
        D['notes'].insert(0, {'t': now(), 'who': who, 'text': a.note})
        log(D, who, None, 'note', a.note)
    else:
        i = item(D, a.item)
        i['note'] = a.note
        touch(i, who)
        log(D, who, i['id'], 'note', a.note)
    print('note recorded')
    return True


def dec_wave(d):
    return d.get('needed_before_wave', d.get('before_wave'))


def c_decision(D, a):
    who = a.by or a.agent or 'lead'
    d = find(D['decisions'], a.id.upper(), 'decision')
    fields = {'authority': a.authority, 'default_if_unanswered': a.default, 'blocked_behavior': a.blocked,
              'needed_before_wave': a.before_wave}
    if a.state is None and all(v is None for v in fields.values()):
        raise Refused('give --state, or a field to set (--authority, --default, --blocked, --before-wave)', 2)
    if a.authority not in (None, 'owner', 'lead'):
        raise Refused('--authority is owner or lead', 2)
    if a.state == 'decided' and not a.answer:
        raise Refused('a decided decision needs --answer TEXT (the owner\'s answer)', 2)
    if a.state == 'decided':
        auth = d.get('authority') or 'owner'  # no authority set: treat as the owner's, an agent never decides for the owner
        if auth == 'owner' and a.by != 'owner':
            raise Refused(f"{d['id']} is the owner's decision: it is set decided only with --by owner, after the owner has answered in chat. "
                          'Agents never decide for the owner. Ask it with --state asked, or leave it open (the default applies: '
                          + (d.get('default_if_unanswered') or 'see the plan') + ')')
        if auth == 'lead' and who not in ('owner', 'lead'):
            raise Refused(f"{d['id']} is the lead's decision: an agent ({who}) does not set it. Tell the lead")
    for k, v in fields.items():
        if v is not None:
            d[k] = v
            if k == 'needed_before_wave' and 'before_wave' in d:
                d['before_wave'] = v
    if a.state:
        d['state'] = a.state
        if a.answer:
            d['answer'] = a.answer
        d['at'], d['by'] = now(), who
    bits = ([f'{d["id"]} {a.state}' + (f': {a.answer}' if a.answer else '')] if a.state else []) + \
        [f'{k} {v}' for k, v in fields.items() if v is not None]
    log(D, who, d['id'], 'decision', '; '.join(bits))
    print(f"{d['id']} " + ', '.join(bits[1:] if a.state else bits) if not a.state else f"{d['id']} {a.state}")
    return True


def c_rule(D, a):
    who = a.agent or 'lead'
    rid = a.id if a.id.upper().startswith('RL-') else 'RL-' + a.id
    r = find(D['rules'], rid.upper(), 'rule')
    r['state'], r['at'], r['by'] = a.state, now(), who
    if a.note:
        r['note'] = a.note
    log(D, who, None, 'rule', f"{r['id']} {a.state}" + (f": {a.note}" if a.note else ''))
    print(f"{r['id']} {a.state}")
    return True


def release_ok(D, r):
    """A release named on an item: one of the plan's releases (`release-add`), later or none."""
    if r not in ('later', 'none') and not any(x['id'] == r for x in D.get('releases', [])):
        raise Refused(f"release must be later, none or one of the plan's releases ({', '.join(x['id'] for x in D.get('releases', []))}); "
                      'add a new one with release-add', 2)


def c_release_add(D, a):
    who = a.agent or 'lead'
    if any(x['id'] == a.release for x in D.setdefault('releases', [])):
        raise Refused(f'{a.release} exists')
    rel = {'id': a.release, 'state': 'open', 'note': a.note, 'plan_wave': a.wave}
    later = [k for k, x in enumerate(D['releases']) if x['id'] == 'later']
    D['releases'].insert(later[0] if later else len(D['releases']), rel)
    log(D, who, None, 'release', f"Release {a.release} added" + (f": {a.note}" if a.note else ''))
    print(f"release {a.release} added")
    return True


def c_release_set(D, a):
    who = a.agent or 'lead'
    rel = next((x for x in D.get('releases', []) if x['id'] == a.release), None)
    if rel is None:
        raise Refused(f'{a.release} is not a release of the plan', 4)
    rel['state'] = a.state
    if a.state == 'shipped':
        rel['shipped_at'] = a.date or dt.date.today().isoformat()
    else:
        rel.pop('shipped_at', None)
    if a.note:
        rel['note'] = a.note
    log(D, who, None, 'release', f"Release {a.release} {a.state}" + (f" {rel.get('shipped_at')}" if a.state == 'shipped' else ''))
    print(f"release {a.release} {a.state}")
    return True


def c_release(D, a):
    who = a.agent or 'lead'
    release_ok(D, a.release)
    i = item(D, a.item)
    i['release'] = None if a.release == 'none' else a.release
    touch(i, who)
    log(D, who, i['id'], 'release', f"Release {a.release}")
    print(f"{i['id']} release {a.release}")
    return True


def c_plan(D, a):
    who = a.agent or 'lead'
    i = item(D, a.item)
    if not (1 <= a.start <= a.end):
        raise SystemExit('plan: waves must be 1 <= start <= end')
    i['plan'] = [a.start, a.end]
    touch(i, who)
    log(D, who, i['id'], 'plan', f"Planned for wave {a.start}" + (f" to {a.end}" if a.end != a.start else ''))
    print(f"{i['id']} plan {a.start}-{a.end}")
    return True


def c_lead(D, a):
    who = a.agent or 'lead'
    s = find(D['security'], a.id.upper(), 'lead')
    s['state'] = a.state
    log(D, who, None, 'lead', f"{s['id']} now {ST_NAME[a.state]}")
    print(f"{s['id']} {ST_NAME[a.state]}")
    return True


def c_plan_start(D, a):
    who = a.agent or 'lead'
    try:
        dt.date.fromisoformat(a.date)
    except ValueError:
        raise Refused(f'{a.date!r} is not a date (YYYY-MM-DD)', 2)
    D['meta']['start_date'] = a.date
    log(D, who, None, 'plan', f'Wave 1 of the plan is on {a.date}')
    print(f'plan starts {a.date}')
    return True


def c_wave(D, a):
    who = a.agent or 'lead'
    ws = D['meta'].get('waves') or []
    w = next((x for x in ws if x['n'] == a.n), None)
    if a.what == 'add':
        if w:
            raise Refused(f'wave {a.n} exists')
        if not a.name:
            raise Refused('wave add needs --name')
        if ws and a.n != max(x['n'] for x in ws) + 1:
            raise Refused(f"the next wave is {max(x['n'] for x in ws) + 1}")
        ws.append({'n': a.n, 'name': a.name, 'hours': 8, 'when': a.note or ''})
        D['meta']['waves'] = ws
        log(D, who, None, 'wave', f"Wave {a.n} added: {a.name}")
        print(f'wave {a.n} added')
        return True
    if not w:
        raise Refused(f"unknown wave {a.n}. Waves: {', '.join(str(x['n']) for x in ws)}", 4)
    if a.what == 'rename':
        if not a.name:
            raise Refused('wave rename needs --name')
        old, w['name'] = w.get('name'), a.name
        log(D, who, None, 'wave', f"Wave {w['n']} renamed: {old} -> {a.name}" + (f'. {a.note}' if a.note else ''))
        print(f"wave {w['n']} rename")
        return True
    if a.what == 'open':
        if w.get('started_at'):
            print(f'wave {w["n"]} was already opened')
            return False
        w['started_at'] = now()
        if not D['meta'].get('start_date'):
            D['meta']['start_date'] = w['started_at'][:10]
        log(D, who, None, 'wave', f"Wave {w['n']} opened: {w['name']}" + (f'. {a.note}' if a.note else ''))
    else:
        if not w.get('started_at'):
            raise Refused(f'wave {w["n"]} was never opened')
        w['closed_at'] = now()
        log(D, who, None, 'wave', f"Wave {w['n']} closed" + (f'. {a.note}' if a.note else ''))
    print(f"wave {w['n']} {a.what}")
    return True


def c_tier(D, a):
    who = a.agent or 'lead'
    i = item(D, a.item)
    order = ['haiku', 'sonnet', 'opus']
    old = i.get('tier')
    i['tier'] = a.tier
    touch(i, who)
    esc = old in order and order.index(a.tier) > order.index(old)
    log(D, who, i['id'], 'note', (f"Escalated from {old} to {a.tier}" if esc else f"Model tier {a.tier}") + (f'. {a.note}' if a.note else ''))
    print(f"{i['id']} tier {a.tier}" + (' (escalated)' if esc else ''))
    return True


# ---------- plan: check, ready, writes, needs ----------

def real_items(D):
    return [i for i in D['items'] if not i.get('children')]


def split_needs(D, i):
    """Entries of i['needs'] as (items, decisions, external, unknown)."""
    its = {x['id'] for x in D['items']}
    ds = {x['id'] for x in D['decisions']}
    cs = {x['id'] for x in D.get('checks') or []}
    out = ([], [], [], [])
    for n in i.get('needs') or []:
        if n in cs:
            continue  # a check id: see check_needs
        out[0 if n in its else 1 if n in ds else 2 if n.startswith('ext:') else 3].append(n)
    return out


def check_needs(D, i):
    """Check ids in i['needs'] plus the checks the items it needs gate on."""
    cs = {x['id'] for x in D.get('checks') or []}
    by = {x['id']: x for x in D['items']}
    out = [n for n in i.get('needs') or [] if n in cs]
    for n in split_needs(D, i)[0]:
        for k in (by[n].get('children') or [n]):
            out += [v for v in by[k].get('gates_on') or [] if v in cs]
    return sorted(set(out))


def wave_span(i):
    p = i.get('plan')
    return (p[0], p[1] if len(p) > 1 and p[1] else p[0]) if p else None


def glob_norm(g):
    g = g.replace('\\', '/').lstrip('./') if g.startswith('./') else g.replace('\\', '/')
    return g + '**' if g.endswith('/') else g


def glob_base(g):
    m = re.search(r'[*?\[]', g)
    return g[:m.start()] if m else g


def globs_overlap(a, b):
    a, b = glob_norm(a), glob_norm(b)
    if a == b or fnmatch.fnmatchcase(a, b) or fnmatch.fnmatchcase(b, a):
        return True
    # a bare directory (no wildcard, no extension) covers what is below it
    for x, y in ((a, b), (b, a)):
        if x.endswith('/**') and glob_base(x[:-2]) and y.startswith(glob_base(x[:-2])):
            return True
    return False


def writes_overlap(wa, wb):
    return [(x, y) for x in wa for y in wb if globs_overlap(x, y)]


def depends(D):
    """needs between real items, umbrella needs expanded to their children: {id: set of ids it needs}."""
    by = {i['id']: i for i in D['items']}
    g = {}
    for i in D['items']:
        s = set()
        for n in split_needs(D, i)[0]:
            s |= set(by[n].get('children') or [n])
        g[i['id']] = s
    return g


def ancestors(g, n, seen=None):
    seen = set() if seen is None else seen
    for m in g.get(n, ()):
        if m not in seen:
            seen.add(m)
            ancestors(g, m, seen)
    return seen


def find_cycles(g):
    cycles, state, stack = [], {}, []

    def visit(n):
        state[n] = 1
        stack.append(n)
        for m in sorted(g.get(n, ())):
            if state.get(m) == 1:
                cycles.append(stack[stack.index(m):] + [m])
            elif m not in state:
                visit(m)
        stack.pop()
        state[n] = 2
    for n in sorted(g):
        if n not in state:
            visit(n)
    return cycles


def plan_problems(D):
    errs, warns = [], []
    by = {i['id']: i for i in D['items']}
    ds = {d['id']: d for d in D['decisions']}
    nwaves = {w['n'] for w in D['meta'].get('waves') or []}
    for i in D['items']:
        iid = i['id']
        its, decs, ext, unk = split_needs(D, i)
        for n in unk:
            errs.append(f'{iid}: needs {n!r}, which is no item and no decision' + (' (a decision that does not exist)' if re.fullmatch(r'D\d+', n) else
                                                                                   ' (write something outside the plan as ext:TEXT)'))
        for n in i.get('waits') or []:
            if re.fullmatch(r'D\d+', n) and n not in ds:
                errs.append(f'{iid}: waits for decision {n}, which does not exist')
        if not (i.get('proof') or {}).get('text', '').strip():
            errs.append(f'{iid}: no proof text (what the lead reruns to close it)')
        p = i.get('plan')
        if not p:
            errs.append(f'{iid}: no planned wave (plan)')
        else:
            if len(p) != 2 or p[0] > p[1]:
                errs.append(f'{iid}: plan {p} is not [first wave, last wave]')
            for w in p:
                if nwaves and w not in nwaves:
                    errs.append(f'{iid}: planned in wave {w}, which is not in meta.waves')
        for k in i.get('children') or []:
            if k not in by:
                errs.append(f'{iid}: child {k} does not exist')
            elif by[k].get('parent') != iid:
                errs.append(f'{iid}: child {k} has parent {by[k].get("parent")!r}')
        if i.get('parent') and (i['parent'] not in by or iid not in (by[i['parent']].get('children') or [])):
            errs.append(f'{iid}: parent {i["parent"]} does not list it as a child')
        a = wave_span(i)
        for n in its:
            b = wave_span(by[n])
            if a and b and a[0] < b[1]:
                errs.append(f'{iid} is planned from wave {a[0]} but needs {n}, which is planned until wave {b[1]}')
        for n in decs:
            w = dec_wave(ds[n])
            if a and w and a[0] < w:
                errs.append(f'{iid} is planned from wave {a[0]} but needs {n}, which is needed before wave {w}')
    for d in D['decisions']:
        for b in d.get('blocks') or []:
            if b not in by:
                errs.append(f'{d["id"]}: blocks {b}, which is no item')
        for k in ('authority', 'default_if_unanswered', 'blocked_behavior'):
            if not d.get(k):
                warns.append(f'{d["id"]}: no {k}')
        if not dec_wave(d):
            warns.append(f'{d["id"]}: no needed_before_wave')
    for c in find_cycles(depends(D)):
        errs.append('cycle in needs: ' + ' -> '.join(c))
    # writes overlaps: items that can run at the same time (no dependency between them)
    g = depends(D)
    its = [i for i in real_items(D) if i.get('writes') and i['status'] != 'done']
    for x in range(len(its)):
        for y in range(x + 1, len(its)):
            i, j = its[x], its[y]
            if i['id'] in ancestors(g, j['id']) or j['id'] in ancestors(g, i['id']):
                continue
            a, b = wave_span(i), wave_span(j)
            busy = i['status'] in ('doing', 'proving') and j['status'] in ('doing', 'proving')
            if busy or (a and b and a[0] <= b[1] and b[0] <= a[1]):
                ov = writes_overlap(i['writes'], j['writes'])
                if ov:
                    errs.append(f'{i["id"]} and {j["id"]} overlap in writes ({ov[0][0]} and {ov[0][1]}' + (f', {len(ov) - 1} more' if len(ov) > 1 else '') +
                                ') and can run at the same time: separate the files or make one need the other')
    e2, w2 = trace_problems(D)
    return errs + e2, warns + w2


def c_check(D, a):
    errs, warns = plan_problems(D)
    g = depends(D)
    real = {i['id']: i for i in real_items(D)}
    best = {}

    def depth(n):
        if n not in best:
            best[n] = 0
            best[n] = 1 + max([depth(m) for m in g.get(n, ()) if m in real] or [0])
        return best[n]
    chain = []
    if not any('cycle' in e for e in errs):
        end = max(real, key=depth, default=None)
        while end:
            chain.append(end)
            nxt = [m for m in g.get(end, ()) if m in real]
            end = max(nxt, key=depth, default=None)
        chain.reverse()
    print(f'{len(real)} items, {len(D["decisions"])} decisions, {sum(len(i.get("needs") or []) for i in D["items"])} needs, '
          f'{sum(1 for i in real.values() if i.get("writes"))} items with writes.')
    print(f'{len(D.get("requirements") or [])} requirements, {len(D.get("checks") or [])} checks, '
          f'{sum(len(i.get("gates_on") or []) for i in D["items"])} gates, {sum(len(i.get("failure_paths") or []) for i in D["items"])} failure paths.')
    if chain:
        print(f'Longest chain: {len(chain)} items: ' + ' -> '.join(chain))
    per = {}
    for i in real.values():
        sp = wave_span(i)
        if sp:
            per.setdefault(sp[0], []).append(i['id'])
    print('Items by first wave: ' + ', '.join(f'wave {w}: {len(v)}' for w, v in sorted(per.items())))
    for w in warns:
        print(f'  warning: {w}')
    for e in errs:
        print(f'  ERROR: {e}')
    print(f'{len(errs)} errors, {len(warns)} warnings')
    if errs:
        raise Refused('', 1)
    return False


def ready_items(D, wave=None):
    by = {i['id']: i for i in D['items']}
    ds = {d['id']: d for d in D['decisions']}
    cs = {c['id']: c for c in D.get('checks') or []}
    busy = [i for i in real_items(D) if i['status'] in ('doing', 'proving') and i.get('writes')]
    out = []
    for i in real_items(D):
        if i['status'] != 'todo':
            continue
        sp = wave_span(i)
        if wave is not None and not (sp and sp[0] <= wave <= sp[1]):
            continue
        its, decs, ext, unk = split_needs(D, i)
        if unk or any(by[n]['status'] != 'done' for n in its) or ext:
            continue
        if any(ds[n]['state'] != 'decided' for n in decs):
            continue
        if any(cs[v]['state'] != 'passed' for v in check_needs(D, i)):
            continue
        if any(i['id'] in (d.get('blocks') or []) and d['state'] != 'decided' for d in D['decisions']):
            continue
        clash = [(b['id'], w[0]) for b in busy if b['id'] != i['id'] for w in writes_overlap(i.get('writes') or [], b['writes'])[:1]]
        if clash:
            continue
        out.append(i)
    return out


def c_ready(D, a):
    rs = ready_items(D, a.wave)
    if not rs:
        print('nothing is ready' + (f' in wave {a.wave}' if a.wave else ''))
        return False
    for i in sorted(rs, key=lambda x: (wave_span(x) or (99, 99), x['id'])):
        sp = wave_span(i)
        print(f"{i['id']:<5} wave {sp[0] if sp else '-'}  {i.get('tier') or '-':<7} lane {i.get('lane') or '-'}  {i['title'][:70]}")
    print(f'{len(rs)} ready')
    return False


def c_writes(D, a):
    who = a.agent or 'lead'
    i = item(D, a.item)
    no_umbrella(i)
    w = i.setdefault('writes', [])
    adds = [glob_norm(x.strip()) if x.strip().endswith('/') else x.strip().replace('\\', '/') for x in a.add or [] if x.strip()]
    if not adds:
        print(json.dumps(w, indent=1))
        return False
    changed = False
    for g in adds:
        if a.remove and g in w:
            w.remove(g)
            changed = True
        elif not a.remove and g not in w:
            w.append(g)
            changed = True
    if changed:
        log(D, who, i['id'], 'plan', ('Writes removed: ' if a.remove else 'Writes added: ') + ', '.join(adds))
    print(f"{i['id']} writes: {', '.join(w) or 'none'}")
    return changed


def c_needs(D, a):
    who = a.agent or 'lead'
    i = item(D, a.item)
    no_umbrella(i)
    n = i.setdefault('needs', [])
    adds = [x.strip() if x.strip().startswith('ext:') else norm_item(x) for x in a.add or [] if x.strip()]
    changed = False
    for g in adds:
        if a.remove and g in n:
            n.remove(g)
            changed = True
        elif not a.remove and g not in n:
            n.append(g)
            changed = True
    if changed:
        log(D, who, i['id'], 'plan', ('Needs removed: ' if a.remove else 'Needs added: ') + ', '.join(adds))
    print(f"{i['id']} needs: {', '.join(n) or 'nothing'}")
    return changed


def git_files(sha):
    r = subprocess.run(['git', 'show', '--name-only', '--format=', sha], cwd=os.environ.get('TRACKER_GIT_DIR') or main_root(),
                       capture_output=True, text=True, timeout=30)
    return [x.strip() for x in r.stdout.splitlines() if x.strip()] if r.returncode == 0 else []


def c_check_writes(D, a):
    ids = []
    for x in (a.items or '').split(','):
        x = norm_item(x)
        if x:
            it = item(D, x)
            ids.extend(it.get('children') or [x])
    globs = [g for x in dict.fromkeys(ids) for g in (item(D, x).get('writes') or [])]
    if not globs:
        print('no writes declared for these items: nothing to compare')
        return False
    files = sorted({f for s in (a.commits or '').split(',') if s.strip() for f in git_files(s.strip())})
    pats = [glob_norm(g) for g in globs]
    bases = [glob_base(p).rsplit('/', 1)[0] for p in pats]
    out = []
    for f in files:
        if any(fnmatch.fnmatchcase(f, p) or globs_overlap(f, p) for p in pats):
            continue
        d = f.rsplit('/', 1)[0] if '/' in f else ''
        if f.rsplit('/', 1)[-1] == 'README.md' and any(b.startswith(d) or d.startswith(b) for b in bases if b or not d):
            continue  # the README of a folder the item works in
        out.append(f)
    for f in out:
        print(f'outside writes: {f}')
    if out:
        print(f"{len(out)} of {len(files)} files are outside the writes of {', '.join(dict.fromkeys(ids))} ({', '.join(globs)[:200]})")
        raise Refused('', 1)
    print(f'{len(files)} files, all inside the writes of {", ".join(dict.fromkeys(ids))}')
    return False


def c_status(D, a):
    items = [i for i in D['items'] if not i.get('children')]
    c = {k: sum(1 for i in items if i['status'] == k) for k in ST_NAME}
    m = D['meta']
    print(f"{m['title']}: {c['done']} of {len(items)} done, {c['proving']} proving, {c['doing']} in progress, {c['waiting']} waiting, {c['blocked']} blocked, {c['todo']} to do")
    print(f"Plan start (wave 1): {m['start_date'] or 'not set'}. Updated {m['updated']} by {m['updated_by']}. Agent runs {m['runs_used']} of {m['runs_planned']}.")
    for k in ('doing', 'proving', 'waiting', 'blocked'):
        for i in items:
            if i['status'] == k:
                extra = f" waits for {', '.join(i.get('waits') or i['needs'])}" if k in ('waiting', 'blocked') else (f" left: {i['left']}" if i.get('left') else '')
                print(f"  {ST_NAME[k]:<12} {i['id']:<4} {i['agent'] or '':<8} {i['title'][:60]}{extra}")
    op = [d['id'] for d in D['decisions'] if d['state'] in ('open', 'asked')]
    print(f"Decisions open: {', '.join(op) or 'none'}")
    for e in D['activity'][:5]:
        print(f"  {e['t'][:16]} {e['who']:<8} {e['item'] or '-':<4} {e['kind']:<8} {e['text'][:80]}")
    return False


def c_show(D, a):
    print(json.dumps(item(D, a.item), ensure_ascii=False, indent=1))
    return False


def c_check_agent(D, a):
    who = a.name
    ids = []
    for x in (a.items.split(',') if a.items else []):
        x = norm_item(x)
        if not x:
            continue
        it = next((i for i in D['items'] if i['id'] == x), None)
        if it is None:
            print(f'warn: unknown item {x} ignored')
            continue
        ids.extend(it.get('children') or [x])
    if not a.items:
        ids = [i['id'] for i in D['items'] if who in i['agents'] and not i.get('children')]
    since = parse_t(a.since) if a.since else None
    problems = []
    for iid in dict.fromkeys(ids):
        i = item(D, iid)
        mine = [e for e in D['activity'] if e['who'] == who and e['item'] == iid]
        st = since
        if st is None:
            starts = [parse_t(e['t']) for e in mine if e['kind'] == 'start']
            if not starts:
                problems.append(f'{iid}: no start recorded for {who}. Run: python tools/tracker.py start {iid} --agent {who}')
                continue
            st = max(starts)
        work = [e for e in mine if e['kind'] in KINDS_WORK and parse_t(e['t']) >= st]
        if not work:
            problems.append(f'{iid}: nothing recorded by {who} since its start. Run: python tools/tracker.py progress {iid} '
                            f'--agent {who} --note "what you did" --left "what is left" (or proof, commit, done, block)')
        if i['status'] in ('doing', 'proving'):
            ok = i.get('left') and i.get('left_by') == who and i.get('left_at') and parse_t(i['left_at']) >= st
            if not ok:
                problems.append(f"{iid} is still {ST_NAME[i['status']]}. Finish it with: python tools/tracker.py done {iid} --agent {who} "
                                f'(needs the proof and a commit), or say what is left: python tools/tracker.py progress {iid} '
                                f'--agent {who} --note "what you did" --left "what is left"')
    recorded = {c for i in D['items'] for c in i['commits']}
    for sha in [s.strip().lower() for s in (a.commits or '').split(',') if s.strip()]:
        if not any(sha.startswith(c) or c.startswith(sha) for c in recorded if len(c) >= 7):
            problems.append(f'commit {sha[:9]} is not recorded on any item. Run: python tools/tracker.py commit '
                            f'{ids[0] if ids else "ITEM"} {sha[:9]} --agent {who}')
    for p in problems:
        print(p)
    if problems:
        raise Refused('', 1)
    print(f'{who}: tracker complete for {", ".join(dict.fromkeys(ids)) or "no items"}')
    return False


# ---------- requirements, checks, links, failure paths (the plan template's traceability) ----------

CLAUSE = re.compile(r'^\s*([A-Za-z_]\w*)\s*(>=|<=|==|!=|>|<)\s*(-?\d+(?:\.\d+)?(?:[eE][-+]?\d+)?)\s*(.*?)\s*$')
OPS = {'>=': lambda x, y: x >= y, '<=': lambda x, y: x <= y, '==': lambda x, y: x == y, '!=': lambda x, y: x != y,
       '>': lambda x, y: x > y, '<': lambda x, y: x < y}


def parse_rule(rule):
    """'detection_rate >= 0.9 ratio and survivors == 0' -> [(name, op, number, unit)]; ValueError when it is not numeric."""
    out = []
    for part in re.split(r'\s+and\s+', rule or ''):
        m = CLAUSE.match(part)
        if not m:
            raise ValueError(f'{part.strip()!r} is not "name OP number [unit]" (OP is >= <= == != > <)')
        n, op, num, unit = m.groups()
        out.append((n, op, float(num) if re.search(r'[.eE]', num) else int(num), unit))
    if not out:
        raise ValueError('empty rule')
    if len({c[0] for c in out}) != len(out):
        raise ValueError('a metric appears twice in the rule')
    return out


def metrics_of(rule):
    return {n: {'op': op, 'threshold': num, 'unit': unit} for n, op, num, unit in parse_rule(rule)}


def fmt_num(x):
    return str(int(x)) if float(x).is_integer() else str(x)


def unparse(cl):
    return ' and '.join(f'{n} {op} {fmt_num(num)}' + (f' {u}' if u else '') for n, op, num, u in cl)


KINDS = ('automated', 'human_required', 'mixed')


def need_owner(a, what):
    if a.by != 'owner':
        raise Refused(f'{what} is the owner\'s: it changes only with --by owner, after the owner has said so in chat. '
                      'Agents never move a threshold to make a check pass')


def c_add(D, a):
    who = a.agent or 'lead'
    iid = norm_item(a.item)
    if not re.fullmatch(r'(?:\d+\.\d+|[A-Z]\d+)', iid):
        raise Refused('an item id looks like 2.8 or U1', 2)
    if any(i['id'] == iid for i in D['items']):
        raise Refused(f'{iid} exists')
    find(D['phases'], a.phase, 'phase')
    find(D['lanes'], a.lane, 'lane')
    release_ok(D, a.release)
    if a.tier not in ('haiku', 'sonnet', 'opus'):
        raise Refused('tier must be haiku, sonnet or opus', 2)
    needs = [x.strip() for x in (a.needs or '').split(',') if x.strip()]
    known = {i['id'] for i in D['items']} | {d['id'] for d in D['decisions']}
    bad = [x for x in needs if x not in known and not x.startswith('ext:')]
    if bad:
        raise Refused(f'unknown needs {", ".join(bad)}', 4)
    parent = norm_item(a.parent) if getattr(a, 'parent', None) else None
    if parent and not any(x['id'] == parent and not x.get('parent') for x in D['items']):
        raise Refused(f'parent {parent} is not a top-level item', 4)
    i = {'id': iid, 'phase': a.phase, 'lane': a.lane, 'title': a.title, 'what': a.what,
         'tags': [x.strip() for x in (a.tags or '').split(',') if x.strip()], 'audit': [], 'audit_note': None,
         'source': a.source, 'parent': parent, 'release': a.release, 'plan': [a.wave, a.wave], 'needs': needs, 'runs': '1',
         'status': 'todo', 'agent': None, 'agents': [], 'runs_used': 0,
         'proof': {'text': a.proof, 'before': 'pending', 'after': 'pending', 'test': None, 'reason': None},
         'commits': [], 'started_at': None, 'done_at': None, 'note': a.note, 'left': None, 'left_by': None, 'left_at': None,
         'waits': [], 'updated_at': now(), 'tier': a.tier, 'tier_note': None, 'writes': [], 'gates_on': [],
         'failure_paths': []}
    D['items'].append(i)
    log(D, who, iid, 'plan', f'Item {iid} added (wave {a.wave}, {a.release}, {a.tier}): {a.title}' + (f'. Source: {a.source}' if a.source else ''))
    print(f'{iid} added')
    return True


JOB_STATES = ('todo', 'doing', 'done')


def c_job(D, a):
    who = a.agent or 'lead'
    sched = D.get('schedule') or []
    lane = a.lane or 'H'
    hits = [(s, k) for s in sched for k in [lane] if a.text in (s.get(k) or [])]
    if a.what == 'add':
        if a.day is None:
            raise Refused('give --day N (the wave the job runs after)', 2)
        if hits:
            raise Refused(f'job {a.text!r} exists')
        s = next((s for s in sched if s.get('day') == a.day), None)
        if s is None:
            raise Refused(f'no schedule entry for wave {a.day}', 4)
        s.setdefault(lane, []).append(a.text)
    elif not hits:
        raise Refused(f'unknown job {a.text!r} in lane {lane}. Jobs: ' + '; '.join(t for s in sched for t in s.get(lane) or []), 4)
    if a.what == 'remove':
        for s, k in hits:
            s[k].remove(a.text)
        (D['meta'].get('jobs') or {}).pop(a.text, None)
    elif a.what in ('add', 'set'):
        st = a.state or 'todo'
        if st not in JOB_STATES:
            raise Refused('state must be todo, doing or done', 2)
        D['meta'].setdefault('jobs', {})[a.text] = {'state': st, 'at': now(), 'by': who}
    else:
        raise Refused('job takes add, set or remove', 2)
    log(D, who, None, 'plan', f'Job {a.what}: {a.text}' + (f' ({a.state})' if a.state else ''))
    print(f'job {a.what}: {a.text}')
    return True


def c_req(D, a):
    who = a.agent or 'lead'
    D.setdefault('requirements', [])
    if not re.fullmatch(r'R\d\d+', a.id):
        raise Refused('a requirement id looks like R01', 2)
    cur = next((r for r in D['requirements'] if r['id'] == a.id), None)
    if a.what == 'add':
        if cur:
            raise Refused(f'{a.id} exists: use req edit')
        if not a.text:
            raise Refused('give --text (what the owner must get)', 2)
        cur = {'id': a.id, 'text': '', 'why': '', 'checks': []}
        D['requirements'].append(cur)
    elif a.what == 'edit':
        if not cur:
            raise Refused(f'unknown requirement {a.id!r}', 4)
    else:
        raise Refused('req takes add or edit', 2)
    if a.text:
        cur['text'] = a.text
    if a.why is not None:
        cur['why'] = a.why
    if a.checks is not None:
        ids = [x.strip() for x in a.checks.split(',') if x.strip()]
        known = {c['id'] for c in D.get('checks') or []}
        bad = [v for v in ids if v not in known]
        if bad:
            raise Refused(f'unknown check {", ".join(bad)}. Define it first: check-def add', 4)
        cur['checks'] = ids
    log(D, who, None, 'plan', f'Requirement {a.id} {a.what}: {cur["text"][:100]} (checks {", ".join(cur["checks"]) or "none"})')
    print(f'{a.id} {a.what}ed' if a.what == 'edit' else f'{a.id} added')
    return True


def c_check_def(D, a):
    who = a.agent or 'lead'
    D.setdefault('checks', [])
    if not re.fullmatch(r'V\d\d+', a.id):
        raise Refused('a check id looks like V01', 2)
    cur = next((c for c in D['checks'] if c['id'] == a.id), None)
    if a.kind and a.kind not in KINDS:
        raise Refused('--kind is automated, human_required or mixed', 2)
    if a.what == 'add':
        if cur:
            raise Refused(f'{a.id} exists: use check-def edit')
        if not a.text or not a.how:
            raise Refused('give --text (what it proves) and --how (the command or procedure)', 2)
        kind = a.kind or 'automated'
        if kind != 'human_required' and not a.pass_rule:
            raise Refused('give --pass "name OP number [unit]" (a numeric rule), unless the kind is human_required', 2)
        cur = {'id': a.id, 'text': a.text, 'how': a.how, 'metrics': {}, 'pass': '', 'kind': kind, 'state': 'open',
               'evidence': None, 'history': []}
        D['checks'].append(cur)
        if a.pass_rule:
            try:
                cur['metrics'] = metrics_of(a.pass_rule)
            except ValueError as e:
                D['checks'].remove(cur)
                raise Refused(f'--pass: {e}', 2)
            cur['pass'] = unparse(parse_rule(a.pass_rule))
        msg = f'Check {a.id} defined: {a.text[:80]}' + (f' [{cur["pass"]}]' if cur['pass'] else ' [human]')
    elif a.what == 'edit':
        if not cur:
            raise Refused(f'unknown check {a.id!r}', 4)
        if a.threshold or a.pass_rule:
            need_owner(a, f'the threshold of {a.id}')
            cl = parse_rule(a.pass_rule or cur['pass'])
            if a.threshold:
                for t in a.threshold:
                    n, _, v = t.partition('=')
                    try:
                        v = float(v) if re.search(r'[.eE]', v) else int(v)
                    except ValueError:
                        raise Refused(f'--threshold wants name=number, got {t!r}', 2)
                    if n not in [c[0] for c in cl]:
                        raise Refused(f'{n!r} is no metric of {a.id} ({", ".join(c[0] for c in cl)})', 2)
                    cl = [(x, op, v if x == n else num, u) for x, op, num, u in cl]
            old = cur['pass']
            cur['pass'], cur['metrics'] = unparse(cl), metrics_of(unparse(cl))
            cur['state'] = 'open'  # the old evidence was against the old number
            cur['threshold_changed'] = {'at': now(), 'by': 'owner', 'from': old, 'to': cur['pass']}
            log(D, 'owner', None, 'plan', f'Threshold of {a.id} changed by the owner: "{old}" -> "{cur["pass"]}"; the check is open again')
        if a.text:
            cur['text'] = a.text
        if a.how:
            cur['how'] = a.how
        if a.kind:
            if a.kind != cur['kind'] and a.kind != 'human_required' and not cur['pass']:
                raise Refused('a check with no numeric rule stays human_required (set the rule with --pass --by owner)')
            cur['kind'] = a.kind
        msg = f'Check {a.id} edited'
    else:
        raise Refused('check-def takes add or edit', 2)
    log(D, who, None, 'plan', msg)
    print(msg)
    return True


def c_measure(D, a):
    who = need_agent(a)
    c = find(D.get('checks') or [], a.id, 'check')
    vals = {}
    for m in a.metric or []:
        n, eq, v = m.partition('=')
        try:
            vals[n.strip()] = float(v) if re.search(r'[.eE]', v) else int(v)
        except ValueError:
            raise Refused(f'--metric wants name=number, got {m!r}', 2)
    if not (a.commit or a.no_commit):
        raise Refused('give --commit SHA (the commit the numbers were measured on), or --no-commit REASON (a measure with no code)', 2)
    short = None
    if a.commit:
        short, _ = resolve_sha(a.commit)
    owner = a.by == 'owner'
    if c['kind'] == 'human_required':
        if not owner:
            raise Refused(f'{a.id} is human_required: only the owner passes it (--by owner --result pass|fail, after saying so in chat). '
                          'Until then it is pending_human')
        if a.result not in ('pass', 'fail'):
            raise Refused('give --result pass|fail', 2)
        ok = a.result == 'pass'
        pending = False
    else:
        cl = parse_rule(c['pass'])
        miss = [n for n, *_ in cl if n not in vals]
        if miss:
            raise Refused(f'give --metric for every number in the rule "{c["pass"]}": missing {", ".join(miss)}', 2)
        ok = all(OPS[op](vals[n], num) for n, op, num, u in cl)  # thresholds come from the stored rule, never from the call
        pending = ok and c['kind'] == 'mixed' and not owner
    ev = {'values': vals, 'commit': short, 'no_commit': a.no_commit, 'at': now(), 'by': who if not owner else 'owner',
          'result': 'pass' if ok else 'fail', 'rule': c['pass'], 'note': a.note}
    c['evidence'] = ev
    c.setdefault('history', []).append(ev)
    c['state'] = 'passed' if ok and not pending else 'failed' if not ok else 'open'
    txt = f'Check {a.id} measured: ' + ', '.join(f'{n}={fmt_num(v)}' for n, v in vals.items()) + f' -> {c["state"]}' + \
        (' (pending the owner: a mixed check)' if pending else '') + (f' at {short}' if short else f' ({a.no_commit})')
    log(D, who, None, 'measure', txt)
    print(txt)
    return True


def c_link(D, a):
    who = a.agent or 'lead'
    i = item(D, a.item)
    no_umbrella(i)
    known = {c['id'] for c in D.get('checks') or []}
    for key, ids in (('gates_on', a.gates), ('contributes_to', a.contributes)):
        if not ids:
            continue
        for v in ids:
            if v not in known:
                raise Refused(f'unknown check {v!r}. Known: ' + ', '.join(sorted(known)), 4)
        cur = i.setdefault(key, [])
        i[key] = sorted((set(cur) - set(ids)) if a.remove else (set(cur) | set(ids)))
        log(D, who, i['id'], 'plan', f'{key} {"minus" if a.remove else "plus"} {", ".join(ids)} -> {", ".join(i[key]) or "none"}')
    if not (a.gates or a.contributes):
        raise Refused('give --gates V## or --contributes V##', 2)
    print(f"{i['id']} gates_on {', '.join(i.get('gates_on') or []) or '-'}; contributes_to {', '.join(i.get('contributes_to') or []) or '-'}")
    return True


def c_fail_path(D, a):
    who = a.agent or 'lead'
    i = item(D, a.item)
    no_umbrella(i)
    ids = {x['id'] for x in D['items']}
    out = {}
    for k in ('holds', 'proceeds'):
        v = [x.strip() for x in (getattr(a, k) or '').split(',') if x.strip()]
        v = [norm_item(x) for x in v]
        bad = [x for x in v if x not in ids]
        if bad:
            raise Refused(f'--{k}: no such item {", ".join(bad)}', 4)
        out[k] = v
    p = {'if': a.if_, 'then': a.then, 'holds': out['holds'], 'proceeds': out['proceeds']}
    i.setdefault('failure_paths', []).append(p)
    touch(i, who)
    log(D, who, i['id'], 'plan', f'Failure path: if {a.if_[:70]}; holds {", ".join(out["holds"]) or "nothing"}; proceeds {", ".join(out["proceeds"]) or "nothing"}')
    print(f"{i['id']} has {len(i['failure_paths'])} failure path(s)")
    return True


def trace_problems(D):
    """Errors and warnings of the requirement, check, gate and failure-path data."""
    errs, warns = [], []
    reqs, chks = D.get('requirements') or [], D.get('checks') or []
    cid = {c['id'] for c in chks}
    by = {i['id']: i for i in D['items']}
    listed = set()
    for r in reqs:
        if not r.get('checks'):
            errs.append(f"{r['id']}: no check (a requirement with no check proves nothing)")
        for v in r.get('checks') or []:
            listed.add(v)
            if v not in cid:
                errs.append(f"{r['id']}: names check {v}, which does not exist")
    closed = {}
    for i in D['items']:
        for key in ('gates_on', 'contributes_to'):
            for v in i.get(key) or []:
                if v not in cid:
                    errs.append(f"{i['id']}: {key} names {v}, which does not exist")
        for v in i.get('gates_on') or []:
            closed.setdefault(v, []).append(i['id'])
        for n in i.get('needs') or []:
            if re.fullmatch(r'V\d\d+', n) and n not in cid:
                errs.append(f"{i['id']}: needs {n}, which does not exist")
        for fp in i.get('failure_paths') or []:
            for x in fp.get('holds', []) + fp.get('proceeds', []):
                if x not in by:
                    errs.append(f"{i['id']}: a failure path names {x}, which is no item")
        if i['status'] == 'done':
            for v in i.get('gates_on') or []:
                c = next((c for c in chks if c['id'] == v), None)
                if c and c['state'] != 'passed':
                    warns.append(f"{i['id']} is Done but its check {v} is {c['state']}")
    for c in chks:
        if c['id'] not in closed:
            errs.append(f"{c['id']}: no item gates on it (nothing closes this check)")
        if c['id'] not in listed:
            warns.append(f"{c['id']}: no requirement lists it")
        if c['kind'] not in KINDS:
            errs.append(f"{c['id']}: kind {c['kind']!r} is not one of {', '.join(KINDS)}")
        if c['kind'] == 'human_required':
            continue
        try:
            if metrics_of(c.get('pass')) != c.get('metrics'):
                errs.append(f"{c['id']}: its metrics differ from its pass rule (a threshold was edited by hand; only check-def edit --by owner changes it)")
        except ValueError as e:
            errs.append(f"{c['id']}: no numeric pass rule ({e})")
    nogate = [i['id'] for i in real_items(D) if i['status'] != 'done' and not i.get('gates_on')] if chks else []
    if nogate:
        warns.append(f"{len(nogate)} open items gate on no check: {', '.join(nogate)}")
    nofp = [i['id'] for i in real_items(D) if i['status'] != 'done' and i.get('plan') and not i.get('failure_paths')] if chks else []
    if nofp:
        warns.append(f"{len(nofp)} open items have no failure path: {', '.join(nofp)}")
    return errs, warns


def parser():
    P = argparse.ArgumentParser(prog='tracker.py', description='The one writer of the plan tracker.',
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    S = P.add_subparsers(dest='cmd', required=True, metavar='COMMAND')

    def sub(name, fn, *args, **kw):
        p = S.add_parser(name, help=kw.pop('help', None))
        p.add_argument('--agent', help='your agent name (from the brief)')
        p.set_defaults(fn=fn)
        for a in args:
            p.add_argument(a)
        return p

    p = sub('start', c_start, 'item', help='an agent starts work on an item')
    p.add_argument('--note'); p.add_argument('--at', help=argparse.SUPPRESS); p.add_argument('--agent-id', help=argparse.SUPPRESS)
    p.add_argument('--auto', action='store_true', help=argparse.SUPPRESS)
    p = sub('progress', c_progress, 'item', help='what was done, what is left')
    p.add_argument('--note', required=True); p.add_argument('--left')
    p = sub('proof', c_proof, 'item', help='the check that fails before and passes after')
    p.add_argument('--before', required=True, choices=['fail', 'pass', 'none'])
    p.add_argument('--after', required=True, choices=['fail', 'pass', 'pending'])
    p.add_argument('--test', required=True); p.add_argument('--reason'); p.add_argument('--note')
    p = sub('commit', c_commit, 'item', 'sha', help='record a commit'); p.add_argument('--note')
    p = sub('done', c_done, 'item', help='mark done (proof and a commit needed)')
    p.add_argument('--note'); p.add_argument('--no-commit', metavar='REASON')
    p = sub('wait', c_wait, 'item', help='waiting: goes on later by itself once X happens (blue)')
    p.add_argument('--waits', required=True); p.add_argument('--note', required=True)
    p = sub('block', c_block, 'item', help='blocked: cannot be done until X is fixed or decided (red)')
    p.add_argument('--waits', required=True); p.add_argument('--note', required=True)
    p = sub('unblock', c_unblock, 'item', help='ends Waiting or Blocked'); p.add_argument('--note')
    p = sub('note', c_note, 'item', help='a note on an item, or - for a general note'); p.add_argument('--note', required=True)
    p = sub('decision', c_decision, 'id', help='an owner decision')
    p.add_argument('--state', choices=['open', 'asked', 'decided']); p.add_argument('--answer')
    p.add_argument('--by', help='who decided: owner for the owner\'s decisions'); p.add_argument('--authority')
    p.add_argument('--default'); p.add_argument('--blocked'); p.add_argument('--before-wave', type=int)
    p = sub('rule', c_rule, 'id', help='a proposed rule')
    p.add_argument('--state', required=True, choices=['adopted', 'later', 'rejected', 'open']); p.add_argument('--note')
    p = sub('release', c_release, 'item', 'release', help='which release an item goes in')
    p.set_defaults(_rel=True)
    p = sub('release-add', c_release_add, 'release', help='add a release to the plan (a major such as 1.3.0)')
    p.add_argument('--note'); p.add_argument('--wave', type=int)
    p = sub('release-set', c_release_set, 'release', help='mark a release shipped (or open again)')
    p.add_argument('--state', required=True, choices=['open', 'shipped']); p.add_argument('--date'); p.add_argument('--note')
    p = sub('plan', c_plan, 'item', help='move an item to other waves (plan start and end)')
    p.add_argument('start', type=int); p.add_argument('end', type=int)
    p = sub('lead', c_lead, 'id', help='state of a private lead (one line, no details)')
    p.add_argument('--state', required=True, choices=list(ST_NAME))
    sub('plan-start', c_plan_start, 'date', help='set the date of wave 1')
    p = sub('wave', c_wave, 'what', help='add, open, close or rename a wave')
    p.add_argument('n', type=int); p.add_argument('--note'); p.add_argument('--name')
    p.set_defaults(_wave=True)
    p = sub('tier', c_tier, 'item', 'tier', help='model tier of an item (haiku, sonnet, opus)'); p.add_argument('--note')
    p = sub('add', c_add, 'item', help='add a new item (work found after the plan was written)')
    for k in ('--title', '--what', '--phase', '--lane', '--release', '--tier', '--proof'):
        p.add_argument(k, required=True)
    p.add_argument('--wave', type=int, required=True); p.add_argument('--tags'); p.add_argument('--needs')
    p.add_argument('--source'); p.add_argument('--note'); p.add_argument('--parent', help='a step of this top-level item')
    p = sub('job', c_job, 'what', 'text', help='a scheduled job (lane H nights): add, set its state, remove')
    p.add_argument('--day', type=int); p.add_argument('--lane'); p.add_argument('--state')
    p = sub('req', c_req, 'what', 'id', help='add or edit a requirement'); p.add_argument('--text'); p.add_argument('--why'); p.add_argument('--checks')
    p = sub('check-def', c_check_def, 'what', 'id', help='add or edit a check (numeric pass rule)')
    p.add_argument('--text'); p.add_argument('--how'); p.add_argument('--kind'); p.add_argument('--pass', dest='pass_rule')
    p.add_argument('--threshold', action='append', help='name=number (owner only)'); p.add_argument('--by')
    p = sub('measure', c_measure, 'id', help='record measured numbers of a check')
    p.add_argument('--metric', action='append'); p.add_argument('--commit'); p.add_argument('--no-commit', metavar='REASON')
    p.add_argument('--by'); p.add_argument('--result', choices=['pass', 'fail']); p.add_argument('--note')
    p = sub('link', c_link, 'item', help='checks an item gates on or feeds')
    p.add_argument('--gates', action='append'); p.add_argument('--contributes', action='append'); p.add_argument('--remove', action='store_true')
    p = sub('fail-path', c_fail_path, 'item', help='what happens when an item fails')
    p.add_argument('--if', dest='if_', required=True); p.add_argument('--then', required=True); p.add_argument('--holds'); p.add_argument('--proceeds')
    sub('check', c_check, help='validate the plan data')
    p = sub('ready', c_ready, help='items that can start now'); p.add_argument('--wave', type=int)
    p = sub('writes', c_writes, 'item', help='files an item may change'); p.add_argument('--add', action='append'); p.add_argument('--remove', action='store_true')
    p = sub('needs', c_needs, 'item', help='plan dependencies of an item'); p.add_argument('--add', action='append'); p.add_argument('--remove', action='store_true')
    p = sub('check-writes', c_check_writes, help='files of commits outside the items\' writes')
    p.add_argument('--items', required=True); p.add_argument('--commits', default='')
    sub('status', c_status, help='a short summary')
    sub('show', c_show, 'item', help='one item as JSON')
    p = sub('check-agent', c_check_agent, 'name', help='did this agent record its work (for the stop hook)')
    p.add_argument('--items'); p.add_argument('--since'); p.add_argument('--commits'); p.add_argument('--agent-id')
    return P


def main(argv=None):
    a = parser().parse_args(argv)
    if a.cmd == 'wave' and a.what not in ('open', 'close', 'rename', 'add'):
        print('tracker.py: wave takes add, open, close or rename, then the wave number', file=sys.stderr)
        return 2
    if a.cmd == 'tier' and a.tier not in ('haiku', 'sonnet', 'opus'):
        print('tracker.py: tier must be haiku, sonnet or opus', file=sys.stderr)
        return 2
    if (getattr(a, '_rel', False) or a.cmd == 'release-add') and not re.fullmatch(r'\d+\.\d+\.0|later|none', a.release):
        print('tracker.py: release must be a major such as 1.3.0, later or none (no x.y.z patch releases unless the owner calls a big bug)', file=sys.stderr)
        return 2
    path = data_file()
    try:
        if a.cmd in ('status', 'show', 'check-agent', 'check', 'ready', 'check-writes'):
            a.fn(read(path), a)
            return 0
        with Locked(path):
            D = read(path)
            if a.fn(D, a):
                write(path, D)
        return 0
    except Refused as e:
        if str(e):
            print(f'tracker.py: {e}', file=sys.stderr)
        return e.code


if __name__ == '__main__':
    sys.exit(main())
