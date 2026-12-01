; DiskPilot's additions to Tauri's NSIS installer.
;
; On a fresh install that someone is clicking through (not silent, not
; passive, not an update), ask whether DiskPilot may check GitHub for updates
; once a day. The answer is left in HKCU\Software\DiskPilot\UpdateCheck;
; the app reads it once on first launch and removes it, and Settings >
; Updates changes it afterwards. Updates keep the choice already made.

!macro NSIS_HOOK_POSTINSTALL
  ${If} $PassiveMode <> 1
  ${AndIf} $UpdateMode <> 1
  ${AndIfNot} ${Silent}
    MessageBox MB_YESNO|MB_ICONQUESTION "Let DiskPilot check GitHub for a new version once a day?$\r$\n$\r$\nNothing about you or this PC is sent with the check, and an update installs only when you choose to. You can change this later in Settings > Updates." /SD IDYES IDNO dp_updates_off
    WriteRegDWORD HKCU "Software\DiskPilot" "UpdateCheck" 1
    Goto dp_updates_done
    dp_updates_off:
    WriteRegDWORD HKCU "Software\DiskPilot" "UpdateCheck" 0
    dp_updates_done:
  ${EndIf}
!macroend

; Remove the answer if the app never ran to read it.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\DiskPilot" "UpdateCheck"
    DeleteRegKey /ifempty HKCU "Software\DiskPilot"
  ${EndIf}
!macroend
