"""Check the setup's "just me" or "everyone" choice (src-tauri/installer/install-mode.nsh): the switches, the default, a
copy that is already there, the second start as administrator (only written down, never made) and an exit code. Installs
nothing and shows no window; one key of its own under HKCU\\Software is made and deleted again. Windows only.
Run: python scripts/installer/qa/install-mode-test.py <work folder> [makensis.exe]"""
import os, pathlib, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parents[3]
HIDDEN = 0x08000000
NONE = r'Software\BetterSPICE-QA\no-such-copy'
WINDOWS_UNINSTALL = r'Software\Microsoft\Windows\CurrentVersion\Uninstall'


def a_key_of(hive, flag):
    """An uninstall key some other program really has in this hive and not in the other: stands in for a copy of ours."""
    import winreg
    other = winreg.HKEY_LOCAL_MACHINE if hive == winreg.HKEY_CURRENT_USER else winreg.HKEY_CURRENT_USER
    with winreg.OpenKey(hive, WINDOWS_UNINSTALL, 0, winreg.KEY_READ | flag) as k:
        for i in range(winreg.QueryInfoKey(k)[0]):
            name = winreg.EnumKey(k, i)
            try:
                with winreg.OpenKey(k, name) as s:
                    winreg.QueryValueEx(s, 'UninstallString')
            except OSError:
                continue
            try:
                winreg.OpenKey(other, WINDOWS_UNINSTALL + '\\' + name, 0, winreg.KEY_READ | flag)
            except OSError:
                return WINDOWS_UNINSTALL + '\\' + name
    return None


