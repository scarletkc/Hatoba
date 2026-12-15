; Tauri's NSIS installer inserts these macros (bundle.windows.nsis.installerHooks).

; Settings > Apps shows ScarletKc as the publisher. Without bundle.publisher, Tauri takes `hatoba`
; from the identifier, and Tauri's Microsoft Store guide warns that the Store refuses a publisher
; that matches the product name. bundle.publisher would also rename the registry key that
; remembers the install folder, so an update would install into the default folder instead of the
; one people chose. Both installers write it, because a copy from the Store updates from the other.
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${UNINSTKEY}" "Publisher" "ScarletKc"
!macroend

; An uninstall takes the `hatoba` command off the user's PATH. An update keeps it.
; Hatoba edits the PATH itself, because NSIS strings are too short to hold a long one.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-command'
  ${EndIf}
!macroend
