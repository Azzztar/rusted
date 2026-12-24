; Rusted installer: installs for the current user, no administrator permission needed.
; Build: copy rusted.exe to dist\, then run makensis assets\installer.nsi
Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"

; Rusted updates itself with: RustedSetup.exe /S /UPDATE [/KEEPSHELL]
Var Update
Var KeepShell

!define VERSION "1.8.1"
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rusted"
!define WINLOGON "Software\Microsoft\Windows NT\CurrentVersion\Winlogon"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"

Name "Rusted"
OutFile "..\dist\RustedSetup-${VERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\Rusted"
InstallDirRegKey HKCU "${UNINST}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "Rusted ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Rusted"
VIAddVersionKey "FileDescription" "Rusted Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "Attar"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 Attar"

!define MUI_ICON "rusted.ico"
!define MUI_UNICON "rusted.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_WELCOMEPAGE_TITLE "Welcome to Rusted ${VERSION} Setup"
!define MUI_WELCOMEPAGE_TEXT "Rusted gives Windows a lightweight macOS-style desktop: a menu bar, a Dock, Search and its own Files, Notes, Photos and Calculator apps, with extensive customization in Rusted Settings.$\r$\n$\r$\nRusted is installed for your account only and does not need administrator permission.$\r$\n$\r$\nSelect Next to continue."
!define MUI_FINISHPAGE_RUN "$INSTDIR\rusted.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Rusted now"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Close Rusted cleanly: the shell gives the desktop back to Explorer, open apps are asked to close
; (apps with unsaved changes ask first), anything left is stopped.
!macro CloseRusted
  FindWindow $0 "RustedMsg" ""
  IntCmp $0 0 +3
  SendMessage $0 0x0010 0 0 /TIMEOUT=5000
  Sleep 1500
  FindWindow $0 "RupaMsg" ""
  IntCmp $0 0 +3
  SendMessage $0 0x0010 0 0 /TIMEOUT=5000
  Sleep 1500
  nsExec::Exec 'taskkill /IM rusted.exe'
  nsExec::Exec 'taskkill /IM rupa.exe'
  Sleep 2500
  nsExec::Exec 'taskkill /IM rusted.exe /F'
  nsExec::Exec 'taskkill /IM rupa.exe /F'
  Sleep 500
!macroend

