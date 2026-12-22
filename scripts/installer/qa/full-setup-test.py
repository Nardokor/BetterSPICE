#!/usr/bin/env python
"""The whole Windows setup, installed for everyone and removed again, without touching this PC's registry.

  python scripts/installer/qa/full-setup-test.py <installer.nsi made by the Tauri bundler> <work folder> [makensis]

Compiles Tauri's own installer.nsi (<cargo target>/release/nsis/x64/installer.nsi, left there by `tauri bundle` or
`tauri build`) with BS_QA_REGISTRY: the setup then uses a scratch key in place of HKCU and HKLM and goes on as if it had
administrator rights, and its default folder is one beside it (src-tauri/installer/install-mode.nsh). It installs silently into the work folder with /D= and /NS
(no shortcuts), and the test reads the files and the keys. No permission question, nothing outside the work folder.
Not proven here: Windows' own permission question, Program Files, the Start menu entries.
A just me install is not run: its keys do not reach the scratch key once the setup has looked for a running copy.
"""
import os, shutil, subprocess, sys, winreg

NSI, WORK = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
MAKENSIS = sys.argv[3] if len(sys.argv) > 3 else os.path.join(os.environ['LOCALAPPDATA'], 'tauri', 'NSIS', 'makensis.exe')
ROOT = r'Software\BetterSPICE-setup-test'
UNINST = r'Software\Microsoft\Windows\CurrentVersion\Uninstall\BetterSPICE'
QUIET = 0x08000000
bad = 0


def check(what, ok, seen=''):
    global bad
    bad += not ok
    print(('ok      ' if ok else 'FAILED  ') + what + ('' if ok else f': {seen}'), flush=True)


def value(who, key, name=''):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, rf'{ROOT}\{who}\{key}', 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as k:
            return winreg.QueryValueEx(k, name)[0]
    except OSError:
        return None


def wipe(key):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key, 0, winreg.KEY_ALL_ACCESS) as k:
            subs = [winreg.EnumKey(k, i) for i in range(winreg.QueryInfoKey(k)[0])]
    except OSError:
        return
    for s in subs:
        wipe(key + '\\' + s)
    winreg.DeleteKey(winreg.HKEY_CURRENT_USER, key)


def fresh():
    """An empty scratch key that says WebView2 is there, so that Microsoft's setup for it is never started."""
    wipe(ROOT)
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, rf'{ROOT}\pc\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}}') as k:
        winreg.SetValueEx(k, 'pv', 0, winreg.REG_SZ, '999.0.0.0')


def run(line, wait=120):
    return subprocess.run(line, timeout=wait, creationflags=QUIET, stdin=subprocess.DEVNULL).returncode


os.makedirs(WORK, exist_ok=True)
r = subprocess.run([MAKENSIS, '-INPUTCHARSET', 'UTF8', '-V2', f'-DBS_QA_REGISTRY={ROOT}', NSI], capture_output=True, text=True, creationflags=QUIET)
check('the setup compiles', r.returncode == 0, r.stdout[-600:] + r.stderr[-300:])
if r.returncode:
    sys.exit(1)
REAL = [os.path.join(os.environ['LOCALAPPDATA'], 'BetterSPICE'), os.path.join(os.environ['ProgramFiles'], 'BetterSPICE')]
before = [os.path.exists(p) and os.stat(p).st_mtime_ns for p in REAL]
setup = os.path.join(WORK, 'setup.exe')
shutil.copyfile(os.path.join(os.path.dirname(NSI), 'nsis-output.exe'), setup)
try:
    for who, other, switch, mark in (('pc', 'me', '/AllUsers ', 'AllUsers'),):
        inst = os.path.join(WORK, f'in stalled {who}')
        shutil.rmtree(inst, ignore_errors=True)
        fresh()
        code = run(f'"{setup}" /S {switch}/NS /D={inst}')
        exe = os.path.join(inst, 'betterspice.exe')
        print(f'-- {mark}: exit code {code}', flush=True)
        check('the program and its uninstaller are there', code == 0 and os.path.isfile(exe) and os.path.isfile(os.path.join(inst, 'uninstall.exe')), code)
        check('it is in the list of installed apps', value(who, UNINST, 'UninstallString') == f'"{inst}\\uninstall.exe"', value(who, UNINST, 'UninstallString'))
        check('the mode is kept for the next setup', value(who, UNINST, mark) == '1', value(who, UNINST, mark))
        check('.bsc opens in this copy', value(who, r'Software\Classes\BetterSPICE circuit\shell\open\command') == f'"{exe}" "%1"', value(who, r'Software\Classes\BetterSPICE circuit\shell\open\command'))
        check('nothing for the other kind', value(other, UNINST, 'UninstallString') is None and value(other, r'Software\Classes\.bsc') is None)
        # the next setup, with no switch and no folder, updates this copy
        if os.path.isfile(exe):
            os.remove(exe)
        code = run(f'"{setup}" /S /NS')
        check('a setup without switches updates this copy', code == 0 and os.path.isfile(exe), code)
        code = run(f'"{inst}\\uninstall.exe" /S _?={inst}')
        left = sorted(os.listdir(inst)) if os.path.isdir(inst) else []
        check('the uninstaller removes it', code == 0 and value(who, UNINST, 'UninstallString') is None and value(who, r'Software\Classes\.bsc') is None and left in ([], ['uninstall.exe']), (code, left))
        shutil.rmtree(inst, ignore_errors=True)
finally:
    wipe(ROOT)
check('the real install folders are as before', before == [os.path.exists(p) and os.stat(p).st_mtime_ns for p in REAL])
check('nothing went to the default folder', not os.path.exists(os.path.join(WORK, 'default folder')))
print('full setup: all passed' if not bad else f'full setup: {bad} FAILED', flush=True)
sys.exit(1 if bad else 0)
