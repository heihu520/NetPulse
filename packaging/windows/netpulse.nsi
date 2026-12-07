; NetPulse Optional Windows x64 NSIS Installer Script
; Build with: makensis packaging\windows\netpulse.nsi

!include "MUI2.nsh"

Name "NetPulse"
OutFile "..\..\dist\NetPulse-Setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\NetPulse"
RequestExecutionLevel user
Unicode True

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "..\..\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Section "NetPulse" SecMain
    SetOutPath "$INSTDIR"
    File "..\..\dist\NetPulse.exe"
    File "..\..\LICENSE"
    File "..\..\THIRD-PARTY-NOTICES.txt"
    File "..\..\README.md"

    CreateDirectory "$SMPROGRAMS\NetPulse"
    CreateShortcut "$SMPROGRAMS\NetPulse\NetPulse.lnk" "$INSTDIR\NetPulse.exe"
    CreateShortcut "$SMPROGRAMS\NetPulse\Uninstall NetPulse.lnk" "$INSTDIR\Uninstall.exe"
    WriteUninstaller "$INSTDIR\Uninstall.exe"

    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NetPulse" "DisplayName" "NetPulse"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NetPulse" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NetPulse" "Publisher" "NetPulse Contributors"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NetPulse" "DisplayVersion" "0.1.0"
SectionEnd

Section "Uninstall"
    Delete "$INSTDIR\NetPulse.exe"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"

    Delete "$SMPROGRAMS\NetPulse\NetPulse.lnk"
    Delete "$SMPROGRAMS\NetPulse\Uninstall NetPulse.lnk"
    RMDir "$SMPROGRAMS\NetPulse"

    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NetPulse"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "NetPulse"
SectionEnd