Section "Rusted (required)" SecMain
  SectionIn RO
  ; the Rusted that started the update is closing by itself
  StrCmp $Update "1" 0 +2
  Sleep 1500
  !insertmacro CloseRusted

  ; replace the earlier "Rupa" build
  ReadRegStr $1 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rupa" "InstallLocation"
  StrCmp $1 "" no_rupa
  IfFileExists "$1\uninstall.exe" 0 no_rupa
  ExecWait '"$1\uninstall.exe" /S _?=$1'
  Delete "$1\uninstall.exe"
  RMDir "$1"
  no_rupa:

  SetOutPath "$INSTDIR"
  File "..\dist\rusted.exe"
  ExecWait '"$INSTDIR\rusted.exe" --icons "$INSTDIR\icons"'

  CreateDirectory "$SMPROGRAMS\Rusted"
  CreateShortcut "$SMPROGRAMS\Rusted\Rusted.lnk" "$INSTDIR\rusted.exe" "" "$INSTDIR\icons\rusted.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Rusted Settings.lnk" "$INSTDIR\rusted.exe" "settings" "$INSTDIR\icons\settings.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Files.lnk" "$INSTDIR\rusted.exe" "files" "$INSTDIR\icons\files.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Notes.lnk" "$INSTDIR\rusted.exe" "notes" "$INSTDIR\icons\notes.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Photos.lnk" "$INSTDIR\rusted.exe" "photos" "$INSTDIR\icons\photos.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Calculator.lnk" "$INSTDIR\rusted.exe" "calculator" "$INSTDIR\icons\calculator.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\System Settings.lnk" "$INSTDIR\rusted.exe" "system" "$INSTDIR\icons\system.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Control Panel.lnk" "$INSTDIR\rusted.exe" "control" "$INSTDIR\icons\control.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Device Manager.lnk" "$INSTDIR\rusted.exe" "devices" "$INSTDIR\icons\devices.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Task Manager.lnk" "$INSTDIR\rusted.exe" "taskmgr" "$INSTDIR\icons\taskmgr.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Media Player.lnk" "$INSTDIR\rusted.exe" "media" "$INSTDIR\icons\media.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Windows Tweaks.lnk" "$INSTDIR\rusted.exe" "tweaks" "$INSTDIR\icons\tweaks.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Screenshot.lnk" "$INSTDIR\rusted.exe" "screenshot" "$INSTDIR\icons\screenshot.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Clock.lnk" "$INSTDIR\rusted.exe" "clock" "$INSTDIR\icons\clock.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Paint.lnk" "$INSTDIR\rusted.exe" "paint" "$INSTDIR\icons\paint.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Sticky Notes.lnk" "$INSTDIR\rusted.exe" "stickies" "$INSTDIR\icons\stickies.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Sound Recorder.lnk" "$INSTDIR\rusted.exe" "recorder" "$INSTDIR\icons\recorder.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Camera.lnk" "$INSTDIR\rusted.exe" "camera" "$INSTDIR\icons\camera.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Terminal.lnk" "$INSTDIR\rusted.exe" "terminal" "$INSTDIR\icons\terminal.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Services.lnk" "$INSTDIR\rusted.exe" "services" "$INSTDIR\icons\services.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Event Viewer.lnk" "$INSTDIR\rusted.exe" "events" "$INSTDIR\icons\events.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Registry Editor.lnk" "$INSTDIR\rusted.exe" "registry" "$INSTDIR\icons\registry.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Disk Management.lnk" "$INSTDIR\rusted.exe" "disks" "$INSTDIR\icons\disks.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Security.lnk" "$INSTDIR\rusted.exe" "security" "$INSTDIR\icons\security.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Magnifier.lnk" "$INSTDIR\rusted.exe" "magnifier" "$INSTDIR\icons\magnifier.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Keyboard.lnk" "$INSTDIR\rusted.exe" "keyboard" "$INSTDIR\icons\keyboard.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\Task Scheduler.lnk" "$INSTDIR\rusted.exe" "tasks" "$INSTDIR\icons\tasks.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\System Information.lnk" "$INSTDIR\rusted.exe" "sysinfo" "$INSTDIR\icons\sysinfo.ico"
  CreateShortcut "$SMPROGRAMS\Rusted\System Configuration.lnk" "$INSTDIR\rusted.exe" "recovery" "$INSTDIR\icons\recovery.ico"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "Rusted"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "Attar"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\icons\rusted.ico"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
SectionEnd

Section "Open folders with Rusted Files" SecFiles
  ; "Open with" entries, Default apps registration and the File Explorer redirect
  ExecWait '"$INSTDIR\rusted.exe" --integration 1 1'
SectionEnd

Section /o "Keep File Explorer for folders" SecKeep
  ExecWait '"$INSTDIR\rusted.exe" --integration 1 0'
SectionEnd

Section "Start Rusted when I sign in" SecStartup
  ExecWait '"$INSTDIR\rusted.exe" --autostart 1'
SectionEnd

; hidden: when the option above is not selected, that choice is saved too
Section "-Startup choice"
  StrCmp $Update "1" startup_done
  SectionGetFlags ${SecStartup} $0
  IntOp $0 $0 & ${SF_SELECTED}
  IntCmp $0 0 0 +2 +2
  ExecWait '"$INSTDIR\rusted.exe" --autostart 0'
  startup_done:
SectionEnd

Section /o "Use Rusted as the Windows shell (replaces Explorer)" SecShell
  WriteRegStr HKCU "${WINLOGON}" "Shell" '"$INSTDIR\rusted.exe" --login'
  ; as the shell Rusted starts by itself at sign-in
  DeleteRegValue HKCU "${RUN}" "Rusted"
  MessageBox MB_OK|MB_ICONINFORMATION "Rusted will replace Explorer the next time you sign in.$\r$\n$\r$\nEmergency: press Ctrl+Alt+Shift+E to start Explorer again. To return permanently, open the Rusted menu and choose Remove Rusted and Return to Explorer, or uninstall Rusted." /SD IDOK
