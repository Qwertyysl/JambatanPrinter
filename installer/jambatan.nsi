; Installer for Windows. Build with
;   makensis -DVERSION=0.1.0 -DEXE=path\to\jambatan.exe -DOUT=path\to\setup.exe jambatan.nsi
Unicode true
!include MUI2.nsh
!include x64.nsh
!include LogicLib.nsh
!include Sections.nsh
!include FileFunc.nsh

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Jambatan"
Name "Jambatan"
OutFile "${OUT}"
Var Update
InstallDir "$PROGRAMFILES64\Jambatan"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Jambatan"
VIAddVersionKey FileDescription "Jambatan"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright ""
VIAddVersionKey CompanyName "Muhammad Nazmi bin Badrul Hisham"

!define MUI_ICON "..\apps\desktop\assets\icon.ico"
!define MUI_UNICON "..\apps\desktop\assets\icon.ico"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION OpenWindow
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Malay"

LangString MAIN ${LANG_ENGLISH} "Jambatan (required)"
LangString MAIN ${LANG_MALAY} "Jambatan (wajib)"
LangString SERVICE ${LANG_ENGLISH} "Always on (Windows service)"
LangString SERVICE ${LANG_MALAY} "Sentiasa hidup (servis Windows)"
LangString FIREWALL ${LANG_ENGLISH} "Allow through the Windows firewall"
LangString FIREWALL ${LANG_MALAY} "Benarkan melalui firewall Windows"
LangString D_MAIN ${LANG_ENGLISH} "The program, with an icon next to the clock."
LangString D_MAIN ${LANG_MALAY} "Program utama, dengan ikon di sebelah jam."
LangString D_SERVICE ${LANG_ENGLISH} "Shares printers from the moment the computer starts, even when nobody is logged in."
LangString D_SERVICE ${LANG_MALAY} "Printer dikongsi sebaik komputer dihidupkan, walaupun tiada sesiapa log masuk."
LangString D_FIREWALL ${LANG_ENGLISH} "Lets devices on the same network connect directly, whichever network this computer is on."
LangString D_FIREWALL ${LANG_MALAY} "Peranti di rangkaian yang sama boleh menyambung terus, tidak kira rangkaian mana komputer ini berada."
LangString NEEDS64 ${LANG_ENGLISH} "Jambatan needs 64-bit Windows 10 or later."
LangString NEEDS64 ${LANG_MALAY} "Jambatan memerlukan Windows 10 64-bit atau lebih baharu."
LangString NOSERVICE ${LANG_ENGLISH} "The Windows service could not be started, so Jambatan only works while you are logged in. Open Settings in Jambatan to try again."
LangString NOSERVICE ${LANG_MALAY} "Servis Windows tidak dapat dimulakan, jadi Jambatan hanya berfungsi semasa anda log masuk. Buka Tetapan dalam Jambatan untuk cuba lagi."
LangString KEEPDATA ${LANG_ENGLISH} "Also delete the settings, allowed devices and print history?"
LangString KEEPDATA ${LANG_MALAY} "Padam juga tetapan, peranti yang dibenarkan dan sejarah cetakan?"

Function un.onInit
  SetRegView 64
FunctionEnd

; The installer has administrator rights; the window must not inherit them.
; The window starts the icon next to the clock if it has to.
Function OpenWindow
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\jambatan.exe"'
FunctionEnd

!macro Stop
  nsExec::Exec '"$SYSDIR\sc.exe" stop Jambatan'
  Pop $0
  ; Jobs in progress are closed properly before the program goes.
  ${If} $0 == 0
    Sleep 4000
  ${EndIf}
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM jambatan.exe'
  Pop $0
  Sleep 500
!macroend

Section "$(MAIN)" S_MAIN
  SectionIn RO
  !insertmacro Stop
  SetOutPath "$INSTDIR"
  File "/oname=jambatan.exe" "${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  SetShellVarContext all
  CreateShortcut "$SMPROGRAMS\Jambatan.lnk" "$INSTDIR\jambatan.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "Jambatan" '"$INSTDIR\jambatan.exe" background'
  WriteRegStr HKLM "Software\Classes\jambatan" "" "URL:Jambatan"
  WriteRegStr HKLM "Software\Classes\jambatan" "URL Protocol" ""
  WriteRegStr HKLM "Software\Classes\jambatan\shell\open\command" "" '"$INSTDIR\jambatan.exe" open "%1"'
  WriteRegStr HKLM "${KEY}" "DisplayName" "Jambatan"
  WriteRegStr HKLM "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${KEY}" "Publisher" "Muhammad Nazmi bin Badrul Hisham"
  WriteRegStr HKLM "${KEY}" "DisplayIcon" "$INSTDIR\jambatan.exe"
  WriteRegStr HKLM "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${KEY}" "NoRepair" 1
SectionEnd

Section "$(FIREWALL)" S_FIREWALL
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Jambatan"'
  Pop $0
  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="Jambatan" dir=in action=allow protocol=UDP program="$INSTDIR\jambatan.exe" profile=any'
  Pop $0
SectionEnd

Section "$(SERVICE)" S_SERVICE
  nsExec::ExecToLog '"$INSTDIR\jambatan.exe" install-service'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION "$(NOSERVICE)" /SD IDOK
  ${EndIf}
SectionEnd

Section -Clean
  ; Whoever leaves the service out during an update does not want it any more.
  ${IfNot} ${SectionIsSelected} ${S_SERVICE}
    nsExec::Exec '"$SYSDIR\sc.exe" delete Jambatan'
    Pop $0
  ${EndIf}
SectionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "$(NEEDS64)"
    Abort
  ${EndIf}
  SetRegView 64
  ; The app updates itself with /S /UPDATE. That keeps what was chosen when it
  ; was installed, and opens the window again.
  ${GetParameters} $1
  ClearErrors
  ${GetOptions} $1 "/UPDATE" $2
  ${IfNot} ${Errors}
    StrCpy $Update 1
    nsExec::Exec '"$SYSDIR\sc.exe" query Jambatan'
    Pop $0
    ${If} $0 != 0
      !insertmacro UnselectSection ${S_SERVICE}
    ${EndIf}
    nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall show rule name="Jambatan"'
    Pop $0
    ${If} $0 != 0
      !insertmacro UnselectSection ${S_FIREWALL}
    ${EndIf}
  ${EndIf}
FunctionEnd

Function .onInstSuccess
  ${If} $Update == 1
    Call OpenWindow
  ${EndIf}
FunctionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${S_MAIN} "$(D_MAIN)"
  !insertmacro MUI_DESCRIPTION_TEXT ${S_FIREWALL} "$(D_FIREWALL)"
  !insertmacro MUI_DESCRIPTION_TEXT ${S_SERVICE} "$(D_SERVICE)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  nsExec::ExecToLog '"$INSTDIR\jambatan.exe" remove-printers'
  Pop $0
  !insertmacro Stop
  nsExec::Exec '"$SYSDIR\sc.exe" delete Jambatan'
  Pop $0
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Jambatan"'
  Pop $0
  SetShellVarContext all
  Delete "$SMPROGRAMS\Jambatan.lnk"
  DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "Jambatan"
  DeleteRegKey HKLM "Software\Classes\jambatan"
  DeleteRegKey HKLM "${KEY}"
  Delete "$INSTDIR\jambatan.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  MessageBox MB_YESNO|MB_DEFBUTTON2 "$(KEEPDATA)" /SD IDNO IDNO keep
    RMDir /r "$APPDATA\Jambatan"
    SetShellVarContext current
    RMDir /r "$LOCALAPPDATA\Jambatan"
  keep:
SectionEnd
