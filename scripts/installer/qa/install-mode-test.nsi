; Runs the setup's choice between "just me" and "everyone" (src-tauri/installer/install-mode.nsh) on its own and writes what
; it decided. Installs nothing and never asks for administrator rights: BS_QA_NO_ELEVATE writes the second start to
; elevate.txt beside the test and answers with that exit code. install-mode-test.py builds and runs it.
;   makensis /DROOT=<repo> /DOUTFILE=<test.exe> /DUNINSTKEY=<key> /DBS_QA_NO_ELEVATE=<code> install-mode-test.nsi
; With /DBS_ELEVATE_VERB=open in place of BS_QA_NO_ELEVATE the second start is really made, without rights: it finds
; second.flag beside it, writes its command line to second.txt and ends with code 42.
Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include x64.nsh
!define PRODUCTNAME "BetterSPICE"
!define MULTIUSER_INSTALLMODE_FUNCTION FromBefore
!include "${ROOT}\src-tauri\installer\install-mode.nsh"
; the guard in install-mode.nsh keeps this out, as in Tauri's installer.nsi
!include MultiUser.nsh
Var PassiveMode
Var CmdLineInstallDir

Name "BetterSPICE install mode test"
OutFile "${OUTFILE}"
InstallDir "placeholder"

!define MUI_PAGE_CUSTOMFUNCTION_SHOW BsWelcomeShow
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MULTIUSER_PAGE_INSTALLMODE
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function SkipIfPassive
FunctionEnd

Function FromBefore
  ${If} $CmdLineInstallDir != ""
    StrCpy $INSTDIR $CmdLineInstallDir
  ${EndIf}
FunctionEnd

Function .onInit
  SetRegView 64
  ${GetOptions} $CMDLINE "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ${If} $INSTDIR != "placeholder"
    StrCpy $CmdLineInstallDir $INSTDIR
  ${EndIf}
  ${If} ${FileExists} "$EXEDIR\second.flag"
    FileOpen $0 "$EXEDIR\second.txt" w
    FileWriteUTF16LE /BOM $0 "$CMDLINE|$CmdLineInstallDir"
    FileClose $0
    SetErrorLevel 42
    Quit
  ${EndIf}
  !ifdef BS_ELEVATE_VERB
    !if "${BS_ELEVATE_VERB}" == "open"
      FileOpen $0 "$EXEDIR\second.flag" w
      FileClose $0
    !endif
  !endif
  !insertmacro MULTIUSER_INIT
FunctionEnd

Section
  FileOpen $0 "$EXEDIR\mode.txt" w
  FileWriteUTF16LE /BOM $0 "$MultiUser.InstallMode|$INSTDIR|$BsAccount|$SMPROGRAMS"
  FileClose $0
  !ifdef WITH_UNINSTALLER
    SetOutPath "$INSTDIR"
    WriteUninstaller "$INSTDIR\uninstall.exe"
  !endif
SectionEnd

Function un.onInit
  SetRegView 64
  !insertmacro MULTIUSER_UNINIT
FunctionEnd

Section Uninstall
  FileOpen $0 "$INSTDIR\mode.txt" w
  FileWriteUTF16LE /BOM $0 "$MultiUser.InstallMode|$INSTDIR"
  FileClose $0
SectionEnd
