#!/usr/bin/env python
"""Release gate: every shipped language pack is complete and made for the version before installers are built or a
release is published.

  python tools/release/lang_gate.py check <version> [--commit C]   the gate (exit 1 with what to do)
  python tools/release/lang_gate.py update <version>               make the packs of the working tree ready:
      writes en.json for <version> (tools/text/en-pack.mjs), drops from each pack the texts the app no longer has
      (a text en.json lacks but the app's source or data still holds stays: tools/text/still-shown.mjs),
      writes each pack's missing texts to target/lang-missing/<id>.json ({"English text": ""}) for translation, and
      sets _version to <version> on every pack with nothing missing
  python tools/release/lang_gate.py merge <id> <file>              puts the translations of <file> (same form, values
      filled in) into ui/public/lang/<id>.json, then run update again

check passes when en.json is the English of the app (en-pack.mjs --check, run on the working tree, so HEAD must be the
commit) and has _version <version>, and every pack of lang/index.json has no missing, extra, empty or wrongly filled
text (tools/text/pack-check.mjs --app) and _version <version>. Called by scripts/release/lib.sh (every build script),
release.py publish and scripts/web/deploy-app.sh. LANG_GATE_SKIP_EN_CHECK=<reason> skips only the en-pack check (a
rebuild of an older commit); the reason is printed.
"""
import json, os, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
LANG = 'ui/public/lang'
NODE = os.environ.get('NODE', 'node')


def read(path, commit):
    if commit:
        r = subprocess.run(['git', '-C', ROOT, 'show', f'{commit}:{path}'], capture_output=True, timeout=60)
        if r.returncode != 0:
            raise FileNotFoundError(f'{path} is not in {commit[:9]}')
        return r.stdout.decode('utf-8')
    return open(os.path.join(ROOT, path), encoding='utf-8').read()


def load(text):
    return json.loads(text.lstrip('﻿'))


def pack_check(pack_text, en_text):
    with tempfile.TemporaryDirectory() as d:
        p, e = os.path.join(d, 'pack.json'), os.path.join(d, 'en.json')
        open(p, 'w', encoding='utf-8').write(pack_text)
        open(e, 'w', encoding='utf-8').write(en_text)
        r = subprocess.run([NODE, os.path.join(ROOT, 'tools', 'text', 'pack-check.mjs'), p, '--en', e, '--app', '--json'],
                           capture_output=True, text=True, encoding='utf-8', timeout=120)
        if not r.stdout.strip():
            sys.exit(f'lang gate: tools/text/pack-check.mjs gave no answer (exit {r.returncode}): {r.stderr.strip()[-600:]}')
        return json.loads(r.stdout)


def problems(version, en, packs):
    """en: the en.json object. packs: {id: (pack object, pack-check result)}. Returns the list of problems."""
    out = []
    if en.get('_version') != version:
        out.append(f'en.json is for {en.get("_version")}, not {version}')
    for pid, (pack, r) in packs.items():
        if pack.get('_version') != version:
            out.append(f'{pid}.json is for {pack.get("_version")}, not {version}')
        for kind, label in (('missing', 'missing'), ('extra', 'no longer in the app'), ('empty', 'empty'), ('badFills', 'with wrong {x} fills')):
            n = len(r.get(kind) or [])
            if n:
                out.append(f'{pid}.json: {n} texts {label}')
    return out


def ids_of(index_text):
    ids = load(index_text)
    return [i for i in ids if isinstance(i, str) and i != 'en']


