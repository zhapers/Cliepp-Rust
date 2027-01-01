; Installer NSIS Cliepp — satu-satunya distribusi (ADR-026).
; Program Files, shortcut
; opsional, uninstaller resmi, data di %LOCALAPPDATA%\clipx
; (nama folder lama dipertahankan supaya data versi Python terbaca;
; lihat ADR-025). Autostart HANYA bila user centang eksplisit
; (section /o = default tidak tercentang); uninstaller menghapusnya.
; WebView2 Runtime komponen sistem Microsoft: dicek, TIDAK
; diinstall diam-diam — bila absen installer berhenti dan
; menawarkan halaman unduhan resmi.
;
; Build (GitHub Actions windows-latest):
;   makensis /DVERSION=0.1.9 /DSTAGE=Cliepp-installer-stage ^
;     /DOUTFILE=Cliepp-0.1.9-setup.exe packaging\installer.nsi
; STAGE berisi layout program (sama payload update internal).

Unicode True
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!ifndef VERSION
  !define VERSION "0.1.13"
!endif
!ifndef STAGE
  !define STAGE "Cliepp-installer-stage"
!endif
!ifndef OUTFILE
  !define OUTFILE "Cliepp-${VERSION}-setup.exe"
!endif

Name "Cliepp ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\Cliepp"
InstallDirRegKey HKLM "Software\Cliepp" "InstallDir"
BrandingText "Cliepp ${VERSION}"

!include "MUI2.nsh"
!define MUI_ABORTWARNING
!define MUI_ICON "${__FILEDIR__}\..\rust\app\icons\icon.ico"
!define MUI_UNICON "${__FILEDIR__}\..\rust\app\icons\icon.ico"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\Cliepp.exe"
!define MUI_FINISHPAGE_RUN_PARAMETERS "app"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Indonesian"

Function .onInit
  ; WebView2 Runtime: cek registry GUID resmi Microsoft.
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  StrCmp $0 "" check_hkcu
  StrCmp $0 "0.0.0.0" check_hkcu webview2_ok
  check_hkcu:
  ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  StrCmp $0 "" webview2_missing
  StrCmp $0 "0.0.0.0" webview2_missing webview2_ok
  webview2_missing:
    MessageBox MB_YESNO|MB_ICONEXCLAMATION "Cliepp membutuhkan Microsoft Edge WebView2 Runtime (komponen sistem Microsoft) dan komponen itu belum terdeteksi.$\n$\nInstaller tidak menginstallnya diam-diam. Buka halaman unduhan resmi Microsoft sekarang? Sesudah memasangnya, jalankan installer ini lagi." IDYES open_download
    Abort
    open_download:
    ExecShell "open" "https://go.microsoft.com/fwlink/p/?LinkId=2124703"
    Abort
  webview2_ok:
FunctionEnd

Section "Cliepp (wajib)" SecCore
  SectionIn RO
  SetOutPath "$INSTDIR"
  ; Layout program utuh; data user %LOCALAPPDATA%\clipx.
  File /r "${STAGE}\*.*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKLM "Software\Cliepp" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Cliepp" "DisplayName" "Cliepp ${VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Cliepp" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Cliepp" "Publisher" "zhapers"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Cliepp" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Cliepp" "DisplayIcon" "$INSTDIR\Cliepp.exe"
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Cliepp" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Cliepp" "NoRepair" 1
SectionEnd

Section "Shortcut Desktop" SecDesktopShortcut
  CreateShortcut "$DESKTOP\Cliepp.lnk" "$INSTDIR\Cliepp.exe" "app" "$INSTDIR\Cliepp.exe"
SectionEnd

Section "Shortcut Start Menu" SecStartMenu
  CreateDirectory "$SMPROGRAMS\Cliepp"
  CreateShortcut "$SMPROGRAMS\Cliepp\Cliepp.lnk" "$INSTDIR\Cliepp.exe" "app" "$INSTDIR\Cliepp.exe"
  CreateShortcut "$SMPROGRAMS\Cliepp\Uninstall Cliepp.lnk" "$INSTDIR\Uninstall.exe"
SectionEnd

; Autostart: /o = default TIDAK tercentang. Hanya centang eksplisit
; user yang menulis Run key; uninstaller selalu menghapusnya.
Section /o "Jalankan Cliepp saat Windows mulai (autostart)" SecAutostart
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Cliepp" '"$INSTDIR\Cliepp.exe" app'
SectionEnd

LangString DESC_SecCore ${LANG_ENGLISH} "Cliepp program files (required)."
LangString DESC_SecCore ${LANG_INDONESIAN} "File program Cliepp (wajib)."
LangString DESC_SecDesktopShortcut ${LANG_ENGLISH} "Desktop shortcut (optional)."
LangString DESC_SecDesktopShortcut ${LANG_INDONESIAN} "Shortcut Desktop (opsional)."
LangString DESC_SecStartMenu ${LANG_ENGLISH} "Start Menu shortcuts (optional)."
LangString DESC_SecStartMenu ${LANG_INDONESIAN} "Shortcut Start Menu (opsional)."
LangString DESC_SecAutostart ${LANG_ENGLISH} "Start Cliepp when Windows starts. Off by default; only if you tick this."
LangString DESC_SecAutostart ${LANG_INDONESIAN} "Jalankan Cliepp saat Windows mulai. Default mati; hanya bila kamu centang."

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} $(DESC_SecCore)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktopShortcut} $(DESC_SecDesktopShortcut)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartMenu} $(DESC_SecStartMenu)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAutostart} $(DESC_SecAutostart)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  ; Autostart + shortcut + registry selalu dibersihkan.
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Cliepp"
  Delete "$DESKTOP\Cliepp.lnk"
  Delete "$SMPROGRAMS\Cliepp\Cliepp.lnk"
  Delete "$SMPROGRAMS\Cliepp\Uninstall Cliepp.lnk"
  RMDir "$SMPROGRAMS\Cliepp"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Cliepp"
  DeleteRegKey HKLM "Software\Cliepp"
  ; Program dihapus; data user ditanya, default SIMPAN (tombol No).
  RMDir /r "$INSTDIR"
  MessageBox MB_YESNO|MB_DEFBUTTON2|MB_ICONQUESTION "Hapus juga data user Cliepp di $LOCALAPPDATA\clipx (project, pengaturan, model)?$\n$\nPilih No untuk menyimpannya (default)." IDYES delete_data
  Goto done
  delete_data:
    RMDir /r "$LOCALAPPDATA\clipx"
  done:
SectionEnd
