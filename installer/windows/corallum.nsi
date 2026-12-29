; Corallum NSIS Installer (per-user, zero UAC elevation by default)
; Build with: makensis /DVERSION=0.1.0 installer\windows\corallum.nsi

!ifndef VERSION
  !define VERSION "0.1.0"
!endif

!define APP_NAME "Corallum"
!define EXE_NAME "corallum.exe"
!define INSTALL_DIR "$LOCALAPPDATA\Programs\Corallum"

Name "${APP_NAME} ${VERSION}"
OutFile "..\..\dist\corallum-${VERSION}-x86_64-windows-setup.exe"
InstallDir "${INSTALL_DIR}"
RequestExecutionLevel user
SetCompressor /SOLID lzma

Page directory
Page components
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "${APP_NAME} (Required)" SecCore
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "..\..\target\release\${EXE_NAME}"
  File /nonfatal "..\..\LICENSE"
  File /nonfatal "..\..\README.md"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${EXE_NAME}"

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "UninstallString" "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "InstallLocation" "$INSTDIR"
SectionEnd

Section "Desktop Shortcut" SecDesktop
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${EXE_NAME}"
SectionEnd

Section "Windows Explorer Context Menu (HKCU)" SecContextMenu
  WriteRegStr HKCU "Software\Classes\Directory\shell\Corallum" "" "Open with Corallum"
  WriteRegStr HKCU "Software\Classes\Directory\shell\Corallum" "Icon" '"$INSTDIR\${EXE_NAME}"'
  WriteRegStr HKCU "Software\Classes\Directory\shell\Corallum\command" "" '"$INSTDIR\${EXE_NAME}" "%1"'

  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\Corallum" "" "Open with Corallum"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\Corallum" "Icon" '"$INSTDIR\${EXE_NAME}"'
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\Corallum\command" "" '"$INSTDIR\${EXE_NAME}" "%V"'
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  RMDir /r "$SMPROGRAMS\${APP_NAME}"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\Corallum"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\Corallum"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
  RMDir /r "$INSTDIR"
SectionEnd
