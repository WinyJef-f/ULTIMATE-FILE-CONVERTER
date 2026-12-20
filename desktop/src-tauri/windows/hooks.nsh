; Ultimate File Converter: NSIS installer hooks (included by Tauri's installer.nsi).
; Registers the per-user "Convert with Ultimate File Converter" verb for all
; files (HKCU only; no machine-wide shell extension). Mirrors shell.rs, which
; can repair or remove the same keys from Settings.

!define UFC_VERB_KEY "Software\Classes\*\shell\UltimateFileConverter"

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "${UFC_VERB_KEY}" "MUIVerb" "Convert with Ultimate File Converter"
  WriteRegStr HKCU "${UFC_VERB_KEY}" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr HKCU "${UFC_VERB_KEY}" "MultiSelectModel" "Player"
  WriteRegStr HKCU "${UFC_VERB_KEY}\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegKey HKCU "${UFC_VERB_KEY}"
!macroend
