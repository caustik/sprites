Unicode true
RequestExecutionLevel user
ManifestDPIAware true
SetFont "Segoe UI" 9
SetCompressor /SOLID lzma
AllowSkipFiles off
AutoCloseWindow true
Name "Sprites"
BrandingText "APU Software, LLC"
OutFile "${OUTPUT}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Sprites"
VIAddVersionKey "CompanyName" "APU Software, LLC"
VIAddVersionKey "FileDescription" "Sprites Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright 2026 APU Software, LLC"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "WordFunc.nsh"
!include "x64.nsh"
!include "Win\COM.nsh"

!define APP_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Caustik.Sprites"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUN_NAME "Caustik.Sprites"
!define MUI_ICON "${PAYLOAD}\pip.ico"
!define MUI_UNICON "${PAYLOAD}\pip.ico"
!define MUI_BGCOLOR "25253F"
!define MUI_TEXTCOLOR "FFFFFF"
!define MUI_ABORTWARNING
!define MUI_UNCONFIRMPAGE_TEXT_TOP "Remove Sprites and its Explorer options from this account? Your settings and collections will stay where they are."

Var MenuLink
Var Owner
Var PreviousVersion
Var Network
Var NetworkBox
Var Startup
Var StartupBox
Var Launch
Var LaunchBox
Var Stage
Var NewLink

Page custom Options SaveOptions
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!macro Stop message
    MessageBox MB_ICONEXCLAMATION|MB_OK "${message}" /SD IDOK
    SetErrorLevel 2
    Abort
!macroend

!macro Init
    SetShellVarContext current
    SetRegView 64
    ${IfNot} ${IsNativeAMD64}
        !insertmacro Stop "This installer requires x64 Windows."
    ${EndIf}
    !ifdef TEST_ROOT
        !include "test.nsh"
    !else
        StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Sprites"
        StrCpy $MenuLink "$SMPROGRAMS\Sprites.lnk"
    !endif
    System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\Caustik.Sprites.Setup") p.r0 ?e'
    Pop $1
    ${If} $0 P= 0
    ${OrIf} $1 = 183
        !insertmacro Stop "Another copy of Sprites Setup is running. Try again when it finishes."
    ${EndIf}
    ReadRegStr $PreviousVersion HKCU "${APP_KEY}" "DisplayVersion"
    ReadRegStr $Owner HKCU "${APP_KEY}" "InstallLocation"
    ReadRegStr $0 HKCU "${APP_KEY}" "UninstallString"
    ${If} $Owner != ""
    ${OrIf} $0 != ""
    ${OrIf} $PreviousVersion != ""
        ${If} $Owner != $INSTDIR
        ${OrIf} $0 != '"$INSTDIR\Uninstall.exe"'
            !insertmacro Stop "Another installation owns the Sprites entry in Installed apps."
        ${EndIf}
    ${EndIf}
!macroend

Function .onInit
    !insertmacro Init
    ${If} $PreviousVersion != ""
        ${VersionCompare} "$PreviousVersion" "${VERSION}" $1
        ${If} $1 = 1
            !insertmacro Stop "A newer version of Sprites is already installed."
        ${EndIf}
    ${EndIf}
    ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_NAME}"
    StrCpy $Startup 0
    ${If} $0 == '"$INSTDIR\sprites.exe"'
        StrCpy $Startup 1
    ${ElseIf} $0 != ""
        StrCpy $Startup -1
    ${EndIf}
    ${GetParameters} $0
    ${GetOptions} $0 "/STARTUP=" $1
    ${IfNot} ${Errors}
        ${If} $Startup == -1
            !insertmacro Stop "A different program owns the Sprites startup entry."
        ${EndIf}
        ${If} $1 != "0"
        ${AndIf} $1 != "1"
            !insertmacro Stop "Use /STARTUP=1 or /STARTUP=0."
        ${EndIf}
        StrCpy $Startup $1
    ${EndIf}
FunctionEnd

Function Options
    ; Only the interactive page reads the preference. Use the bundled executable
    ; so a first install and an update both understand the current settings file.
    InitPluginsDir
    File "/oname=$PLUGINSDIR\sprites.exe" "${PAYLOAD}\sprites.exe"
    nsExec::ExecToStack '"$PLUGINSDIR\sprites.exe" --setup-network'
    Pop $0
    Pop $Network
    ${If} $0 != 0
        StrCpy $Network ""
    ${EndIf}
    !insertmacro MUI_HEADER_TEXT "Sprites ${VERSION}" "Desktop companions for this Windows account"
    nsDialogs::Create 1018
    Pop $0
    ${If} $0 == error
        Abort
    ${EndIf}
    ${If} $PreviousVersion == ""
        StrCpy $2 "Meet Pip"
        StrCpy $1 "Drop Pip onto a title bar and slide the window out from under him. He'll land on the next one."
    ${Else}
        StrCpy $2 "Update Sprites"
        StrCpy $1 "Close Sprites before continuing. Your collections, preferences and File Explorer choices stay in place."
        GetDlgItem $0 $HWNDPARENT 1
        SendMessage $0 ${WM_SETTEXT} 0 "STR:Update"
    ${EndIf}
    ${NSD_CreateLabel} 5u 3u 285u 14u "$2"
    Pop $0
    CreateFont $2 "Segoe UI" 12 700
    SetCtlColors $0 "423295" "transparent"
    SendMessage $0 ${WM_SETFONT} $2 1
    ${NSD_CreateLabel} 5u 20u 285u 21u "$1"
    Pop $0
    ${NSD_CreateCheckbox} 5u 44u 285u 13u "Join the public Sprites network"
    Pop $NetworkBox
    StrCpy $1 "Anyone online can throw Pip, Glint or Wisp onto your desktop.$\r$\nThe app never uploads your sprite files."
    ${If} $Network == "unset"
        ${If} $PreviousVersion == ""
            ${NSD_Check} $NetworkBox
        ${EndIf}
    ${ElseIf} $Network == "0"
    ${OrIf} $Network == "1"
        ${NSD_SetState} $NetworkBox $Network
    ${Else}
        StrCpy $Network ""
        EnableWindow $NetworkBox 0
        StrCpy $1 "Setup couldn't read your settings. Right-click the tray fox and choose Settings to go online."
    ${EndIf}
    ${NSD_CreateLabel} 17u 58u 273u 21u "$1"
    Pop $0
    ${NSD_CreateCheckbox} 5u 81u 285u 13u "Start Sprites when I sign in"
    Pop $StartupBox
    ${If} $Startup == -1
        EnableWindow $StartupBox 0
    ${Else}
        ${NSD_SetState} $StartupBox $Startup
    ${EndIf}
    ${NSD_CreateCheckbox} 5u 97u 285u 13u "Open Sprites when setup finishes"
    Pop $LaunchBox
    ${If} $Network != ""
        ${NSD_Check} $LaunchBox
    ${EndIf}
    ${NSD_CreateLabel} 5u 114u 285u 11u "Click the fox by the clock to browse characters or go offline."
    Pop $0
    ${NSD_CreateLabel} 5u 127u 285u 11u "Created by Aaron (caustik)"
    Pop $0
    nsDialogs::Show
FunctionEnd

Function SaveOptions
    ${If} $Network != ""
        ${NSD_GetState} $NetworkBox $Network
    ${EndIf}
    ${If} $Startup != -1
        ${NSD_GetState} $StartupBox $Startup
    ${EndIf}
    ${NSD_GetState} $LaunchBox $Launch
FunctionEnd

; The same files participate in the upgrade, rollback and uninstall.
!macro Payload action
    !insertmacro ${action} "sprites.exe"
    !insertmacro ${action} "sprites-shell.exe"
    !insertmacro ${action} "sprites_thumbnails.dll"
    !insertmacro ${action} "Notices.txt"
    !insertmacro ${action} "Uninstall.exe"
!macroend

!macro CheckFile name
    ${If} ${FileExists} "$INSTDIR\${name}"
        ${If} $PreviousVersion == ""
            !insertmacro Stop "The installation folder already contains ${name}. Move that copy before installing Sprites."
        ${EndIf}
        ; Require write and delete access before changing any files or registrations.
        System::Call 'kernel32::CreateFileW(w "$INSTDIR\${name}", i 0x40010000, i 0, p 0, i 3, i 0, p 0) p.r0'
        ${If} $0 P= -1
            !insertmacro Stop "Windows is using ${name}. Exit Sprites and close Explorer windows showing sprite files. If this continues, sign out and back in, then try again."
        ${EndIf}
        System::Call 'kernel32::CloseHandle(p r0)'
    ${EndIf}
!macroend

!macro Replace name
    ${If} ${FileExists} "$INSTDIR\${name}"
        Rename "$INSTDIR\${name}" "$Stage\old-${name}"
        IfErrors rollback
    ${EndIf}
    Rename "$Stage\${name}" "$INSTDIR\${name}"
    IfErrors rollback
!macroend

!macro Restore name
    IfFileExists "$Stage\${name}" +2
    Delete "$INSTDIR\${name}"
    IfFileExists "$Stage\old-${name}" 0 +2
    Rename "$Stage\old-${name}" "$INSTDIR\${name}"
    Delete "$Stage\${name}"
!macroend

!macro Discard name
    Delete "$Stage\old-${name}"
!macroend

!macro Remove name
    Delete "$INSTDIR\${name}"
!macroend

Section "Sprites"
    !insertmacro Payload CheckFile
    ; Finish extracting on the same volume before replacing any files.
    ClearErrors
    SetOutPath "$INSTDIR"
    GetTempFileName $Stage "$INSTDIR"
    IfErrors failed
    Delete "$Stage"
    SetOutPath "$Stage"
    IfErrors failed
    File "${PAYLOAD}\sprites.exe"
    File "${PAYLOAD}\sprites-shell.exe"
    File "${PAYLOAD}\sprites_thumbnails.dll"
    File "${PAYLOAD}\Notices.txt"
    WriteUninstaller "$Stage\Uninstall.exe"
    IfErrors failed
    SetOutPath "$INSTDIR"
    !insertmacro Payload Replace

    ${IfNot} ${FileExists} "$MenuLink"
        CreateShortcut "$MenuLink" "$INSTDIR\sprites.exe"
        IfErrors rollback
        StrCpy $NewLink 1
    ${EndIf}
    WriteRegStr HKCU "${APP_KEY}" "DisplayName" "Sprites"
    WriteRegStr HKCU "${APP_KEY}" "Publisher" "APU Software, LLC"
    WriteRegStr HKCU "${APP_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${APP_KEY}" "DisplayIcon" "$INSTDIR\sprites.exe"
    WriteRegStr HKCU "${APP_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${APP_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${APP_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKCU "${APP_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${APP_KEY}" "NoRepair" 1
    IfErrors undoRegistration

    ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_NAME}"
    ClearErrors
    ${If} $Startup == 1
    ${AndIf} $0 == ""
        WriteRegStr HKCU "${RUN_KEY}" "${RUN_NAME}" '"$INSTDIR\sprites.exe"'
    ${ElseIf} $Startup == 0
    ${AndIf} $0 == '"$INSTDIR\sprites.exe"'
        DeleteRegValue HKCU "${RUN_KEY}" "${RUN_NAME}"
    ${EndIf}
    IfErrors undoRegistration
    ; Silent setup never visits SaveOptions. Leave both saved choices and
    ; missing settings untouched, including during a silent upgrade.
    ${If} $Network != ""
        ExecWait '"$INSTDIR\sprites.exe" --setup-network $Network' $1
        ${If} ${Errors}
        ${OrIf} $1 != 0
            ${If} $Startup == 1
            ${AndIf} $0 == ""
                DeleteRegValue HKCU "${RUN_KEY}" "${RUN_NAME}"
            ${ElseIf} $Startup == 0
            ${AndIf} $0 == '"$INSTDIR\sprites.exe"'
                WriteRegStr HKCU "${RUN_KEY}" "${RUN_NAME}" $0
            ${EndIf}
            Goto undoRegistration
        ${EndIf}
    ${EndIf}
    !insertmacro Payload Discard
    RMDir "$Stage"
    ${If} $Launch == 1
        Exec '"$INSTDIR\sprites.exe"'
    ${EndIf}
    Goto done

    undoRegistration:
    ${If} $PreviousVersion == ""
        DeleteRegKey HKCU "${APP_KEY}"
    ${Else}
        WriteRegStr HKCU "${APP_KEY}" "DisplayVersion" "$PreviousVersion"
    ${EndIf}
    ${If} $NewLink == 1
        Delete "$MenuLink"
    ${EndIf}
    rollback:
    !insertmacro Payload Restore
    RMDir "$Stage"
    failed:
    !insertmacro Stop "Windows could not finish installing Sprites. Check the installation folder and try again."
    done:
SectionEnd

Function un.onInit
    SetAutoClose true
    StrCpy $R0 $INSTDIR
    !insertmacro Init
    ${If} $Owner != $INSTDIR
    ${OrIf} $R0 != $INSTDIR
    ${OrIf} $PreviousVersion != "${VERSION}"
        !insertmacro Stop "Use the uninstaller for the installed version of Sprites."
    ${EndIf}
FunctionEnd

; Users can replace the shortcut. Remove only a link to this installation.
Function un.RemoveShortcut
    IfFileExists "$MenuLink" 0 done
    !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
    ${If} $0 P<> 0
        ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
        ${If} $1 P<> 0
            ${IPersistFile::Load} $1 '("$MenuLink",0).r2'
            ${If} $2 = 0
                ${IShellLink::GetPath} $0 '(.r3,${NSIS_MAX_STRLEN},0,0).r2'
                ${If} $2 = 0
                ${AndIf} $3 == "$INSTDIR\sprites.exe"
                    Delete "$MenuLink"
                ${EndIf}
            ${EndIf}
            ${IUnknown::Release} $1 ""
        ${EndIf}
        ${IUnknown::Release} $0 ""
    ${EndIf}
    done:
FunctionEnd

Section "Uninstall"
    !insertmacro Payload CheckFile
    nsExec::ExecToLog '"$INSTDIR\sprites-shell.exe" cleanup'
    Pop $0
    ${If} $0 != 0
        !insertmacro Stop "Could not remove the Explorer settings for this copy. Run Setup again to repair Sprites, then retry."
    ${EndIf}
    ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_NAME}"
    ${If} $0 == '"$INSTDIR\sprites.exe"'
        DeleteRegValue HKCU "${RUN_KEY}" "${RUN_NAME}"
    ${EndIf}
    Call un.RemoveShortcut
    ClearErrors
    !insertmacro Payload Remove
    IfErrors incomplete
    DeleteRegKey HKCU "${APP_KEY}"
    IfErrors incomplete
    RMDir "$INSTDIR"
    Goto done
    incomplete:
    !insertmacro Stop "Windows could not finish removing Sprites. Close any remaining Sprites windows and try again."
    done:
SectionEnd
