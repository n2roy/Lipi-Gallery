; Lipi Gallery Windows Installer (NSIS Modern UI 2)
; Per-user install under %LOCALAPPDATA%\Programs\Lipi Gallery (no admin rights required!)

!define APP_NAME        "Lipi Gallery"
!define APP_VERSION     "0.1.0"
!define APP_PUBLISHER   "Lipi"
!define APP_EXE         "Lipi-Gallery.exe"
!define THUMB_DLL       "lipi_thumb_handler.dll"
!define THUMB_CLSID     "{7C3E4A1B-9F28-4D6E-B5A0-8E2C1F4D9A01}"
!define SHELLEX_THUMB   "ShellEx\{e357fccd-a995-4576-b01f-234630154e96}"
!define UNINST_KEY      "Software\Microsoft\Windows\CurrentVersion\Uninstall\LipiGallery"
!define APP_DATA_DIR    "$LOCALAPPDATA\Lipi\Lipi-Gallery\data"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "..\dist\Lipi-Gallery-Setup-${APP_VERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\Lipi Gallery"
InstallDirRegKey HKCU "Software\Lipi\Lipi Gallery" "InstallDir"
RequestExecutionLevel user
Unicode true
SetCompressor /SOLID lzma
SetCompressorDictSize 32

; Version info on the installer itself
VIProductVersion "0.1.0.0"
VIAddVersionKey "ProductName"      "${APP_NAME} Installer"
VIAddVersionKey "FileDescription"  "Setup for ${APP_NAME} Photo & Video Viewer + Editor"
VIAddVersionKey "CompanyName"      "${APP_PUBLISHER}"
VIAddVersionKey "FileVersion"      "${APP_VERSION}"
VIAddVersionKey "ProductVersion"   "${APP_VERSION}"
VIAddVersionKey "LegalCopyright"   "Lipi Gallery"

!include "MUI2.nsh"
!include "FileFunc.nsh"

!define MUI_ICON "..\assets\app.ico"
!define MUI_UNICON "..\assets\app.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME}"

; Installer pages
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

; Uninstaller pages
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Helper macro: register our thumbnail provider on an image extension + SystemFileAssociations
!macro RegisterThumbExt EXT
  WriteRegStr   HKCU "Software\Classes\.${EXT}" "PerceivedType" "image"
  WriteRegDWORD HKCU "Software\Classes\.${EXT}" "Treatment" 0
  WriteRegStr   HKCU "Software\Classes\.${EXT}" "TypeOverlay" ""
  WriteRegStr   HKCU "Software\Classes\.${EXT}\${SHELLEX_THUMB}" "" "${THUMB_CLSID}"
  WriteRegStr   HKCU "Software\Classes\SystemFileAssociations\.${EXT}" "PerceivedType" "image"
  WriteRegDWORD HKCU "Software\Classes\SystemFileAssociations\.${EXT}" "Treatment" 0
  WriteRegStr   HKCU "Software\Classes\SystemFileAssociations\.${EXT}" "TypeOverlay" ""
  WriteRegStr   HKCU "Software\Classes\SystemFileAssociations\.${EXT}\${SHELLEX_THUMB}" "" "${THUMB_CLSID}"
  ReadRegStr    $R0 HKCU "Software\Classes\.${EXT}" ""
  StrCmp        $R0 "" +4
  WriteRegDWORD HKCU "Software\Classes\$R0" "Treatment" 0
  WriteRegStr   HKCU "Software\Classes\$R0" "TypeOverlay" ""
  WriteRegStr   HKCU "Software\Classes\$R0\${SHELLEX_THUMB}" "" "${THUMB_CLSID}"
  WriteRegStr   HKCU "Software\Lipi\Lipi Gallery\Capabilities\FileAssociations" ".${EXT}" "Applications\${APP_EXE}"
!macroend

!macro UnregisterThumbExt EXT
  DeleteRegKey HKCU "Software\Classes\.${EXT}\${SHELLEX_THUMB}"
  DeleteRegKey HKCU "Software\Classes\SystemFileAssociations\.${EXT}\${SHELLEX_THUMB}"
!macroend

; ============================================================================
; Sections
; ============================================================================

