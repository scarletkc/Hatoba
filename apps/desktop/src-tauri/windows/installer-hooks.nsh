; Tauri's NSIS installer inserts these macros (bundle.windows.nsis.installerHooks).

; An uninstall takes the `hatoba` command off the user's PATH. An update keeps it.
; Hatoba edits the PATH itself, because NSIS strings are too short to hold a long one.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-command'
  ${EndIf}
!macroend

; An uninstall turns launch at login off (`platform/autostart.rs`). An update keeps it, and so does
; an upgrade by hand: its installer runs the old uninstaller in place (`_?=`), while an uninstall
; on its own runs from a copy in the temp folder. This runs only once the uninstaller has closed
; Hatoba, so canceling that keeps it too.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
  ${AndIf} $EXEDIR != $INSTDIR
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${BUNDLEID}"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${BUNDLEID}"
  ${EndIf}
!macroend

; `winget uninstall` runs QuietUninstallString. Without one it runs UninstallString, which only
; opens the uninstaller's window, and reports success with nothing removed. Updates run this too,
; so earlier installs get the value.
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${UNINSTKEY}" "QuietUninstallString" "$\"$INSTDIR\uninstall.exe$\" /S"
!macroend
