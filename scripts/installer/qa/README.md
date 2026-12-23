# Checks of the Windows setup (`scripts/installer/qa/`)

Small checks of the setup's own steps and texts, run without installing BetterSPICE on the PC, and one real install for a PC set aside for it. The `.nsi` files build a test exe that runs one step of `src-tauri/installer/installer-hooks.nsh` on its own, silent, and writes its result to a file. Build them with `makensis` and the defines named at the top of each file.

## Files

| File | What it does |
|---|---|
| `all-users-test.py` | The real install for everyone: Program Files, the Start menu, an update by patch, an upgrade, the uninstaller. Needs administrator rights and a PC without BetterSPICE: started by hand on GitHub (`.github/workflows/windows-all-users.yml`). |
| `check-setup-text.py` | Checks the welcome page texts in `installer-hooks.nsh`: no beta or internal-testing wording, and the title and text are still there. Run `python scripts/installer/qa/check-setup-text.py`. |
| `full-hook-test.nsi` | Runs the Full setup's model-library step in a folder of its own, with no shortcuts, file types or registry keys. |
| `full-setup-test.py` | Installs the whole setup for everyone, updates it and removes it, with a scratch key in place of the registry. Run `python scripts/installer/qa/full-setup-test.py <installer.nsi of the Tauri bundler> <work folder>`. |
| `install-mode-test.nsi` | Runs the choice between just me and everyone alone, without asking for rights. |
| `install-mode-test.py` | Builds and runs `install-mode-test.nsi`: the switches, the default, a copy already there, the second start, the exit code and the uninstaller. Run `python scripts/installer/qa/install-mode-test.py <work folder>`. |
| `pspice-check-test.nsi` | Runs the setup's PSpice for TI server check alone and writes the result and HTTP code to a file. |
| `pspice-offline-test.nsi` | Runs the Full setup's search for the PSpice for TI install set beside the setup and writes the folder it found. |
