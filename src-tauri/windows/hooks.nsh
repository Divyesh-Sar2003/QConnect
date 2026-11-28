; QTONZ CONNECT installer hooks (NSIS).
;
; Peers can only reach this computer if Windows Defender Firewall allows inbound
; traffic to the application. The rules are tied to the program, not to port numbers,
; so they keep working when the ports are changed in Network Settings. They apply to
; the Domain and Private profiles only: on a network marked Public the application
; stays unreachable, which is the right default outside the office.
;
; The installer runs per machine (elevated), which is what adding firewall rules needs.
;
; The same file serves both installers. ${PRODUCTNAME} is "QTONZ CONNECT" or
; "QTONZ CONNECT Admin", so each application has rules of its own.

!macro QTONZ_REMOVE_FIREWALL_RULES
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="${PRODUCTNAME} (UDP discovery)"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="${PRODUCTNAME} (TCP messaging and files)"'
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Remove rules from an earlier install first, so an upgrade never leaves duplicates
  ; or a rule pointing at an old path.
  !insertmacro QTONZ_REMOVE_FIREWALL_RULES
  DetailPrint "Adding Windows Firewall rules for ${PRODUCTNAME}"
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="${PRODUCTNAME} (UDP discovery)" dir=in action=allow protocol=UDP program="$INSTDIR\${MAINBINARYNAME}.exe" profile=domain,private enable=yes description="Lets other QTONZ CONNECT devices on the office network find this computer."'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="${PRODUCTNAME} (TCP messaging and files)" dir=in action=allow protocol=TCP program="$INSTDIR\${MAINBINARYNAME}.exe" profile=domain,private enable=yes description="Lets other QTONZ CONNECT devices on the office network send messages and files to this computer."'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DetailPrint "Removing Windows Firewall rules for ${PRODUCTNAME}"
  !insertmacro QTONZ_REMOVE_FIREWALL_RULES
!macroend
