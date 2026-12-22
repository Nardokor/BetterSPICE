; Who the setup installs for: just me (default) or everyone on this PC. Used by the app's setup and the Model Library setup.
;
; Switches: /AllUsers and /CurrentUser (exact words, any case; with both, /CurrentUser wins). Without one the setup follows
; the copy that is there: only an all-users copy = everyone, anything else = just me.
; Exit code 1223: the person refused Windows' permission question. Else the code of the setup that ran as administrator.
;
; Why not NSIS's MultiUser.nsh, which Tauri's template includes for installMode "both": it asks for the highest rights at
; every start (a question from Windows for "just me" too, and the updaters up to 1.2.0 can't start such a setup), it makes
; everyone the default for an administrator, and it moves new installs to another folder. This file takes its place: it
; defines MultiUser.nsh's include guard and the macros and the variable the template uses (installer.nsi of the Tauri
; command line 2.13.0: MULTIUSER_INIT, MULTIUSER_UNINIT, MULTIUSER_PAGE_INSTALLMODE, $MultiUser.InstallMode,
; MULTIUSER_INSTALLMODE_FUNCTION). The setup itself always starts without rights and starts itself again as administrator
; only for everyone.
;
; What runs as administrator, and what it trusts:
;   - the setup file the person started: held open without write or delete sharing until the second start is over, so
;     nothing can take its place while Windows asks;
;   - the uninstaller in the install folder under Program Files, never its copy in the user's temporary folder;
;   - its own unpacked files in $PLUGINSDIR, which NSIS makes for administrators only, never in $TEMP (the template puts
;     Microsoft's WebView2 setup in $TEMP: BS_WEBVIEW2_FOR_ALL below runs before it and leaves it nothing to do);
;   - nothing from beside the setup file (installer-hooks.nsh looks there for a PSpice for TI set in a just me install only);
;   - HKLM for the install folder of an all-users copy, never HKCU.
!ifndef BS_INSTALL_MODE
!define BS_INSTALL_MODE
!define MULTIUSER_INCLUDED "BetterSPICE install-mode.nsh"
!include LogicLib.nsh
!include FileFunc.nsh
!include nsDialogs.nsh
!include WinMessages.nsh

RequestExecutionLevel user
; test builds only (scripts/installer/qa/install-mode-test.nsi) change these two, so that no test asks for rights
!define /IfNDef BS_ELEVATE_VERB "runas"
!define /IfNDef BS_MACHINE_ROOT HKLM

Var MultiUser.InstallMode ; AllUsers or CurrentUser
Var BsAccount             ; "Admin" when this process has administrator rights
Var BsParams              ; the command line without the program's name (NSIS cuts /D= and _?= off)
Var BsAsked               ; 1: a switch named the mode, so the page is skipped
Var BsMine                ; the uninstall command of this account's own copy, or ""
Var BsAll                 ; the uninstall command of the all-users copy, or ""
Var BsFile                ; what to start as administrator, and its parameters
Var BsArgs
Var BsExit
Var BsHold
Var BsPageMine
Var BsPageAll
Var BsPageNote

; test builds only (scripts/installer/qa/full-setup-test.py): this process reads and writes a scratch key in place of HKCU
; and HKLM, and goes on as if it had the rights, so a whole install can be checked without touching the PC's registry
!macro BS_QA_SCRATCH_REGISTRY
  !ifdef BS_QA_REGISTRY
    System::Call 'advapi32::RegCreateKeyW(p 0x80000001, w "${BS_QA_REGISTRY}\pc", *p .r1)'
    System::Call 'advapi32::RegCreateKeyW(p 0x80000001, w "${BS_QA_REGISTRY}\me", *p .r2)'
    System::Call 'advapi32::RegOverridePredefKey(p 0x80000002, p r1)'
    System::Call 'advapi32::RegOverridePredefKey(p 0x80000001, p r2)'
    StrCpy $BsAccount "Admin"
  !endif
!macroend

; OUT = 1 when the switch NAME is there as a word of its own
!macro BS_HAS_SWITCH OUT NAME
  ClearErrors
  ${GetOptions} $BsParams "${NAME}" ${OUT}
  ${If} ${Errors}
    StrCpy ${OUT} 0
  ${ElseIf} ${OUT} == ""
    StrCpy ${OUT} 1
  ${Else}
    StrCpy ${OUT} 0
  ${EndIf}
  ClearErrors
!macroend

; Start $BsFile $BsArgs as administrator and wait. $BsExit = its exit code, 1223 when refused.
!macro BS_ELEVATE_FUNCTION UN
Function ${UN}BsElevate
  !ifdef BS_QA_NO_ELEVATE
    ; test builds only: write down what would run, start nothing
    FileOpen $0 "$EXEDIR\elevate.txt" w
    FileWriteUTF16LE /BOM $0 "$BsFile|$BsArgs"
    FileClose $0
    StrCpy $BsExit ${BS_QA_NO_ELEVATE}
  !else
    System::Call 'kernel32::CreateFileW(w "$BsFile", i 0x80000000, i 1, p 0, i 3, i 0, p 0) p .s'
    Pop $BsHold
    ; SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI
    !if ${NSIS_PTR_SIZE} > 4
      System::Call '*(&l4, i 0x540, p $HWNDPARENT, w "${BS_ELEVATE_VERB}", w "$BsFile", w "$BsArgs", w "$SYSDIR", i 1, i 0, p 0, p 0, p 0, p 0, i 0, i 0, p 0, p 0) p .r0'
    !else
      System::Call '*(&l4, i 0x540, p $HWNDPARENT, w "${BS_ELEVATE_VERB}", w "$BsFile", w "$BsArgs", w "$SYSDIR", i 1, p 0, p 0, p 0, p 0, i 0, p 0, p 0) p .r0'
    !endif
    System::Call 'shell32::ShellExecuteExW(p r0) i .r1 ?e'
    Pop $BsExit
    ${If} $1 <> 0
      !if ${NSIS_PTR_SIZE} > 4
        System::Call '*$0(i, i, p, p, p, p, p, i, i, p, p, p, p, i, i, p, p .r2)'
      !else
        System::Call '*$0(i, i, p, p, p, p, p, i, p, p, p, p, i, p, p .r2)'
      !endif
      System::Call 'kernel32::WaitForSingleObject(p r2, i -1)'
      System::Call 'kernel32::GetExitCodeProcess(p r2, *i .s)'
      Pop $BsExit
      System::Call 'kernel32::CloseHandle(p r2)'
    ${ElseIf} $BsExit = 0
      StrCpy $BsExit 740
    ${EndIf}
    System::Free $0
    System::Call 'kernel32::CloseHandle(p $BsHold)'
  !endif
FunctionEnd
!macroend

; The functions of the setup. FOLDER: the folder name of a new install; UNINSTALL: the uninstall key; the caller's
; MULTIUSER_INSTALLMODE_FUNCTION then puts the folder of an earlier install or of /D= in $INSTDIR. Needs the variables
; $PassiveMode and $CmdLineInstallDir (the folder given with /D=, or "").
!macro BS_INSTALL_MODE_FUNCTIONS FOLDER UNINSTALL
!insertmacro BS_ELEVATE_FUNCTION ""

Function BsApplyMode
  ${If} $MultiUser.InstallMode == "AllUsers"
    SetShellVarContext all
    StrCpy $INSTDIR "$PROGRAMFILES64\${FOLDER}"
  ${Else}
    SetShellVarContext current
    StrCpy $INSTDIR "$LOCALAPPDATA\${FOLDER}"
  ${EndIf}
  !ifdef BS_QA_REGISTRY
    StrCpy $INSTDIR "$EXEDIR\default folder" ; a test never installs into a real default folder
  !endif
  Call "${MULTIUSER_INSTALLMODE_FUNCTION}"
FunctionEnd

; Everyone, without the rights for it: the same setup again as administrator. The switch comes first, /D= last (NSIS).
Function BsAgainAsAdmin
  StrCpy $BsFile $EXEPATH
  StrCpy $BsArgs "/AllUsers$BsArgs"
  ${If} $BsParams != ""
    StrCpy $BsArgs "$BsArgs $BsParams"
  ${EndIf}
  ${If} $CmdLineInstallDir != ""
    StrCpy $BsArgs "$BsArgs /D=$CmdLineInstallDir"
  ${EndIf}
  Call BsElevate
FunctionEnd

Function BsModeInit
  ${GetParameters} $BsParams
  UserInfo::GetAccountType
  Pop $BsAccount
  !insertmacro BS_QA_SCRATCH_REGISTRY
  StrCpy $BsAsked 0
  ReadRegStr $BsMine HKCU "${UNINSTALL}" "UninstallString"
  ReadRegStr $BsAll HKLM "${UNINSTALL}" "UninstallString"
  StrCpy $MultiUser.InstallMode "CurrentUser"
  ${If} $BsMine == ""
  ${AndIf} $BsAll != ""
    StrCpy $MultiUser.InstallMode "AllUsers"
  ${EndIf}
  !insertmacro BS_HAS_SWITCH $0 "/AllUsers"
  ${If} $0 = 1
    StrCpy $BsAsked 1
    StrCpy $MultiUser.InstallMode "AllUsers"
  ${EndIf}
  !insertmacro BS_HAS_SWITCH $0 "/CurrentUser"
  ${If} $0 = 1
    StrCpy $BsAsked 1
    StrCpy $MultiUser.InstallMode "CurrentUser"
  ${EndIf}
  Call BsApplyMode
  ${If} $MultiUser.InstallMode == "AllUsers"
    ${If} $BsAccount == "Admin"
      ; (goes on)
    ${ElseIf} ${Silent}
    ${OrIf} $PassiveMode = 1
    ${OrIf} $BsAsked = 1
      StrCpy $BsArgs ""
      Call BsAgainAsAdmin
      SetErrorLevel $BsExit
      Quit
    ${EndIf}
  ${EndIf}
FunctionEnd

!macroend

; The page that asks, and the welcome page's part in it (the app's setup; the Model Library follows the app)
!macro BS_INSTALL_MODE_PAGE_FUNCTIONS
; The welcome page was read before the second start: go straight on
Function BsWelcomeShow
  !insertmacro BS_HAS_SWITCH $0 "/FromPage"
  ${If} $0 = 1
    System::Call 'user32::PostMessageW(p $HWNDPARENT, i ${WM_COMMAND}, p 1, p 0)'
  ${EndIf}