def main():
    import winreg
    work = pathlib.Path(sys.argv[1]).resolve()
    nsis = sys.argv[2] if len(sys.argv) > 2 else os.path.expandvars(r'%LOCALAPPDATA%\tauri\NSIS\makensis.exe')
    work.mkdir(parents=True, exist_ok=True)
    failed = 0

    def build(name, key, code=0, extra=()):
        exe = work / f'{name}.exe'
        r = subprocess.run([nsis, '/V2', f'/DROOT={ROOT}', f'/DOUTFILE={exe}', f'/DUNINSTKEY={key}', *([] if code is None else [f'/DBS_QA_NO_ELEVATE={code}']), *extra, str(ROOT / 'scripts/installer/qa/install-mode-test.nsi')],
                           capture_output=True, text=True, timeout=60, creationflags=HIDDEN)
        if r.returncode:
            sys.exit(f'makensis: {r.stdout}{r.stderr}')
        return exe

    def run(exe, line):
        out = {}
        for f in ('mode.txt', 'elevate.txt'):
            (work / f).unlink(missing_ok=True)
        p = subprocess.run(f'"{exe}" {line}', timeout=30, creationflags=HIDDEN)
        out['code'] = p.returncode
        for f in ('mode.txt', 'elevate.txt'):
            if (work / f).exists():
                out[f] = (work / f).read_text(encoding='utf-16')
        return out

    def check(what, got, mode=None, folder=None, again=None, code=0):
        nonlocal failed
        m = got.get('mode.txt', '|||').split('|')
        ok = got['code'] == code and (m[0] or None) == mode and got.get('elevate.txt', '|').split('|')[1] == (again or '')
        if folder:
            ok = ok and m[1].lower() == folder.lower()
        failed += not ok
        print(('ok    ' if ok else 'FAILED') + f' {what}: {got}', flush=True)

    mine = os.path.expandvars(r'%LOCALAPPDATA%\BetterSPICE')
    new = build('new', NONE)
    check('no switch, new PC: just me', run(new, '/S'), 'CurrentUser', mine)
    check('/CurrentUser', run(new, '/S /CurrentUser'), 'CurrentUser', mine)
    check('/AllUsers asks for rights', run(new, '/S /AllUsers'), again='/AllUsers /S /AllUsers')
    check('switch first, small letters', run(new, '/allusers /S'), again='/AllUsers /allusers /S')
    check('passive', run(new, '/P /AllUsers'), again='/AllUsers /P /AllUsers')
    check('a folder with a space, /D= stays last', run(new, r'/S /AllUsers /D=D:\My Tools\BetterSPICE'), again=r'/AllUsers /S /AllUsers /D=D:\My Tools\BetterSPICE')
    check('/D= for just me', run(new, r'/S /D=D:\My Tools\BetterSPICE'), 'CurrentUser', r'D:\My Tools\BetterSPICE')
    check('a longer word is no switch', run(new, '/S /AllUsersX'), 'CurrentUser', mine)
    check('half a word is no switch', run(new, '/S /All'), 'CurrentUser', mine)
    check('both: just me', run(new, '/S /AllUsers /CurrentUser'), 'CurrentUser', mine)
    check('the exit code comes back', run(build('refused', NONE, 1223), '/S /AllUsers'), again='/AllUsers /S /AllUsers', code=1223)
    both64 = winreg.KEY_WOW64_64KEY
    k = a_key_of(winreg.HKEY_LOCAL_MACHINE, both64)
    if k:
        everyone = build('everyone', k)
        check('an all-users copy, no switch: follows it', run(everyone, '/S'), again='/AllUsers /S')
        check('an all-users copy, /CurrentUser', run(everyone, '/S /CurrentUser'), 'CurrentUser', mine)
    else:
        failed += 1
        print('FAILED no program in HKLM to stand in for an all-users copy')
    k = a_key_of(winreg.HKEY_CURRENT_USER, both64)
    if k:
        check('my own copy, no switch: stays just me', run(build('mine', k), '/S'), 'CurrentUser', mine)
    else:
        print('skipped: no program in HKCU to stand in for an own copy')
    # the second start really made, with Windows' plain "open" in place of the rights question
    for f in ('second.flag', 'second.txt'):
        (work / f).unlink(missing_ok=True)
    real = build('real', NONE, None, ['/DBS_ELEVATE_VERB=open'])
    p = subprocess.run(f'"{real}" /S /AllUsers /D=D:\\My Tools\\BetterSPICE', timeout=30, creationflags=HIDDEN)
    second = (work / 'second.txt').read_text(encoding='utf-16') if (work / 'second.txt').exists() else ''
    ok = p.returncode == 42 and second.endswith('/AllUsers /S /AllUsers|D:\\My Tools\\BetterSPICE')
    failed += not ok
    print(('ok    ' if ok else 'FAILED') + f' the second start runs, is waited for and its code comes back: {p.returncode} {second}', flush=True)
    (work / 'second.flag').unlink(missing_ok=True)

    # the uninstaller: which copy is it, and does it start the one in the install folder again (HKCU stands in for HKLM)
    key = r'Software\BetterSPICE-QA-install-mode'
    folder = work / 'installed copy'
    setup = build('withun', key, 0, ['/DWITH_UNINSTALLER', '/DBS_MACHINE_ROOT=HKCU'])
    run(setup, f'/S /CurrentUser /D={folder}')
    un = folder / 'uninstall.exe'

    def uninstall(line):
        for f in ('mode.txt', 'elevate.txt'):
            (folder / f).unlink(missing_ok=True)
        subprocess.run(f'"{un}" {line} _?={folder}', timeout=30, creationflags=HIDDEN)
        return {f: (folder / f).read_text(encoding='utf-16') for f in ('mode.txt', 'elevate.txt') if (folder / f).exists()}

    got = uninstall('/S')
    ok = got == {'mode.txt': f'CurrentUser|{folder}'}
    failed += not ok
    print(('ok    ' if ok else 'FAILED') + f' uninstall of my own copy: {got}', flush=True)
    try:
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, key) as k:
            winreg.SetValueEx(k, 'UninstallString', 0, winreg.REG_SZ, f'"{un}"')
        got = uninstall('/S')
        ok = got == {'elevate.txt': f'{un}|/S _?={folder}'}
        failed += not ok
        print(('ok    ' if ok else 'FAILED') + f' uninstall of the all-users copy asks for rights: {got}', flush=True)
    finally:
        winreg.DeleteKey(winreg.HKEY_CURRENT_USER, key)
    print('install mode: ' + ('FAILED ' + str(failed) if failed else 'all passed'))
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