SectionEnd

; hidden: after an update Rusted starts again
Section "-Restart"
  StrCmp $Update "1" 0 restart_done
  StrCmp $KeepShell "1" 0 +2
  WriteRegStr HKCU "${WINLOGON}" "Shell" '"$INSTDIR\rusted.exe" --login'
  Exec '"$INSTDIR\rusted.exe"'
  restart_done:
SectionEnd

Function .onInstFailed
  ; the earlier version is still there
  StrCmp $Update "1" 0 +2
  Exec '"$INSTDIR\rusted.exe"'
FunctionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "Menu bar, Dock, Search, Files, Notes, Photos, Calculator, Windows Tweaks and Rusted Settings, with Start menu shortcuts."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecFiles} "Folders, drives, Win+E and the File Explorer shortcut open Rusted Files. Notes and Photos are added to Open with. This can be changed later in Rusted Settings."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecKeep} "Folders keep opening in File Explorer. Notes and Photos are still added to Open with."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartup} "The menu bar and Dock appear on top of Explorer every time you sign in."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecShell} "Explorer is not started at sign-in; Rusted provides the desktop, Dock and menu bar. This can be reversed at any time."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
  ; an update changes only the program: every choice made earlier stays as it is
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  IfErrors not_update
  StrCpy $Update "1"
  SectionSetFlags ${SecFiles} 0
  SectionSetFlags ${SecStartup} 0
  ClearErrors
  ${GetOptions} $R0 "/KEEPSHELL" $R1
  IfErrors +2
  StrCpy $KeepShell "1"
  Return
  not_update:
  ; an update keeps "do not start at sign-in" when it was chosen in Rusted Settings
  ClearErrors
  FileOpen $0 "$APPDATA\Rusted\settings.ini" r
  IfErrors init_done
  init_next:
    FileRead $0 $1
    IfErrors init_close
    StrCpy $2 $1 11
    StrCmp $2 "autostart=0" 0 init_next
    SectionSetFlags ${SecStartup} 0
  init_close:
  FileClose $0
  init_done:
FunctionEnd

Function .onSelChange
  ; the two folder options exclude each other
  SectionGetFlags ${SecKeep} $0
  IntOp $0 $0 & ${SF_SELECTED}
  IntCmp $0 0 done
  SectionGetFlags ${SecFiles} $1
  IntOp $1 $1 & ${SF_SELECTED}
  IntCmp $1 0 done
  SectionSetFlags ${SecFiles} 0
  done:
FunctionEnd

Section "Uninstall"
  !insertmacro CloseRusted
  ; undo the File Explorer redirect, Open with entries, taskbar and shell setting
  ExecWait '"$INSTDIR\rusted.exe" --cleanup'
  DeleteRegValue HKCU "${RUN}" "Rusted"
  ReadRegStr $1 HKCU "${WINLOGON}" "Shell"
  StrCmp $1 '"$INSTDIR\rusted.exe" --login' 0 +2
  DeleteRegValue HKCU "${WINLOGON}" "Shell"
  Delete "$SMPROGRAMS\Rusted\*.lnk"
  RMDir "$SMPROGRAMS\Rusted"
  Delete "$APPDATA\Rusted\icons\*.ico"
  RMDir "$APPDATA\Rusted\icons"
  Delete "$INSTDIR\icons\*.ico"
  RMDir "$INSTDIR\icons"
  Delete "$INSTDIR\rusted.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINST}"
  ; make sure the Windows desktop is back if Rusted was the shell
  Sleep 1000
  FindWindow $0 "Shell_TrayWnd" ""
  IntCmp $0 0 0 +2 +2
  Exec "$WINDIR\explorer.exe"
SectionEnd
