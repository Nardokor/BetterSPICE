#!/usr/bin/env python
"""The real install for everyone: Program Files, the Start menu, an update by patch, an upgrade by setup, the uninstaller.

  python scripts/installer/qa/all-users-test.py --old SETUP --old-version V [--new SETUP --new-version V] [--patch PATCH]
                                                [--scratch KEY [--app-uses-key]]

  --old      the setup that is installed first
  --new      the setup of the next version, run over it
  --patch    the patch from the old to the new version, signed with a key both builds trust
  --scratch  for a PC in daily use: the setups were compiled with BS_QA_REGISTRY=KEY (src-tauri/installer/install-mode.nsh).
             Needs no rights and leaves out Program Files, the shortcuts and the file rights.
  --app-uses-key  with --scratch: the app in the setups is a small stand-in that writes to KEY too

Without --scratch it needs administrator rights and a PC without BetterSPICE, as on the runner of
.github/workflows/windows-all-users.yml. It stops before it starts anything when either is missing, so Windows never asks.
Exit code 1 when a check failed.
"""
import argparse, ctypes, hashlib, json, os, secrets, subprocess, sys, tempfile, time, winreg

UNINST = r'Software\Microsoft\Windows\CurrentVersion\Uninstall\BetterSPICE'
CLASSES = r'Software\Classes'
TYPES = {'.bsc': 'BetterSPICE circuit', '.bspart': 'BetterSPICE part', '.bssym': 'BetterSPICE symbol'}
CIRCUIT = r'examples\basics\kirchhoff-two-loop-network-mesh-currents.bsc'
QUIET = 0x08000000
bad = 0


def check(what, ok, seen=''):
    global bad
    bad += not ok
    print(('ok      ' if ok else 'FAILED  ') + what + ('' if ok else f': {seen}'), flush=True)
    return ok


def run(args, wait=900, cwd=None):
    r = subprocess.run(args, capture_output=True, text=True, encoding='utf-8', errors='replace', timeout=wait, creationflags=QUIET,
                       stdin=subprocess.DEVNULL, cwd=cwd, env={**os.environ, 'BSPICE_PORT': '1'})
    return r.returncode, (r.stdout + r.stderr).strip()