def cmd_check(version, commit):
    head = subprocess.run(['git', '-C', ROOT, 'rev-parse', 'HEAD'], capture_output=True, text=True, timeout=30).stdout.strip()
    full = None
    if commit:
        full = subprocess.run(['git', '-C', ROOT, 'rev-parse', '--verify', f'{commit}^{{commit}}'], capture_output=True, text=True, timeout=30).stdout.strip()
        if not full:
            sys.exit(f'lang gate: commit {commit} not found')
    out = []
    skip = os.environ.get('LANG_GATE_SKIP_EN_CHECK', '')
    if skip:
        print(f'lang gate: en-pack check skipped ({skip})')
    elif full and full != head:
        out.append(f'HEAD is {head[:9]}, not {full[:9]}: check out the commit, or set LANG_GATE_SKIP_EN_CHECK=<reason>')
    else:
        r = subprocess.run([NODE, os.path.join(ROOT, 'tools', 'text', 'en-pack.mjs'), '--check'], capture_output=True,
                           text=True, encoding='utf-8', timeout=300, cwd=ROOT)
        if r.returncode != 0:
            out.append('en.json is not the English of the app: ' + (r.stdout.strip().splitlines() or ['en-pack.mjs --check failed'])[-1])
    en_text = read(f'{LANG}/en.json', full)
    packs = {}
    for pid in ids_of(read(f'{LANG}/index.json', full)):
        t = read(f'{LANG}/{pid}.json', full)
        packs[pid] = (load(t), pack_check(t, en_text))
    out += problems(version, load(en_text), packs)
    if out:
        print(f'lang gate {version}: FAIL')
        for p in out:
            print('  ' + p)
        print(f'  fix: python tools/release/lang_gate.py update {version}, translate target/lang-missing/*.json, '
              'merge each (lang_gate.py merge <id> <file>), update again, commit')
        return 1
    print(f'lang gate {version}: {len(packs)} packs complete ({", ".join(packs)}), en.json current')
    return 0


def cmd_update(version):
    r = subprocess.run([NODE, os.path.join(ROOT, 'tools', 'text', 'en-pack.mjs'), '--version', version], cwd=ROOT, timeout=300)
    if r.returncode != 0:
        sys.exit('en-pack.mjs failed')
    en_text = read(f'{LANG}/en.json', None)
    outdir = os.path.join(ROOT, 'target', 'lang-missing')
    os.makedirs(outdir, exist_ok=True)
    for pid in ids_of(read(f'{LANG}/index.json', None)):
        path = os.path.join(ROOT, LANG, pid + '.json')
        text = read(f'{LANG}/{pid}.json', None)
        pack, res = load(text), pack_check(text, en_text)
        drop = set(res.get('extra') or []) | set(res.get('empty') or [])
        pack = {k: v for k, v in pack.items() if k not in drop}
        missing = res.get('missing') or []
        miss_file = os.path.join(outdir, pid + '.json')
        if missing:
            json.dump({k: '' for k in missing}, open(miss_file, 'w', encoding='utf-8'), ensure_ascii=False, indent=1)
        elif os.path.exists(miss_file):
            os.remove(miss_file)
        if not missing and not res.get('badFills'):
            pack['_version'] = version
        json.dump(pack, open(path, 'w', encoding='utf-8', newline='\n'), ensure_ascii=False, indent=1)
        print(f'{pid}: dropped {len(drop)}, kept {len(res.get("kept") or [])} that en.json lacks and the app still has, missing {len(missing)}, wrong fills {len(res.get("badFills") or [])}, '
              f'_version {pack.get("_version")}' + (f' -> translate {os.path.relpath(miss_file, ROOT)}' if missing else ''))
    return 0


def cmd_merge(pid, file):
    path = os.path.join(ROOT, LANG, pid + '.json')
    pack = load(open(path, encoding='utf-8').read())
    en = load(read(f'{LANG}/en.json', None))
    add = load(open(file, encoding='utf-8').read())
    n = 0
    for k, v in add.items():
        if k in en and not k.startswith('_') and isinstance(v, str) and v.strip():
            pack[k] = v
            n += 1
    json.dump(pack, open(path, 'w', encoding='utf-8', newline='\n'), ensure_ascii=False, indent=1)
    print(f'{pid}: {n} texts merged')
    return 0


def main(argv):
    if len(argv) >= 2 and argv[0] == 'check':
        commit = argv[argv.index('--commit') + 1] if '--commit' in argv else None
        return cmd_check(argv[1], commit)
    if len(argv) == 2 and argv[0] == 'update':
        return cmd_update(argv[1])
    if len(argv) == 3 and argv[0] == 'merge':
        return cmd_merge(argv[1], argv[2])
    sys.exit(__doc__)


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
