; Tauri's NSIS installer inserts these macros (bundle.windows.nsis.installerHooks).

; Installers before bundle.publisher took the publisher `hatoba` from the identifier, and the
; publisher names the registry key that remembers the install folder. An update passes no folder,
; so an update or a silent install that finds only the old key installs into that folder; an
; install that shows the folder page installs where the page says. Copies that skip versions
; still need this.
!macro NSIS_HOOK_PREINSTALL
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ReadRegStr $R0 SHCTX "${MANUPRODUCTKEY}" ""
    ReadRegStr $R1 SHCTX "Software\hatoba\${PRODUCTNAME}" ""
    ${If} $R0 == ""
    ${AndIf} $R1 != ""
    ${AndIf} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}"
    ${AndIf} $R1 != $INSTDIR
      StrCpy $INSTDIR $R1
      SetOutPath $INSTDIR
      ; Section Install created the default folder before this hook.
      RMDir "$LOCALAPPDATA\${PRODUCTNAME}"
    ${EndIf}
  ${EndIf}
!macroend

; An uninstall takes the `hatoba` command off the user's PATH. An update keeps it.
; Hatoba edits the PATH itself, because NSIS strings are too short to hold a long one.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-command'
  ${EndIf}
!macroend