FunctionEnd

Function BsModePage
  ${If} $PassiveMode = 1
  ${OrIf} $BsAsked = 1
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "Who is it for?" "Choose who can use BetterSPICE on this PC."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 10u 10u -10u 10u "&Just me"
  Pop $BsPageMine
  ${NSD_CreateRadioButton} 10u 30u -10u 10u "&Everyone on this PC"
  Pop $BsPageAll
  ${NSD_CreateLabel} 22u 42u -22u 10u "Needs administrator rights."
  Pop $0
  ${NSD_CreateLabel} 10u 66u -10u 20u "You already have your own copy. Uninstall it afterwards in Settings > Apps."
  Pop $BsPageNote
  ${NSD_OnClick} $BsPageMine BsModePick
  ${NSD_OnClick} $BsPageAll BsModePick
  ${If} $MultiUser.InstallMode == "AllUsers"
    ${NSD_Check} $BsPageAll
    ${NSD_SetFocus} $BsPageAll
  ${Else}
    ${NSD_Check} $BsPageMine
    ${NSD_SetFocus} $BsPageMine
  ${EndIf}
  Push 0
  Call BsModePick
  nsDialogs::Show
FunctionEnd

; The note about two copies, and Windows' shield on Next, show only for everyone
Function BsModePick
  Pop $0
  ${NSD_GetState} $BsPageAll $0
  ${If} $0 = ${BST_CHECKED}
  ${AndIf} $BsMine != ""
    ShowWindow $BsPageNote ${SW_SHOW}
  ${Else}
    ShowWindow $BsPageNote ${SW_HIDE}
  ${EndIf}
  ${If} $BsAccount == "Admin"
    StrCpy $0 0
  ${EndIf}
  GetDlgItem $1 $HWNDPARENT 1
  SendMessage $1 0x160C 0 $0 ; BCM_SETSHIELD
FunctionEnd

Function BsModePageLeave
  ${NSD_GetState} $BsPageAll $0
  ${If} $0 = ${BST_CHECKED}
    StrCpy $MultiUser.InstallMode "AllUsers"
  ${Else}
    StrCpy $MultiUser.InstallMode "CurrentUser"
  ${EndIf}
  Call BsApplyMode
  ${If} $MultiUser.InstallMode == "AllUsers"
  ${AndIf} $BsAccount != "Admin"
    HideWindow
    StrCpy $BsArgs " /FromPage"
    Call BsAgainAsAdmin
    ${If} $BsExit = 1223
      ; refused: back on this page
      ShowWindow $HWNDPARENT ${SW_SHOW}
      BringToFront
      Abort
    ${EndIf}
    SetErrorLevel $BsExit
    Quit
  ${EndIf}
  GetDlgItem $1 $HWNDPARENT 1
  SendMessage $1 0x160C 0 0
FunctionEnd
!macroend

; The function of the uninstaller PROGRAM (its file name in the install folder). The all-users copy is the one HKLM names.
!macro BS_UNINSTALL_MODE_FUNCTION PROGRAM UNINSTALL
!insertmacro BS_ELEVATE_FUNCTION "un."

Function un.BsModeInit
  ${GetParameters} $BsParams
  UserInfo::GetAccountType
  Pop $BsAccount
  !insertmacro BS_QA_SCRATCH_REGISTRY
  ReadRegStr $BsAll ${BS_MACHINE_ROOT} "${UNINSTALL}" "UninstallString"
  StrCpy $BsFile "$INSTDIR\${PROGRAM}"
  ${If} $BsAll == '"$BsFile"'
    StrCpy $MultiUser.InstallMode "AllUsers"
    SetShellVarContext all
    ${If} $BsAccount != "Admin"
      ; Windows starts the uninstaller without rights: start the one in the install folder again with them
      StrCpy $BsArgs $BsParams
      ${If} $EXEPATH == $BsFile
        StrCpy $BsArgs "$BsArgs _?=$INSTDIR"
      ${EndIf}
      Call un.BsElevate
      SetErrorLevel $BsExit
      Quit
    ${EndIf}
  ${Else}
    StrCpy $MultiUser.InstallMode "CurrentUser"
    SetShellVarContext current
  ${EndIf}
