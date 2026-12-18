; The Microsoft Store installer's hooks (tauri.microsoftstore.conf.json): the ones every installer
; has, and one more.
!include "${__FILEDIR__}\installer-hooks.nsh"

; The Store runs its installer with /S whenever someone chooses Install, also over a Hatoba that was
; installed another way, or that has updated itself past the Store's version since. Leave an equal
; or newer install as it is, before the app is closed, and exit 0, which the Store and winget take
; as a finished install.
!macro NSIS_HOOK_PREINSTALL
  ${If} ${Silent}
    ReadRegStr $0 SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${If} $0 != ""
      nsis_tauri_utils::SemverCompare "${VERSION}" $0
      Pop $0
      ${If} $0 <> 1
        SetErrorLevel 0
        Quit
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend
