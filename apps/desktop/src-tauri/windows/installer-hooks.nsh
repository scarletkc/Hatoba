; Tauri's NSIS installer inserts these macros (bundle.windows.nsis.installerHooks).

; An uninstall takes the `hatoba` command off the user's PATH. An update keeps it.
; Hatoba edits the PATH itself, because NSIS strings are too short to hold a long one.
; An uninstall also turns launch at login off, but an upgrade by hand keeps it: the new installer
; runs the old uninstaller in place (`_?=`) without `/UPDATE`, and nothing would turn it on again,
; while an uninstall on its own runs from a copy in the temp folder, without Hatoba beside it.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ${If} ${FileExists} "$EXEDIR\${MAINBINARYNAME}.exe"
      ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-command'
    ${Else}
      ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-command --launch-at-login'
    ${EndIf}
  ${EndIf}
!macroend

; `winget uninstall` runs QuietUninstallString. Without one it runs UninstallString, which only
; opens the uninstaller's window, and reports success with nothing removed. Updates run this too,
; so earlier installs get the value.
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${UNINSTKEY}" "QuietUninstallString" "$\"$INSTDIR\uninstall.exe$\" /S"
!macroend