FunctionEnd
!macroend

; Microsoft's WebView2 setup for an all-users copy on a PC without WebView2, unpacked where only administrators can write
!macro BS_WEBVIEW2_FOR_ALL
Section "-WebView2 for everyone"
  ${If} $MultiUser.InstallMode == "AllUsers"
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $0 == ""
      InitPluginsDir
      !if "${INSTALLWEBVIEW2MODE}" == "offlineInstaller"
        File "/oname=$PLUGINSDIR\webview2-setup.exe" "${WEBVIEW2INSTALLERPATH}"
      !else
        File "/oname=$PLUGINSDIR\webview2-setup.exe" "${WEBVIEW2BOOTSTRAPPERPATH}"
      !endif
      DetailPrint "$(installingWebview2)"
      ExecWait '"$PLUGINSDIR\webview2-setup.exe" ${WEBVIEW2INSTALLERARGS} /install' $0
      ${If} $0 <> 0
        Abort "$(webview2AbortError)"
      ${EndIf}
    ${EndIf}
  ${EndIf}
SectionEnd
!macroend

; ---- the names Tauri's installer.nsi uses. The page comes after its defines and variables, so the functions go there.
!macro MULTIUSER_PAGE_INSTALLMODE
  ; (the template sets a PRE function for the page: BsModePage checks the same itself)
  !undef MUI_PAGE_CUSTOMFUNCTION_PRE
  !insertmacro BS_INSTALL_MODE_FUNCTIONS "${PRODUCTNAME}" "${UNINSTKEY}"
  !insertmacro BS_INSTALL_MODE_PAGE_FUNCTIONS
  !insertmacro BS_UNINSTALL_MODE_FUNCTION "uninstall.exe" "${UNINSTKEY}"
  Page custom BsModePage BsModePageLeave
  !ifdef INSTALLWEBVIEW2MODE
    !insertmacro BS_WEBVIEW2_FOR_ALL
  !endif
!macroend
!macro MULTIUSER_INIT
  Call BsModeInit
!macroend
!macro MULTIUSER_UNINIT
  Call un.BsModeInit
!macroend
!endif
