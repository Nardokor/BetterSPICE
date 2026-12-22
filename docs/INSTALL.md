# Install, requirements and uninstall

For people who want to use BetterSPICE. The downloads are on the [releases page](https://github.com/arwidcool/BetterSPICE/releases) and in
the table in the [README](../README.md#get-betterspice). After the install, [QUICK_START.md](QUICK_START.md) takes you to a first simulation.
Nothing to install? [app.bspicesim.com](https://app.bspicesim.com) runs the same program in a browser with fewer models.

**Full** includes the vendor model library, **App only** is the program alone (the library can be added later). Every release file has a
checksum in `SHA256SUMS.txt` on the release: `certutil -hashfile <file> SHA256` on Windows, `shasum -a 256 <file>` on a Mac,
`sha256sum <file>` on Linux.

## Requirements

| | |
|---|---|
| Windows | Windows 10 or 11, 64-bit (x64). The app uses Microsoft's WebView2, which Windows 11 and an up-to-date Windows 10 already have. The setup carries Microsoft's small WebView2 installer for a PC that lacks it, and that one needs an internet connection once |
| macOS | macOS 11 or later, Apple Silicon (M1 or newer). No Intel Mac build |
| Linux | 64-bit (x86-64). Built and tested on Ubuntu 24.04 and current Arch Linux; needs WebKitGTK 4.1 (the packages name it). Other distributions, Wayland and a real GPU are not tested |
| NixOS | the flake and the prebuilt closure of the release |
| Disk | App only: the download is about 70 to 90 MB per system. Full: the download is 0.8 to 1.1 GB, and the library, 208,493 files, takes several GB once unpacked (the NixOS closure is 924 MB packed and 4.4 GB unpacked, and holds the library and everything the app needs). Allow 6 GB free for a Full install |
| RAM | no minimum has been measured on small machines. Circuit size drives memory: a small circuit is light, a board with thousands of parts and long runs needs much more. With 8 GB or more you are well inside what the app has been used on; with less, close other programs and use the Fast live quality |
| Graphics | a graphics card is not required: plots use the card (WebGL2) when the system offers it and the processor otherwise (View > Plot drawing) |
| Internet | not needed to use the app. Needed for downloads and for update checks (once a day; they can be switched off) |

## Windows

1. Run `BetterSPICE-<version>-Windows-Full-Setup.exe` (or `...-Windows-Setup.exe` for App only). It asks who it is for:
   **Just me** (the default, no administrator rights) or **Everyone on this PC** (Program Files, needs administrator rights).
2. **SmartScreen.** The setups are not code-signed yet, so Windows shows "Windows protected your PC". Click **More info**, then **Run
   anyway**. It asks once per downloaded file. The file's checksum (above) tells you it is the one on the release.
3. If your browser or antivirus holds the file, mark it as safe from the downloads list; the file is the one on the release page.
4. Start BetterSPICE from the Start menu. PSpice-encrypted TI models need PSpice for TI (Full setup offers it; its licence needs one TI
   sign-in per PC); without it BetterSPICE uses fitted models and the run's warnings name them.

**Silent install, and one copy for everyone (from 1.3.0).**

| Switch | What it does |
|---|---|
| `/S` | No windows. Installs for you alone |
| `/AllUsers` | For everyone: `C:\Program Files\BetterSPICE`, with Start menu entries for every user |
| `/CurrentUser` | For you alone, also when a copy for everyone is there |
| `/D=<folder>` | Another folder. Last on the line, without quotes |

```
BetterSPICE-<version>-Windows-Setup.exe /S /AllUsers
```

- Run it as administrator, or Windows asks for permission. The exit code is 0 when it is done and 1223 when permission was refused.
- With neither switch, a setup updates the copy that is there. With none there, or with your own, it installs for you alone.
- Your own copy stays when you add one for everyone. Uninstall yours in Settings > Apps.
- The Model Library setup takes the same switches. With neither, it goes where BetterSPICE is.
- Settings and circuits stay separate for each user.

## macOS

1. Open `BetterSPICE-<version>-macOS-arm64.dmg` and drag BetterSPICE to Applications. The Full installer
   (`...-macOS-arm64-Full.pkg`) puts the app in Applications and the library in `/Library/Application Support/BetterSPICE/models`.
2. **Gatekeeper.** The builds are not signed or notarized, so macOS refuses the first start ("cannot be opened because the developer cannot
   be verified"). Open **System Settings > Privacy & Security**, scroll down, click **Open Anyway** next to BetterSPICE, and confirm once.
   On older macOS: right-click the app, choose **Open**, then **Open**. If the app is still quarantined after a download, in Terminal:
   `xattr -dr com.apple.quarantine /Applications/BetterSPICE.app`.
3. Mac builds are made on Apple Silicon machines in the cloud and have had little use on real Macs; report what you find.
4. PSpice for TI is not available on macOS: fitted models are used.

## Ubuntu, Debian and other Debian-based systems

```
sudo apt install ./BetterSPICE-<version>-Linux-Full-amd64.deb
```

(App only: `BetterSPICE-<version>-Linux-amd64.deb`; library later: `...-Model-Library-all.deb`.) `apt` pulls in WebKitGTK and the other
libraries. Start it from the application menu or with `betterspice`.

## Any Linux: the AppImage

```
chmod +x BetterSPICE-<version>-Linux-Full-x86_64.AppImage
./BetterSPICE-<version>-Linux-Full-x86_64.AppImage
```

An AppImage needs FUSE 2. On Ubuntu 24.04 and newer the package is called `libfuse2t64` (not `fuse`):
`sudo apt install libfuse2t64`. Without it you see `dlopen(): error loading libfuse.so.2`. As a workaround that needs nothing installed, run it
with `--appimage-extract-and-run`. On NixOS use the Nix packages, not the AppImage (or `run-betterspice-nixos.sh` from the release).

## Arch Linux

```
sudo pacman -U ./betterspice-*.pkg.tar.zst
```

Install `betterspice-full`, `betterspice` and `betterspice-models` together for the full set, or `betterspice` alone. After an in-app patch,
installing a newer package may need `--overwrite /usr/lib/BetterSPICE/update.json`.

## NixOS and Nix

The release has a prebuilt closure and a flake. Import the closure and nothing is built:

```
zstd -dc betterspice-full-closure-x86_64-linux.nar.zst | nix-store --import
nix profile install <the first path in BetterSPICE-<version>-NixOS-STORE-PATHS.txt>
```

or build the flake (`betterspice-flake-<version>.tar.gz`) on your machine, which also needs the model library zip the flake names (by file
name and hash). The NixOS README and `SHA256SUMS-NixOS.txt` are on the release. There is no in-app update on NixOS: take the next flake or
closure.

## Updates

**Help > Check for updates**, or the Update pill in the menu bar. The app checks at most once a day on its own (the check can be switched off
in the update dialog), and **Check now** always asks. On Windows, Debian and Arch an update is a signed patch of only the files that
changed; on a Mac the whole app is replaced; an AppImage is replaced by the new file. If anything fails the old files are put back. Your
circuits, settings and library are not touched, so a beta installs over to 1.0 the same way. Updates need the internet; a patch file also
installs by hand: **Help > Install patch file**.

On Windows, a copy for everyone is in Program Files. Windows asks for permission before the update is installed there. Your own copy
updates without a question. If an update was cut off, the next start offers **Put back**.

**Going back to the version you had.** An update cannot be undone from inside the app: a patch only goes forward. After an
update the app installed, the Updates dialog says which version you had and offers **Go back to <version>**: it lists the steps
and opens that release's page in your browser. On Windows, Debian and Arch the releases from 0.6.0 to 1.0.0 hold patches, not full
setups, so going back to one of them takes two steps: install the 0.5.0 full setup from the
[0.5.0 release page](https://github.com/arwidcool/BetterSPICE/releases/tag/betterspice-v0.5.0) (on Windows the setup for Windows, or
the Full setup if you use its model library), then run the patch of the version you want from its own release page, for example
BetterSPICE-0.9.0-Windows-Patch.exe from the 0.9.0 page. Close BetterSPICE first. When the setup says a newer version is installed,
choose **Uninstall before installing** and leave **Delete the application data** unticked, so your settings stay. On a Mac take that
version's .dmg, with an AppImage that version's AppImage. Then switch off the automatic check in the Updates dialog, or the next
daily check offers the newer version again. Circuits saved with the newer version open in the
older one: anything it does not know is ignored there and kept in the file (docs/COMPATIBILITY.md). Every earlier release stays on
the [releases page](https://github.com/arwidcool/BetterSPICE/releases).

## Where things live

| | Windows | macOS | Linux |
|---|---|---|---|
| Settings, recent files, window state, your parts (`parts/`), the log (`betterspice.log`), the downloaded update (`updates/`), the daily update check record (`update-check.json`), the last update's from and to versions (`update-history.json`), the marker of a running window (`running`) | `%APPDATA%\BetterSPICE` | `~/.config/BetterSPICE` | `$XDG_CONFIG_HOME/BetterSPICE`, else `~/.config/BetterSPICE` |
| AI agent token | `%USERPROFILE%\.bspice\agent-token` | `~/.config/BetterSPICE/agent-token` | `~/.config/BetterSPICE/agent-token` |
| Program | `%LOCALAPPDATA%\BetterSPICE` (just me), `C:\Program Files\BetterSPICE` (everyone) | `/Applications/BetterSPICE.app` | `/usr/lib/BetterSPICE` (deb, Arch), the AppImage file, the Nix store |
| Vendor model library | inside the install folder | `/Library/Application Support/BetterSPICE/models` | `/usr/lib/BetterSPICE` (deb, Arch), inside the AppImage (Full) |
| Autosave and crash recovery copies | in the app's web storage, in the WebView data folder (a folder named `app.betterspice.desktop`, under `%LOCALAPPDATA%`) | the same, under `~/Library` | the same, under `~/.local/share` and `~/.cache` |

Your circuits are the `.bsc` files you save, wherever you saved them: BetterSPICE never moves them. **Help > Open log folder** opens the
settings folder, and the log inside it is what a bug report needs (**Help > Report a problem** shows its last lines; nothing is sent
anywhere).

## Uninstall completely

| System | Remove the program | Then, to remove everything |
|---|---|---|
| Windows | Settings > Apps > Installed apps > BetterSPICE > Uninstall (tick "Delete the application data" to remove settings too). If you installed the library with its own setup, uninstall **BetterSPICE Model Library** as well | delete `%APPDATA%\BetterSPICE` and `%USERPROFILE%\.bspice` if they are still there; the WebView data folder (autosave copies) is removed with the application data |
| macOS | drag BetterSPICE from Applications to the Bin | delete `~/.config/BetterSPICE`, `/Library/Application Support/BetterSPICE` (the library, administrator), and the folders named `app.betterspice.desktop` under `~/Library` |
| Ubuntu, Debian | `sudo apt remove better-spice betterspice-models` (or `purge`) | delete `~/.config/BetterSPICE`, `~/.local/share/app.betterspice.desktop`, `~/.cache/app.betterspice.desktop` |
| Arch | `sudo pacman -Rns betterspice-full betterspice betterspice-models` | the same folders as Debian |
| AppImage | delete the file (and its `.new` or old copy beside it); a library unpacked by the script: `./install-model-library.sh --uninstall` (`--system` if you installed it for everyone) | the same folders as Debian |
| Nix | `nix profile remove <name>`, then `nix-collect-garbage` | the same folders as Debian |

An uninstall keeps your own `.bsc` files, parts and settings unless you delete them; that is on purpose.
(The Windows uninstall and reinstall on a clean machine is part of the 1.0 release checklist and has not been repeated for each build.)

## When something goes wrong

- **Windows: the setup does nothing or says the file is damaged.** Check the checksum; download again; see SmartScreen above.
- **Linux AppImage: libfuse.so.2.** See the AppImage section.
- **Blank window on Linux.** Try `WEBKIT_DISABLE_DMABUF_RENDERER=1 betterspice`; WebKitGTK and some graphics drivers disagree.
- **The update check says the rate limit is used up.** GitHub allows few anonymous checks from one network address; the app tries again later
  by itself. Nothing is wrong with the program.
- **Anything else.** **Help > Report a problem**, and the log (above).
