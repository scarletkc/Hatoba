; Tauri's NSIS installer inserts these macros (bundle.windows.nsis.installerHooks).

; An uninstall takes the `hatoba` command off the user's PATH. An update keeps it.
; Hatoba edits the PATH itself, because NSIS strings are too short to hold a long one.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-command'
  ${EndIf}
!macroend

; `winget uninstall` runs QuietUninstallString. Without one it runs UninstallString, which only
; opens the uninstaller's window, and reports success with nothing removed. Updates run this too,
; so earlier installs get the value.
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${UNINSTKEY}" "QuietUninstallString" "$\"$INSTDIR\uninstall.exe$\" /S"
!macroend
