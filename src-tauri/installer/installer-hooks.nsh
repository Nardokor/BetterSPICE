; BetterSPICE NSIS installer hooks (bundle.windows.nsis.installerHooks in tauri.conf.json), shared by every Windows
; variant. Included near the top of Tauri's installer.nsi, before the pages.
;   - who it installs for, just me or everyone (install-mode.nsh, the switches /AllUsers and /CurrentUser);
;   - welcome / finish texts in place of the generic ones;
;   - one icon per file type and a quoted open command (Tauri registers the app icon and an unquoted path);
;   - Full installer: the vendor model library (models.zip, a resource of tauri.full.json) is unpacked into
;     $INSTDIR\models, where the app and bspice look (crates/bs-models/src/catalog.rs), and removed on uninstall;
;   - prereq\vc_redist.x64.exe (tauri.prereq.json): the VC++ 2015-2022 runtime, run if it is missing;
;   - prereq\PSpice-For-TI_setup.exe (tauri.prereq.json, the owner's builds only): offered after the install and run
;     interactively (the user goes through TI's own pages and accepts TI's licence there); without it the offer opens
;     TI's download page instead. Never in silent mode. TI's installer is skipped, with the reason, when Cadence's
;     server it downloads from refuses the PC (BS_PSPICE_SERVER_CHECK).

!include LogicLib.nsh
!include WinMessages.nsh
!include "${__FILEDIR__}\install-mode.nsh"

!define MUI_PAGE_CUSTOMFUNCTION_SHOW BsWelcomeShow
!define MUI_WELCOMEPAGE_TITLE "Welcome to BetterSPICE"
!define MUI_WELCOMEPAGE_TEXT "This sets up BetterSPICE, the live circuit simulator.$\r$\n$\r$\nInstalled:$\r$\n  - BetterSPICE with its built-in engine and ngspice 47$\r$\n  - bspice, the command-line tool and AI control server$\r$\n  - examples, the parts library and the user manual$\r$\n  - the vendor model library (Full setup; else a separate setup)$\r$\n  - Start menu shortcut and the .bsc, .bspart, .bssym file types$\r$\n$\r$\nAfterwards it offers PSpice for TI, needed only for TI models encrypted by Cadence.$\r$\n$\r$\nClick Next to continue."
!define MUI_FINISHPAGE_TITLE "BetterSPICE is installed"
!define MUI_FINISHPAGE_TEXT "Start it from the Start menu or double-click a .bsc circuit.$\r$\n$\r$\nCheck it: open the Examples menu, pick an example, press Simulate (F5). Help > User manual (F1) opens the manual."

!define BS_TI_URL "https://www.ti.com/tool/PSPICE-FOR-TI"
!define BS_PSPICE_EXE "C:\Cadence\PSpiceTI\tools\bin\pspice.exe"

; ---- Full installer: the vendor model library. bs-unzip (crates/bs-unzip), not Windows' tar.exe: tar skips the names that
; don't fit the PC's code page and the paths over 260 characters. A macro of its own so that
; scripts/installer/qa/full-hook-test.nsi can run this code without touching shortcuts or file types.
!macro BS_UNPACK_MODELS
  ${If} ${FileExists} "$INSTDIR\models.zip"
    DetailPrint "Unpacking the vendor model library into $INSTDIR\models (2.8 GB, a few minutes)..."
    ; rd with the \\?\ prefix: some vendor files are deeper than MAX_PATH (RMDir /r stops at them)
    nsExec::Exec '"$SYSDIR\cmd.exe" /c rd /s /q "\\?\$INSTDIR\models"'
    Pop $0
    nsExec::ExecToLog '"$INSTDIR\bs-unzip.exe" "$INSTDIR\models.zip" "$INSTDIR"'
    Pop $0
    Delete "$INSTDIR\models.zip"
    ; bs-unzip.exe stays until the PSpice for TI step is over (it unpacks the offline set too); POSTINSTALL deletes it
    ${If} ${FileExists} "$INSTDIR\models\catalog\categories.json"
      ; marks the library as part of this install: the uninstaller removes it (never one from the separate setup)
      FileOpen $1 "$INSTDIR\models\.installed-with-betterspice" w
      FileWrite $1 "BetterSPICE ${VERSION} Full setup"
      FileClose $1
      ${If} $0 == 0
        DetailPrint "Vendor model library installed"
      ${Else}
        DetailPrint "Some model files could not be unpacked (code $0): they are listed above"
        IfSilent +2
        MessageBox MB_ICONEXCLAMATION "Some files of the vendor model library could not be unpacked (code $0): the log of this setup lists them. Parts that use them cannot run in Simulate. Check the free disk space (about 3 GB) and run the setup again."
      ${EndIf}
    ${Else}
      DetailPrint "Unpacking the model library failed (code $0): check the free disk space and run the setup again"
      IfSilent +2
      MessageBox MB_ICONEXCLAMATION "The vendor model library could not be unpacked (code $0). BetterSPICE works without it, but vendor parts from the library cannot run in Simulate. Check the free disk space (about 3 GB) and run the setup again."
    ${EndIf}
  ${EndIf}
!macroend

; ---- TI's PSpice for TI setup is a small web installer: it first downloads a list of addresses from Cadence's server and
; stops with "Unable to access the URL required for installation" when that server refuses the PC (Cadence's CloudFront
; answered 403 Forbidden from Bulgaria and Hungary on 2026-11-09). Ask the server first, with Windows' own curl.exe, and
; skip TI's installer with a plain explanation when it can't work. $R8 = "ok" to go on. BSPICE_SETUP_PSPICE_URL replaces
; the address (to test this step); no curl.exe (Windows before 10 1803) = go on and let TI's installer try.
!define BS_PSPICE_LIST_URL "https://pcb.cadence.com/startPages/PSpiceTI_data/TI_URLs.txt"
!macro BS_PSPICE_SERVER_CHECK
  StrCpy $R8 "ok"
  ReadEnvStr $R7 BSPICE_SETUP_PSPICE_URL
  ${If} $R7 == ""
    StrCpy $R7 "${BS_PSPICE_LIST_URL}"
  ${EndIf}
  ${If} ${FileExists} "$SYSDIR\curl.exe"
    DetailPrint "Checking that TI's installer can reach Cadence's download server..."
    nsExec::ExecToStack '"$SYSDIR\curl.exe" -s -o NUL -w "%{http_code}" --max-time 20 "$R7"'
    Pop $0
    Pop $1
    ${If} $1 == "200"
      DetailPrint "Cadence's download server answers"
    ${ElseIf} $1 == "000"
    ${OrIf} $1 == ""
      StrCpy $R8 "offline"
      DetailPrint "No answer from Cadence's download server (no internet connection?): TI's installer skipped"
      MessageBox MB_ICONINFORMATION "TI's PSpice for TI installer was not started: this PC got no answer from Cadence's download server (pcb.cadence.com), and TI's installer downloads everything from there.$\r$\n$\r$\nCheck the internet connection, then run it later: $INSTDIR\prereq\PSpice-For-TI_setup.exe$\r$\n$\r$\nBetterSPICE works without it: TI parts encrypted by Cadence use fitted behavioural models (approximate)." /SD IDOK
    ${Else}
      StrCpy $R8 "refused"
      DetailPrint "Cadence's download server refused this PC (HTTP $1): TI's installer skipped"
      MessageBox MB_ICONINFORMATION "TI's PSpice for TI installer was not started: Cadence's download server (pcb.cadence.com), which it downloads everything from, refuses this PC (HTTP $1). TI's installer would stop at once with $\"Unable to access the URL required for installation$\".$\r$\n$\r$\nThe refusal comes from Cadence, not from BetterSPICE or this PC. It may depend on the country or network: try again later or on another network, from $INSTDIR\prereq\PSpice-For-TI_setup.exe, or ask TI for access at ${BS_TI_URL}$\r$\n$\r$\nBetterSPICE works without it: TI parts encrypted by Cadence use fitted behavioural models (approximate)." /SD IDOK
    ${EndIf}
  ${EndIf}
!macroend

; ---- PSpice for TI with no download (Full setup, the owner's builds): Cadence's full install set (TI's
; downloads.ti.com/pspice/esd/installer/software, the files TI's web installer fetches) lies beside the setup, as the folder
; PSpice-for-TI or as BetterSPICE-<version>-PSpice-for-TI-Offline.zip (too big for the setup exe itself: NSIS and GitHub
; stop at 2 GB). TI's part library (library.zip, 0.5 GB) is inside the setup (tauri.ti-offline.json). $R6 = the folder with
; installsetup.exe, or "".
!define BS_CDS_HOME_DEFAULT "C:\cds_spb_home"
!macro BS_PSPICE_FIND_OFFLINE
  StrCpy $R6 ""
  ${If} ${FileExists} "$EXEDIR\PSpice-for-TI\installsetup.exe"
    StrCpy $R6 "$EXEDIR\PSpice-for-TI"
  ${Else}
    FindFirst $R5 $R4 "$EXEDIR\BetterSPICE-*-PSpice-for-TI-Offline.zip"
    FindClose $R5
    ${If} $R4 != ""
    ${AndIf} ${FileExists} "$INSTDIR\bs-unzip.exe"
      InitPluginsDir
      DetailPrint "Unpacking the PSpice for TI install set ($R4, 1.9 GB)..."
      nsExec::Exec '"$SYSDIR\cmd.exe" /c rd /s /q "$PLUGINSDIR\bs-pspice-ti"'
      nsExec::ExecToLog '"$INSTDIR\bs-unzip.exe" "$EXEDIR\$R4" "$PLUGINSDIR\bs-pspice-ti"'
      Pop $0
      ${If} ${FileExists} "$PLUGINSDIR\bs-pspice-ti\PSpice-for-TI\installsetup.exe"
        StrCpy $R6 "$PLUGINSDIR\bs-pspice-ti\PSpice-for-TI"
      ${Else}
        DetailPrint "The PSpice for TI install set could not be unpacked (code $0): check the free disk space (about 2 GB in $PLUGINSDIR)"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro BS_PSPICE_INSTALL_OFFLINE
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON1 "Install PSpice for TI now?$\r$\n$\r$\nIt is needed only for TI vendor models encrypted by Cadence (marked $\"Needs PSpice$\" in the library). Without it those parts use fitted behavioural models (approximate); everything else works.$\r$\n$\r$\nIt installs from the files that came with this setup: nothing is downloaded. It takes about 10 minutes and 6 GB, into C:\Cadence\PSpiceTI. Windows may ask for permission.$\r$\n$\r$\nCadence's licence for PSpice for TI is issued per PC: start PSpice for TI once afterwards and sign in with a free TI account (needs internet that one time). By installing you accept TI's PSpice for TI licence agreement." IDNO bs_pspice_off_done
  ; CDS_HOME: Cadence's working folder (TI's installer sets it for the user when it is missing)
  ReadEnvStr $R3 CDS_HOME
  ${If} $R3 == ""
    StrCpy $R3 "${BS_CDS_HOME_DEFAULT}"
    WriteRegExpandStr HKCU "Environment" "CDS_HOME" "$R3"
    System::Call 'kernel32::SetEnvironmentVariable(t "CDS_HOME", t "$R3")'
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=2000
    DetailPrint "CDS_HOME set to $R3"
  ${EndIf}
  CreateDirectory "$R3"
  InitPluginsDir
  ; the answer file TI's web installer writes (silentinstall-TI.ini), for the same unattended Cadence install
  FileOpen $1 "$PLUGINSDIR\bs-pspice-silent.ini" w
  FileWrite $1 "[State]$\r$\nTargetDir=C:\Cadence\PSpiceTI$\r$\nOnMaintenance=REPAIR$\r$\nALLUSERS=NO$\r$\nIKNOWBEST=NO$\r$\nSET_CDS_HOME=Y$\r$\n[Data]$\r$\nWorkingDir=$R3$\r$\n"
  FileClose $1
  DetailPrint "Installing PSpice for TI from $R6 (about 10 minutes, nothing is downloaded)..."
  ; Cadence's setup may ask for administrator rights: ExecShellWait lets Windows show the UAC prompt
  ExecShellWait "open" "$R6\installsetup.exe" '/hide_splash -Wrapper !Quiet="$PLUGINSDIR\bs-pspice-silent.ini"'
  ${If} ${FileExists} "${BS_PSPICE_EXE}"
    DetailPrint "PSpice for TI installed at ${BS_PSPICE_EXE}"
    ; TI's part library, as TI's installer puts it (orLibraryDownLoad -mode full_install downloads the same zip)
    ${If} ${FileExists} "$INSTDIR\prereq\PSpice-TI-library.zip"
    ${AndIf} ${FileExists} "$INSTDIR\bs-unzip.exe"
      DetailPrint "Unpacking TI's PSpice part library into $R3\cdssetup\pspTILibDir..."
      CreateDirectory "$R3\cdssetup\pspTILibDir"
      nsExec::ExecToLog '"$INSTDIR\bs-unzip.exe" "$INSTDIR\prereq\PSpice-TI-library.zip" "$R3\cdssetup\pspTILibDir"'
      Pop $0
      DetailPrint "TI's part library unpacked (code $0)"
      Delete "$INSTDIR\prereq\PSpice-TI-library.zip"
    ${EndIf}
    MessageBox MB_ICONINFORMATION "PSpice for TI is installed. Start it once from the Start menu (PSpice for TI) and sign in with a free TI account: Cadence then issues its licence for this PC. After that BetterSPICE uses it for Cadence-encrypted models (the status bar says $\"PSpice found$\")."
  ${Else}
    DetailPrint "PSpice for TI did not install (Cadence's log: $R3 and $APPDATA\Cadence): BetterSPICE uses fitted models for encrypted parts"
    MessageBox MB_ICONEXCLAMATION "PSpice for TI did not install: ${BS_PSPICE_EXE} is missing. BetterSPICE works without it (fitted models for encrypted TI parts). Cadence's setup logs are in C:\Cadence\PSpiceTI and $R3."
  ${EndIf}
  bs_pspice_off_done:
  nsExec::Exec '"$SYSDIR\cmd.exe" /c rd /s /q "$PLUGINSDIR\bs-pspice-ti"'
!macroend

; ---- The file types. Tauri's APP_ASSOCIATE (FileAssociation.nsh) keeps the class that had an extension before in the value
; "<our class>_backup" of the extension's key, and APP_UNASSOCIATE puts it back. Three gaps are closed here:
;   - a setup over an installed copy finds our own class there and would keep that: the first backup is kept instead;
;   - another program that took the extension after our install keeps it when we are uninstalled;
;   - the backup value stays behind, and so does an empty default where there was none.
; The key of an extension can hold entries of other programs: only our values go, and the key only when nothing is left.
Var BsBefore.bsc ; the class each extension had before the first install, or ""
Var BsBefore.bspart
Var BsBefore.bssym

!macro BS_TYPE_BEFORE EXT CLASS
  ReadRegStr $BsBefore.${EXT} SHCTX "Software\Classes\.${EXT}" ""
  ${If} $BsBefore.${EXT} == "${CLASS}"
    ReadRegStr $BsBefore.${EXT} SHCTX "Software\Classes\.${EXT}" "${CLASS}_backup"
    ${If} $BsBefore.${EXT} == "${CLASS}" ; earlier setups lost it this way
      StrCpy $BsBefore.${EXT} ""
    ${EndIf}
  ${EndIf}
!macroend

!macro BS_TYPE_STILL_OURS EXT CLASS
  ReadRegStr $0 SHCTX "Software\Classes\.${EXT}" ""
  ${If} $0 != "${CLASS}"
    WriteRegStr SHCTX "Software\Classes\.${EXT}" "${CLASS}_backup" "$0"
  ${EndIf}
!macroend

!macro BS_TYPE_CLEAN EXT CLASS
  ReadRegStr $0 SHCTX "Software\Classes\.${EXT}" ""
  ${If} $0 == ""
  ${OrIf} $0 == "${CLASS}"
    DeleteRegValue SHCTX "Software\Classes\.${EXT}" ""
  ${EndIf}
  DeleteRegValue SHCTX "Software\Classes\.${EXT}" "${CLASS}_backup"
  DeleteRegKey /ifempty SHCTX "Software\Classes\.${EXT}"
!macroend

!macro BS_EACH_TYPE DO
  !insertmacro ${DO} bsc "BetterSPICE circuit"
  !insertmacro ${DO} bspart "BetterSPICE part"
  !insertmacro ${DO} bssym "BetterSPICE symbol"
!macroend

!macro BS_TYPE_KEEP_FIRST EXT CLASS
  WriteRegStr SHCTX "Software\Classes\.${EXT}" "${CLASS}_backup" "$BsBefore.${EXT}"
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro BS_EACH_TYPE BS_TYPE_BEFORE
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro BS_EACH_TYPE BS_TYPE_KEEP_FIRST
  ; one icon per file type (the app's icon stays on the shortcuts and the window)
  WriteRegStr SHCTX "Software\Classes\BetterSPICE circuit\DefaultIcon" "" "$INSTDIR\icons\filetypes\bsc.ico"
  WriteRegStr SHCTX "Software\Classes\BetterSPICE part\DefaultIcon" "" "$INSTDIR\icons\filetypes\bspart.ico"
  WriteRegStr SHCTX "Software\Classes\BetterSPICE symbol\DefaultIcon" "" "$INSTDIR\icons\filetypes\bssym.ico"
  ; the open command with the exe path in quotes (an install folder whose path has a space)
  WriteRegStr SHCTX "Software\Classes\BetterSPICE circuit\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  WriteRegStr SHCTX "Software\Classes\BetterSPICE part\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  WriteRegStr SHCTX "Software\Classes\BetterSPICE symbol\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  ; Explorer reads the new icons now instead of after the next sign-in
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  DetailPrint "File types: .bsc, .bspart, .bssym open in BetterSPICE"

  ; ---- VC++ 2015-2022 runtime (BetterSPICE links it statically; installed for completeness when missing)
  ${If} ${FileExists} "$INSTDIR\prereq\vc_redist.x64.exe"
    SetRegView 64
    ReadRegDWORD $0 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Installed"
    SetRegView lastused
    ${If} $0 == 1
      DetailPrint "Visual C++ 2015-2022 runtime: already installed"
    ${Else}
      DetailPrint "Installing the Visual C++ 2015-2022 runtime (Windows may ask for permission)..."
      ExecWait '"$INSTDIR\prereq\vc_redist.x64.exe" /install /quiet /norestart' $0
      DetailPrint "Visual C++ runtime setup finished (code $0)"
    ${EndIf}
  ${EndIf}

  !insertmacro BS_UNPACK_MODELS

  ; ---- PSpice for TI (optional, interactive, never in silent mode)
  IfSilent bs_pspice_done
  ; BSPICE_SETUP_OFFER_PSPICE=1 shows the offer even when PSpice is installed (to test this step)
  ReadEnvStr $R9 BSPICE_SETUP_OFFER_PSPICE
  ${If} ${FileExists} "${BS_PSPICE_EXE}"
  ${AndIf} $R9 != "1"
    DetailPrint "PSpice for TI found: BetterSPICE uses it for Cadence-encrypted models"
    Goto bs_pspice_done
  ${EndIf}
  ; for everyone this runs as administrator: never a program from beside the setup, where any program of the user can write
  StrCpy $R6 ""
  ${If} $MultiUser.InstallMode != "AllUsers"
    !insertmacro BS_PSPICE_FIND_OFFLINE
  ${EndIf}
  ${If} $R6 != ""
    !insertmacro BS_PSPICE_INSTALL_OFFLINE
  ${ElseIf} ${FileExists} "$INSTDIR\prereq\PSpice-For-TI_setup.exe"
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON1 "Install PSpice for TI now?$\r$\n$\r$\nIt is needed only for TI vendor models encrypted by Cadence (marked $\"Needs PSpice$\" in the library). Without it those parts use fitted behavioural models (approximate); everything else works.$\r$\n$\r$\nTI's own installer opens next: you choose the parts and accept TI's licence agreement there. It downloads from TI and asks you to sign in with a free TI account." IDNO bs_pspice_done
    !insertmacro BS_PSPICE_SERVER_CHECK
    ${If} $R8 != "ok"
      Goto bs_pspice_done
    ${EndIf}
    DetailPrint "Running TI's PSpice for TI installer..."
    ; TI's setup asks for administrator rights: ExecShellWait lets Windows show the UAC prompt (ExecWait cannot start it)
    ExecShellWait "open" "$INSTDIR\prereq\PSpice-For-TI_setup.exe"
    StrCpy $0 "done"
    ${If} ${FileExists} "${BS_PSPICE_EXE}"
      DetailPrint "PSpice for TI installed: BetterSPICE will use ${BS_PSPICE_EXE}"
      MessageBox MB_ICONINFORMATION "PSpice for TI is installed. BetterSPICE uses it for Cadence-encrypted models (the status bar says $\"PSpice found$\")."
    ${Else}
      DetailPrint "PSpice for TI is not at ${BS_PSPICE_EXE} (TI installer $0): BetterSPICE uses fitted models for encrypted parts"
      MessageBox MB_ICONINFORMATION "PSpice for TI was not found at ${BS_PSPICE_EXE}. If you installed it elsewhere, set the BSPICE_PSPICE environment variable to its pspice.exe. You can run the installer later from $INSTDIR\prereq."
    ${EndIf}
  ${Else}
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON1 "Open TI's PSpice for TI download page?$\r$\n$\r$\nPSpice for TI is needed only for TI vendor models encrypted by Cadence. Without it those parts use fitted behavioural models (approximate). Install it at its default folder C:\Cadence\PSpiceTI and BetterSPICE finds it." IDNO bs_pspice_done
    ${If} $MultiUser.InstallMode == "AllUsers"
      ; the browser runs as the person, not as administrator
      nsis_tauri_utils::RunAsUser "$WINDIR\explorer.exe" "${BS_TI_URL}"
    ${Else}
      ExecShell "open" "${BS_TI_URL}"
    ${EndIf}
  ${EndIf}
  bs_pspice_done:
  Delete "$INSTDIR\bs-unzip.exe"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro BS_EACH_TYPE BS_TYPE_STILL_OURS
  ; the model library the Full setup unpacked (not one from the separate Model library setup)
  ${If} ${FileExists} "$INSTDIR\models\.installed-with-betterspice"
    DetailPrint "Removing the vendor model library (a few minutes)..."
    nsExec::Exec '"$SYSDIR\cmd.exe" /c rd /s /q "\\?\$INSTDIR\models"'
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; "Delete the application data" leaves the context on this account's own keys: back to the ones of this copy
  ${If} $MultiUser.InstallMode == "AllUsers"
    SetShellVarContext all
  ${EndIf}
  ; what patches added or left since the setup ran: the setup's list doesn't know these files (crates/bs-update)
  ${If} $UpdateMode <> 1
    nsExec::Exec '"$SYSDIR\cmd.exe" /c rd /s /q "\\?\$INSTDIR\.bs-update"'
    nsExec::Exec '"$SYSDIR\cmd.exe" /c rd /s /q "\\?\$INSTDIR\examples"'
    nsExec::Exec '"$SYSDIR\cmd.exe" /c rd /s /q "\\?\$INSTDIR\parts"'
    Delete "$INSTDIR\update.json"
    RMDir "$INSTDIR"
  ${EndIf}
  ${If} $UpdateMode <> 1
    !insertmacro BS_EACH_TYPE BS_TYPE_CLEAN
  ${EndIf}
!macroend