def value(root, key, name=''):
    try:
        with winreg.OpenKey(root[0], root[1] + key, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as k:
            return winreg.QueryValueEx(k, name)[0]
    except OSError:
        return None


def there(root, key):
    try:
        winreg.CloseKey(winreg.OpenKey(root[0], root[1] + key, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY))
        return True
    except OSError:
        return False


def content(root, key):
    """Everything in a key: values with their types, subkeys the same way. None when it is not there."""
    try:
        with winreg.OpenKey(root[0], root[1] + key, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as k:
            subs, values, _ = winreg.QueryInfoKey(k)
            out = {winreg.EnumValue(k, i)[0] or '(default)': winreg.EnumValue(k, i)[1:] for i in range(values)}
            names = [winreg.EnumKey(k, i) for i in range(subs)]
    except OSError:
        return None
    return {**out, **{n + '\\': content(root, f'{key}\\{n}') for n in names}}


def files(folder):
    """Every file and its hash, without what belongs to the setup, the update step or this copy alone."""
    out = {}
    for base, _, names in os.walk(folder):
        for n in names:
            p = os.path.join(base, n)
            rel = os.path.relpath(p, folder)
            if rel.lower() not in ('uninstall.exe', 'update.json') and not rel.startswith('.bs-update'):
                with open(p, 'rb') as f:
                    out[rel] = hashlib.sha256(f.read()).hexdigest()
    return out


class Copy:
    def __init__(self, scratch, setup):
        self.scratch = scratch
        if scratch:
            self.pc, self.me = (winreg.HKEY_CURRENT_USER, scratch + '\\pc\\'), (winreg.HKEY_CURRENT_USER, scratch + '\\me\\')
            self.dir = os.path.join(os.path.dirname(setup), 'default folder')
        else:
            self.pc, self.me = (winreg.HKEY_LOCAL_MACHINE, ''), (winreg.HKEY_CURRENT_USER, '')
            self.dir = os.path.join(os.environ['ProgramW6432'], 'BetterSPICE')
        start = r'Microsoft\Windows\Start Menu\Programs\BetterSPICE.lnk'
        self.links = {'the Start menu of every user': os.path.join(os.environ['ProgramData'], start),
                      "every user's desktop": os.path.join(os.environ['PUBLIC'], 'Desktop', 'BetterSPICE.lnk')}
        self.types = None
        self.own_links = [os.path.join(os.environ['APPDATA'], start), os.path.join(os.environ['USERPROFILE'], 'Desktop', 'BetterSPICE.lnk')]

    def file_types(self):
        """The keys of the three extensions as they are now, for everyone and for this account."""
        return {f'{who} {ext}': content(root, rf'{CLASSES}\{ext}') for who, root in (('everyone', self.pc), ('me', self.me)) for ext in TYPES}

    def exe(self, name):
        return os.path.join(self.dir, name)

    def version(self):
        return run([self.exe('bspice.exe'), '--version'], 60)[1]

    def install(self, setup, *switches):
        t = time.time()
        code, out = run([setup, '/S', *switches, *(['/NS'] if self.scratch else [])])
        return check(f'{os.path.basename(setup)} /S {" ".join(switches)} ends with 0 ({time.time() - t:.0f} s)', code == 0, f'{code} {out}')

    def is_there(self, version):
        """What an install for everyone puts on the PC."""
        want = ['betterspice.exe', 'bspice.exe', 'uninstall.exe', r'vendor\ngspice\bin\ngspice.dll', r'parts\library', r'icons\filetypes\bsc.ico', CIRCUIT]
        miss = [w for w in want if not os.path.exists(self.exe(w))]
        if not check(f'the program is in {self.dir}', not miss, miss):
            return
        seen = self.version()
        check(f'bspice says {version}', seen.split()[1:2] == [version], seen)
        check(f'Windows lists version {version}', value(self.pc, UNINST, 'DisplayVersion') == version, value(self.pc, UNINST, 'DisplayVersion'))
        seen = value(self.pc, UNINST, 'UninstallString')
        check('it is in the list of installed apps, for everyone', seen == f'"{self.exe("uninstall.exe")}"' and value(self.pc, UNINST, 'AllUsers') == '1', seen)
        for ext, kind in TYPES.items():
            seen = value(self.pc, rf'{CLASSES}\{kind}\shell\open\command')
            check(f'{ext} opens in this copy for everyone', value(self.pc, rf'{CLASSES}\{ext}') == kind and seen == f'"{self.exe("betterspice.exe")}" "%1"', seen)
        check('nothing is registered for one user alone', not there(self.me, UNINST) and not there(self.me, CLASSES + r'\.bsc'))
        with tempfile.TemporaryDirectory() as t:
            code, out = run([self.exe('bspice.exe'), 'verify', '--all', self.exe(CIRCUIT)], 300, t)
            check('a circuit runs in the engine and in the ngspice of this copy, with equal results', code == 0 and '1 / 1 circuits' in out, f'{code} {out[-600:]}')
        if self.scratch:
            return
        for where, link in self.links.items():
            code, target = run(['powershell', '-NoProfile', '-NonInteractive', '-Command', f"(New-Object -ComObject WScript.Shell).CreateShortcut('{link}').TargetPath"], 60) if os.path.isfile(link) else (1, 'no shortcut')
            check(f'{where} starts it', target.lower() == self.exe('betterspice.exe').lower(), target)
        check('no shortcut for one user alone', not [p for p in self.own_links if os.path.exists(p)])
        # S-1-5-32-545 is the group Users, whatever its name in this Windows
        ps = f"$n=(New-Object Security.Principal.SecurityIdentifier 'S-1-5-32-545').Translate([Security.Principal.NTAccount]).Value; (Get-Acl '{self.dir}').Access | ? {{ $_.IdentityReference.Value -eq $n -and $_.AccessControlType -eq 'Allow' }} | % {{ [int64]$_.FileSystemRights }}"
        code, out = run(['powershell', '-NoProfile', '-NonInteractive', '-Command', ps], 60)
        rights = [int(x) for x in out.split() if x.lstrip('-').isdigit()]
        # write data, append, write attributes, delete, change rights, take ownership, generic all and generic write
        check('other users can read it and not change it', code == 0 and rights and not any(r & 0x500D0156 for r in rights), out)

    def listed(self):
        """The version and the size in KB in Windows' list of installed apps."""
        return value(self.pc, UNINST, 'DisplayVersion'), value(self.pc, UNINST, 'EstimatedSize')

    def patch_step(self, patch, version, old):
        """The update step of the app, started as the app starts it. Here this process has the rights already."""
        answer = secrets.token_hex(8)
        code, out = run([self.exe('betterspice.exe'), '--apply-patch', patch, '--from', old, '--answer', answer])
        try:
            with open(self.exe(r'.bs-update\answer.json'), encoding='utf-8') as f:
                a = json.load(f)
        except (OSError, ValueError) as e:
            a = {'error': f'no answer: {e} {out}'}
        return code, a if a.get('id') == answer else {'error': f'another answer: {a}'}

    def uninstall(self):
        command = value(self.pc, UNINST, 'UninstallString')
        if not check('Windows knows the uninstaller', bool(command)):
            return
        # the uninstaller goes on from a temporary copy of itself: -Wait ends when that copy has ended too
        exe = command.strip('"').replace("'", "''")
        run(['powershell', '-NoProfile', '-NonInteractive', '-Command', f"Start-Process -Wait -WindowStyle Hidden -FilePath '{exe}' -ArgumentList '/S'"], 300)
        left = [os.path.relpath(os.path.join(b, n), self.dir) for b, _, names in os.walk(self.dir) for n in names]
        check('the program folder is gone', not os.path.exists(self.dir), left[:10])
        check('it is off the list of installed apps', not there(self.pc, UNINST))
        keys = [kind for kind in TYPES.values() for root in (self.pc, self.me) if there(root, rf'{CLASSES}\{kind}')]
        check('our file types are gone', not keys, keys)
        now = self.file_types()
        for name, was in self.types.items():
            check(f'the key of {name} is as before the first install ({"not there" if was is None else was.get("(default)", ("no default",))[0] or "empty"})', now[name] == was, f'{now[name]}, before {was}')
        if not self.scratch:
            links = [p for p in [*self.links.values(), *self.own_links] if os.path.exists(p)]
            check('the shortcuts are gone', not links, links)
        folder = value(self.pc, r'Software\BetterSPICE\BetterSPICE')
        if folder:
            print(f'note    the setup remembers the folder for the next install: {folder}', flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--old', required=True)
    ap.add_argument('--old-version', required=True)
    ap.add_argument('--new', default='')
    ap.add_argument('--new-version', default='')
    ap.add_argument('--patch', default='')
    ap.add_argument('--scratch', default='')
    ap.add_argument('--app-uses-key', action='store_true')
    a = ap.parse_args()
    if (a.new or a.patch) and not a.new_version:
        ap.error('--new-version is missing')
    a.old, a.new, a.patch = (x and os.path.abspath(x) for x in (a.old, a.new, a.patch))
    for x in filter(None, (a.old, a.new, a.patch)):
        if not os.path.isfile(x):
            ap.error(f'{x} is not there')
    c = Copy(a.scratch, a.old)
    if not a.scratch:
        if not ctypes.windll.shell32.IsUserAnAdmin():
            sys.exit('Stopped: this needs administrator rights. Nothing was started.')
        if there(c.pc, UNINST) or there(c.me, UNINST) or os.path.exists(c.dir):
            sys.exit('Stopped: BetterSPICE is installed on this PC. Nothing was started.')
    else:
        if os.path.exists(c.dir) or there(c.pc, UNINST):
            sys.exit(f'Stopped: an earlier test left {c.dir} or its key. Nothing was started.')
        # the scratch key says WebView2 is there, so Microsoft's setup for it is never started
        with winreg.CreateKeyEx(c.pc[0], c.pc[1] + r'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}') as k:
            winreg.SetValueEx(k, 'pv', 0, winreg.REG_SZ, '999.0.0.0')
        # .bsc belongs to another program, as on a PC with Visual Studio, .bspart has entries and no default, .bssym is free
        for key, name, text in ((r'.bsc', '', 'Other.bsc.1'), (r'.bsc\PersistentHandler', '', '{098f2470-bae0-11cd-b579-08002b30bfeb}'), (r'.bsc', 'Content Type', 'text/plain'),
                                (r'.bspart\OpenWithProgids', 'Other.part', '')):
            with winreg.CreateKeyEx(c.pc[0], rf'{c.pc[1]}{CLASSES}\{key}') as k:
                winreg.SetValueEx(k, name, 0, winreg.REG_SZ, text)
    try:
        steps(a, c)
    finally:
        if a.scratch:
            run(['reg', 'delete', 'HKCU\\' + a.scratch, '/f'], 60)


def steps(a, c):
    patched = size = None
    c.types = c.file_types()
    ours = [n for n, k in c.types.items() if k and k.get('(default)', ('',))[0] in TYPES.values()]
    if ours:
        sys.exit(f'Stopped: BetterSPICE is still named by {ours}. Nothing was started.')

    print(f'-- install {a.old_version} for everyone', flush=True)
    if not c.install(a.old, '/AllUsers'):
        return
    c.is_there(a.old_version)

    if a.patch:
        print(f'-- the update step, {a.old_version} to {a.new_version}', flush=True)
        before = files(c.dir)
        with tempfile.TemporaryDirectory() as t:
            data = bytearray(open(a.patch, 'rb').read())
            data[len(data) * 3 // 4] ^= 1
            broken = os.path.join(t, 'broken.exe')
            with open(broken, 'wb') as f:
                f.write(data)
            code, r = c.patch_step(broken, a.new_version, a.old_version)
        check('a patch with one changed bit is refused', code == 1 and bool(r.get('error')) and not r['error'].startswith(('no answer', 'another answer')), (code, r))
        check('and changes nothing', files(c.dir) == before and c.listed()[0] == a.old_version, c.listed())
        code, r = c.patch_step(a.patch, a.new_version, a.old_version)
        done = r.get('applied') or {}
        check(f'the patch is applied ({done.get("changed")} files)', code == 0 and done.get('version') == a.new_version, (code, r))
        check(f'bspice says {a.new_version}', c.version().split()[1:2] == [a.new_version], c.version())
        if a.scratch and not a.app_uses_key:
            print('note    not checked: the version Windows lists after the update step (this app writes to the real list)', flush=True)
        else:
            check(f'Windows lists version {a.new_version}', c.listed()[0] == a.new_version, c.listed())
            size = c.listed()[1]
        patched = files(c.dir)
        print('-- uninstall the patched copy', flush=True)
        c.uninstall()
        print('-- the patch file run on its own', flush=True)
        c.install(a.old, '/AllUsers')
        # --dir on a PC in daily use: the patch looks for installed copies in the real registry
        code, out = run([a.patch, '--yes', *(['--dir', c.dir] if a.scratch else [])])
        check('it finds the copy and updates it', code == 0 and f'now says version {a.new_version}' in out, f'{code} {out[-600:]}')
        if a.scratch:
            c.uninstall()
        else:
            c.is_there(a.new_version)
            c.uninstall()

    if a.new:
        print(f'-- the {a.new_version} setup over {a.old_version}', flush=True)
        if c.install(a.old, '/AllUsers') and c.install(a.new):  # no switch: it follows the copy that is there
            c.is_there(a.new_version)
            if patched is not None:
                now = files(c.dir)
                differ = sorted(k for k in now.keys() | patched.keys() if now.get(k) != patched.get(k))
                check(f'the patched copy had the same {len(now)} files', not differ, f'{len(differ)} differ: {differ[:8]}')
            if size is not None:
                # the setup and the update step round to whole KB on their own
                check('and Windows listed the same size', abs(size - c.listed()[1]) <= 2, (size, c.listed()[1]))
    if there(c.pc, UNINST):
        print('-- uninstall', flush=True)
        c.uninstall()


if __name__ == '__main__':
    main()
    print('install for everyone: all passed' if not bad else f'install for everyone: {bad} FAILED', flush=True)
    sys.exit(1 if bad else 0)