Section "!Lipi Gallery (App & Codecs)" SecCore
  SectionIn RO

  ; Ensure any running instance is closed cleanly before replacing binaries
  nsExec::ExecToStack 'taskkill /F /IM "${APP_EXE}"'
  Sleep 250

  SetOutPath "$INSTDIR"
  File "..\target\release\${APP_EXE}"
  File "..\target\release\${THUMB_DLL}"
  File "..\assets\app.ico"

  SetOutPath "$INSTDIR\codecs"
  File "..\target\release\codecs\ffmpeg.exe"
  File "..\target\release\codecs\ffprobe.exe"

  ; Stage thumbnail handler DLL & FFmpeg codecs once into AppData so Explorer's
  ; out-of-process thumbnail surrogate always finds them (copied locally to avoid bloating installer!)
  CreateDirectory "${APP_DATA_DIR}"
  CreateDirectory "${APP_DATA_DIR}\codecs"
  ClearErrors
  CopyFiles /SILENT "$INSTDIR\${THUMB_DLL}" "${APP_DATA_DIR}\${THUMB_DLL}"
  CopyFiles /SILENT "$INSTDIR\codecs\ffmpeg.exe" "${APP_DATA_DIR}\codecs\ffmpeg.exe"
  CopyFiles /SILENT "$INSTDIR\codecs\ffprobe.exe" "${APP_DATA_DIR}\codecs\ffprobe.exe"

  ; Store install path
  WriteRegStr HKCU "Software\Lipi\Lipi Gallery" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Lipi\Lipi Gallery" "Version" "${APP_VERSION}"

  ; Create uninstaller & register in Windows Apps / Add or Remove Programs
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr   HKCU "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr   HKCU "${UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr   HKCU "${UNINST_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr   HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
  WriteRegStr   HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr   HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Windows Explorer Thumbnails (HEIC/HEIF/AVIF/RAW)" SecThumbs
  ; Register COM thumbnail provider CLSID (per-user, no admin required)
  WriteRegStr   HKCU "Software\Classes\CLSID\${THUMB_CLSID}" "" "Lipi Gallery Thumbnail Provider"
  WriteRegDWORD HKCU "Software\Classes\CLSID\${THUMB_CLSID}" "DisableProcessIsolation" 1
  WriteRegStr   HKCU "Software\Classes\CLSID\${THUMB_CLSID}\InprocServer32" "" "${APP_DATA_DIR}\${THUMB_DLL}"
  WriteRegStr   HKCU "Software\Classes\CLSID\${THUMB_CLSID}\InprocServer32" "ThreadingModel" "Apartment"

  ; Ensure any extension associated with Lipi Gallery shows real thumbnails (never the app icon!)
  WriteRegStr   HKCU "Software\Classes\Applications\${APP_EXE}" "FriendlyAppName" "${APP_NAME}"
  WriteRegDWORD HKCU "Software\Classes\Applications\${APP_EXE}" "Treatment" 0
  WriteRegStr   HKCU "Software\Classes\Applications\${APP_EXE}" "TypeOverlay" ""
  WriteRegStr   HKCU "Software\Classes\Applications\${APP_EXE}\DefaultIcon" "" "$INSTDIR\${APP_EXE},0"
  WriteRegStr   HKCU "Software\Classes\Applications\${APP_EXE}\shell\open\command" "" '"$INSTDIR\${APP_EXE}" "%1"'
  WriteRegStr   HKCU "Software\Classes\Applications\${APP_EXE}\${SHELLEX_THUMB}" "" "${THUMB_CLSID}"

  !insertmacro RegisterThumbExt "heic"
  !insertmacro RegisterThumbExt "heif"
  !insertmacro RegisterThumbExt "heics"
  !insertmacro RegisterThumbExt "heifs"
  !insertmacro RegisterThumbExt "hif"
  !insertmacro RegisterThumbExt "avif"
  !insertmacro RegisterThumbExt "avifs"
  !insertmacro RegisterThumbExt "dng"
  !insertmacro RegisterThumbExt "raw"
  !insertmacro RegisterThumbExt "cr2"
  !insertmacro RegisterThumbExt "cr3"
  !insertmacro RegisterThumbExt "nef"
  !insertmacro RegisterThumbExt "arw"
  !insertmacro RegisterThumbExt "orf"
  !insertmacro RegisterThumbExt "rw2"
  !insertmacro RegisterThumbExt "raf"
  !insertmacro RegisterThumbExt "srw"
  !insertmacro RegisterThumbExt "pef"
  !insertmacro RegisterThumbExt "jxl"

  ; Notify Windows Explorer immediately (SHCNE_ASSOCCHANGED = 0x08000000)
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  nsExec::Exec 'ie4uinit.exe -show'
SectionEnd

Section "Register in Open With & Default Apps" SecAssoc
  WriteRegStr HKCU "Software\Classes\Applications\${APP_EXE}" "FriendlyAppName" "${APP_NAME}"
  WriteRegStr HKCU "Software\Classes\Applications\${APP_EXE}\DefaultIcon" "" "$INSTDIR\${APP_EXE},0"
  WriteRegStr HKCU "Software\Classes\Applications\${APP_EXE}\shell\open\command" "" '"$INSTDIR\${APP_EXE}" "%1"'

  WriteRegStr HKCU "Software\Lipi\Lipi Gallery\Capabilities" "ApplicationName" "${APP_NAME}"
  WriteRegStr HKCU "Software\Lipi\Lipi Gallery\Capabilities" "ApplicationDescription" "Fast Google Photos-style image and video viewer with built-in photo & video editors."
  WriteRegStr HKCU "Software\RegisteredApplications" "Lipi Gallery" "Software\Lipi\Lipi Gallery\Capabilities"

  ; Common photo & video types so Lipi Gallery appears in Settings -> Default apps
  !macro AddCap EXT
    WriteRegStr HKCU "Software\Lipi\Lipi Gallery\Capabilities\FileAssociations" ".${EXT}" "Applications\${APP_EXE}"
    WriteRegStr HKCU "Software\Classes\Applications\${APP_EXE}\SupportedTypes" ".${EXT}" ""
  !macroend
  !insertmacro AddCap "jpg"
  !insertmacro AddCap "jpeg"
  !insertmacro AddCap "png"
  !insertmacro AddCap "webp"
  !insertmacro AddCap "gif"
  !insertmacro AddCap "bmp"
  !insertmacro AddCap "tif"
  !insertmacro AddCap "tiff"
  !insertmacro AddCap "heic"
  !insertmacro AddCap "heif"
  !insertmacro AddCap "avif"
  !insertmacro AddCap "dng"
  !insertmacro AddCap "mp4"
  !insertmacro AddCap "mov"
  !insertmacro AddCap "mkv"
  !insertmacro AddCap "avi"
  !insertmacro AddCap "webm"
  !insertmacro AddCap "m4v"
  !insertmacro AddCap "3gp"
SectionEnd

Section "Start Menu Shortcut" SecStartMenu
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\Uninstall.exe" "" "$INSTDIR\Uninstall.exe" 0
SectionEnd

Section "Desktop Shortcut" SecDesktop
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
SectionEnd

; Section Descriptions
!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore}      "Installs Lipi Gallery, bundled FFmpeg 9.1 codecs (HEIC/HEIF/AV1/H.265/video), and the Explorer thumbnail handler."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecThumbs}    "Enables real photo/video thumbnails in Windows Explorer for HEIC, HEIF, AVIF, RAW, and any extension opened with Lipi Gallery."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAssoc}     "Adds Lipi Gallery to Windows Open With and Settings -> Default Apps for image and video formats."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartMenu} "Creates a Start Menu shortcut for Lipi Gallery."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop}   "Creates a Desktop shortcut for Lipi Gallery."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

