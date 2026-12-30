; TorTray NSIS installer script.
; Build it with scripts/build-installer.ps1 after "cargo build --release".

Unicode True
!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!ifndef VERSION_NUM
  !define VERSION_NUM "0.1.0.0"
!endif

Name "TorTray ${VERSION}"
OutFile "..\dist\TorTray-Setup-${VERSION}-x64.exe"
InstallDir "$PROGRAMFILES64\TorTray"
InstallDirRegKey HKLM "Software\TorTray" "InstallDir"
RequestExecutionLevel admin
BrandingText "DunganSoft Technologies"

VIProductVersion "${VERSION_NUM}"
VIAddVersionKey /LANG=1033 "ProductName" "TorTray"
VIAddVersionKey /LANG=1033 "FileDescription" "TorTray Setup"
VIAddVersionKey /LANG=1033 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "CompanyName" "DunganSoft Technologies"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Copyright (C) 2026 Gabriel J. Dungan (DunganSoft Technologies)"
VIAddVersionKey /LANG=1033 "OriginalFilename" "TorTray-Setup-${VERSION}-x64.exe"

!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\TorTray.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start TorTray"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "TorTray" SecMain
  SectionIn RO

  SetOutPath "$INSTDIR"
  File "..\target\release\TorTray.exe"
  File "..\README.md"
  File "..\LICENSE"
  File "..\SECURITY.md"
  SetOutPath "$INSTDIR\scripts"
  File "..\scripts\fetch-tor.ps1"
  SetOutPath "$INSTDIR"
  File /r "..\vendor\*.*"

  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKLM "Software\TorTray" "InstallDir" "$INSTDIR"

  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\TorTray" "DisplayName" "TorTray"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\TorTray" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\TorTray" "Publisher" "DunganSoft Technologies"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\TorTray" "DisplayIcon" "$INSTDIR\TorTray.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\TorTray" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\TorTray" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\TorTray" "NoRepair" 1

  CreateDirectory "$SMPROGRAMS\TorTray"
  CreateShortcut "$SMPROGRAMS\TorTray\TorTray.lnk" "$INSTDIR\TorTray.exe"
  CreateShortcut "$SMPROGRAMS\TorTray\Uninstall TorTray.lnk" "$INSTDIR\uninstall.exe"
SectionEnd

Section "Uninstall"
  ExecWait 'taskkill /IM TorTray.exe /F'

  Delete "$INSTDIR\TorTray.exe"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\SECURITY.md"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$INSTDIR\scripts\fetch-tor.ps1"
  RMDir "$INSTDIR\scripts"
  RMDir /r "$INSTDIR\vendor"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\TorTray\TorTray.lnk"
  Delete "$SMPROGRAMS\TorTray\Uninstall TorTray.lnk"
  RMDir "$SMPROGRAMS\TorTray"

  DeleteRegKey HKLM "Software\TorTray"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\TorTray"
SectionEnd
