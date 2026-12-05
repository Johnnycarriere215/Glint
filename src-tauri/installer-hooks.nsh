; Glint installer hooks (bundle.windows.nsis.installerHooks).
;
; Install per-user apps into %LOCALAPPDATA%\Programs\Glint, the standard place, instead of
; Tauri's default %LOCALAPPDATA%\Glint. On some Windows 11 builds the shell can't read icons
; from a direct child of %LOCALAPPDATA%, so Start, search, the desktop and the taskbar showed a
; blank icon for Glint. %LOCALAPPDATA%\Glint stays Glint's data folder (buffer, logs, WebView).

!macro NSIS_HOOK_PREINSTALL
  ${If} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}"
    ; Move an install from the old location: close it, then delete only its program files.
    ${If} ${FileExists} "$LOCALAPPDATA\${PRODUCTNAME}\${MAINBINARYNAME}.exe"
      nsExec::Exec '"$LOCALAPPDATA\${PRODUCTNAME}\${MAINBINARYNAME}.exe" --quit'
      Pop $0
      Sleep 1500
      Delete "$LOCALAPPDATA\${PRODUCTNAME}\${MAINBINARYNAME}.exe"
      Delete "$LOCALAPPDATA\${PRODUCTNAME}\ffmpeg.exe"
      Delete "$LOCALAPPDATA\${PRODUCTNAME}\uninstall.exe"
      Delete "$LOCALAPPDATA\${PRODUCTNAME}\licenses\LICENSE.txt"
      Delete "$LOCALAPPDATA\${PRODUCTNAME}\licenses\FFMPEG-LICENSE.txt"
      RMDir "$LOCALAPPDATA\${PRODUCTNAME}\licenses"
    ${EndIf}
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCTNAME}"
    SetOutPath $INSTDIR
  ${EndIf}
!macroend