; ============================================================================
; Uninstaller
; ============================================================================

Section "Uninstall"
  nsExec::ExecToStack 'taskkill /F /IM "${APP_EXE}"'
  Sleep 250

  ; Remove Explorer thumbnail registration
  DeleteRegKey HKCU "Software\Classes\CLSID\${THUMB_CLSID}"
  DeleteRegKey HKCU "Software\Classes\Applications\${APP_EXE}"
  !insertmacro UnregisterThumbExt "heic"
  !insertmacro UnregisterThumbExt "heif"
  !insertmacro UnregisterThumbExt "heics"
  !insertmacro UnregisterThumbExt "heifs"
  !insertmacro UnregisterThumbExt "hif"
  !insertmacro UnregisterThumbExt "avif"
  !insertmacro UnregisterThumbExt "avifs"
  !insertmacro UnregisterThumbExt "dng"
  !insertmacro UnregisterThumbExt "raw"
  !insertmacro UnregisterThumbExt "cr2"
  !insertmacro UnregisterThumbExt "cr3"
  !insertmacro UnregisterThumbExt "nef"
  !insertmacro UnregisterThumbExt "arw"
  !insertmacro UnregisterThumbExt "orf"
  !insertmacro UnregisterThumbExt "rw2"
  !insertmacro UnregisterThumbExt "raf"
  !insertmacro UnregisterThumbExt "srw"
  !insertmacro UnregisterThumbExt "pef"
  !insertmacro UnregisterThumbExt "jxl"

  DeleteRegValue HKCU "Software\RegisteredApplications" "Lipi Gallery"
  DeleteRegKey HKCU "Software\Lipi\Lipi Gallery"
  DeleteRegKey HKCU "${UNINST_KEY}"

  ; Remove shortcuts
  Delete "$DESKTOP\${APP_NAME}.lnk"
  RMDir /r "$SMPROGRAMS\${APP_NAME}"

  ; Remove staged thumbnail DLL (use /REBOOTOK in case Explorer currently maps it)
  Delete /REBOOTOK "${APP_DATA_DIR}\${THUMB_DLL}"

  ; Remove app binaries (leaves user's index DB intact in AppData!)
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\${THUMB_DLL}"
  Delete "$INSTDIR\app.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir /r "$INSTDIR\codecs"
  RMDir "$INSTDIR"

  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd
