; Compiled only for the disposable test installer. Abort before any changes
; unless NSIS can see the unique marker in the process-private user hive.
; Child processes, including Setup's preference reader, must use this profile.
System::Call 'kernel32::SetEnvironmentVariableW(w "LOCALAPPDATA", w "${TEST_ROOT}") i.r0'
${If} $0 = 0
    SetErrorLevel 9
    Quit
${EndIf}
StrCpy $INSTDIR "${TEST_ROOT}\Programs\Sprites"
StrCpy $MenuLink "${TEST_ROOT}\Start Menu\Sprites.lnk"
System::Call 'advapi32::RegLoadAppKeyW(w "${TEST_ROOT}\user.dat", *p.r1, i 0xf003f, i 1, i 0) i.r0'
${If} $0 = 0
    System::Call 'advapi32::RegOverridePredefKey(p 0x80000001, p r1) i.r0'
${EndIf}
${If} $0 = 0
    ReadRegStr $0 HKCU "Test" "Profile"
${EndIf}
${If} $0 != "${TEST_ROOT}"
    SetErrorLevel 9
    Quit
${EndIf}
