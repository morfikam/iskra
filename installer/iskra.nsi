; Установщик Qenix. Сборка: makensis -DVERSION=0.9.5 -DFILES=папка_с_программой installer/iskra.nsi
Unicode true
SetCompressor /SOLID lzma
ManifestDPIAware true
; Ставится только для текущего пользователя, поэтому права администратора не нужны.
RequestExecutionLevel user

!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include FileFunc.nsh

Name "Qenix"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Iskra"
InstallDirRegKey HKCU "Software\Iskra" "Folder"
BrandingText "Qenix ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1049 "ProductName" "Qenix"
VIAddVersionKey /LANG=1049 "FileDescription" "Установка Qenix"
VIAddVersionKey /LANG=1049 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "LegalCopyright" "morfikam"

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Iskra"
!define CLIENT "Software\Clients\StartMenuInternet\Iskra"
!define CLASS "Software\Classes\IskraHTML"

!define MUI_ICON "..\assets\qenix.ico"
!define MUI_UNICON "..\assets\qenix.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "Установка Qenix"
!define MUI_WELCOMEPAGE_TEXT "Qenix поставится для твоей учётной записи, права администратора не нужны.$\r$\n$\r$\nЕсли раньше ты запускал Qenix из папки, вкладки, закладки и настройки останутся."
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_COMPONENTSPAGE_TEXT_TOP "Отметь, где нужны ярлыки, и нажми «Далее»."
!define MUI_COMPONENTSPAGE_TEXT_COMPLIST "Что установить:"
!define MUI_DIRECTORYPAGE_TEXT_TOP "Qenix поставится в эту папку. Менять её обычно не нужно."
!define MUI_FINISHPAGE_TITLE "Готово"
!define MUI_FINISHPAGE_TEXT "Qenix установлен. Новые версии он найдёт и поставит сама, когда ты нажмёшь «Обновить»."
!define MUI_FINISHPAGE_RUN "$INSTDIR\iskra.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Запустить Qenix"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Открыть выбор браузера по умолчанию"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION ChooseDefault

!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_HEADER_TEXT "Ярлыки"
!define MUI_PAGE_HEADER_SUBTEXT "Как ты будешь открывать Qenix"
!insertmacro MUI_PAGE_COMPONENTS
!define MUI_PAGE_HEADER_TEXT "Папка"
!define MUI_PAGE_HEADER_SUBTEXT "Куда поставить Qenix"
!insertmacro MUI_PAGE_DIRECTORY
!define MUI_PAGE_HEADER_TEXT "Установка"
!define MUI_PAGE_HEADER_SUBTEXT "Это займёт пару секунд"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"

; Ждёт, пока закроют открытый Qenix: занятый файл Windows не заменит.
!macro WaitClosed un
Function ${un}WaitClosed
  ${If} ${FileExists} "$INSTDIR\iskra.exe"
    again:
    ClearErrors
    FileOpen $0 "$INSTDIR\iskra.exe" a
    ${If} ${Errors}
      IfSilent 0 +3
        SetErrorLevel 2
        Quit
      MessageBox MB_RETRYCANCEL|MB_ICONINFORMATION "Qenix сейчас открыт. Закрой все его окна и нажми «Повтор»." IDRETRY again
      Quit
    ${EndIf}
    FileClose $0
  ${EndIf}
FunctionEnd
!macroend
!insertmacro WaitClosed ""
!insertmacro WaitClosed "un."

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Нужна 64-разрядная Windows 10 или 11." /SD IDOK
    Quit
  ${EndIf}
FunctionEnd

Function ChooseDefault
  ExecShell "open" "ms-settings:defaultapps?registeredAppUser=Iskra"
FunctionEnd

Section "Qenix" SecMain
  SectionIn RO
  Call WaitClosed
  SetOutPath "$INSTDIR"
  File "${FILES}\iskra.exe"
  File "${FILES}\WebView2Loader.dll"
  File "${FILES}\README.md"
  Delete "$INSTDIR\iskra.exe.*.old"
  Delete "$INSTDIR\iskra-bench.exe*"
  Delete "$INSTDIR\WebView2Loader.dll.*.old"
  Delete "$INSTDIR\README.md.*.old"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Iskra" "Folder" "$INSTDIR"

  ; Строка в «Приложениях» Windows
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Qenix"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "morfikam"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\iskra.exe"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "https://github.com/morfikam/iskra"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0

  ; Qenix в списке браузеров. Главным его делает сам пользователь в настройках Windows.
  WriteRegStr HKCU "${CLASS}" "" "Страница Qenix"
  WriteRegStr HKCU "${CLASS}\DefaultIcon" "" "$INSTDIR\iskra.exe,0"
  WriteRegStr HKCU "${CLASS}\shell\open\command" "" '"$INSTDIR\iskra.exe" "%1"'
  WriteRegStr HKCU "${CLIENT}" "" "Qenix"
  WriteRegStr HKCU "${CLIENT}\DefaultIcon" "" "$INSTDIR\iskra.exe,0"
  WriteRegStr HKCU "${CLIENT}\shell\open\command" "" '"$INSTDIR\iskra.exe"'
  WriteRegStr HKCU "${CLIENT}\Capabilities" "ApplicationName" "Qenix"
  WriteRegStr HKCU "${CLIENT}\Capabilities" "ApplicationDescription" "Небольшой браузер на Rust"
  WriteRegStr HKCU "${CLIENT}\Capabilities" "ApplicationIcon" "$INSTDIR\iskra.exe,0"
  WriteRegStr HKCU "${CLIENT}\Capabilities\URLAssociations" "http" "IskraHTML"
  WriteRegStr HKCU "${CLIENT}\Capabilities\URLAssociations" "https" "IskraHTML"
  WriteRegStr HKCU "${CLIENT}\Capabilities\FileAssociations" ".html" "IskraHTML"
  WriteRegStr HKCU "${CLIENT}\Capabilities\FileAssociations" ".htm" "IskraHTML"
  WriteRegStr HKCU "Software\RegisteredApplications" "Iskra" "${CLIENT}\Capabilities"
  ${RefreshShellIcons}

  ; Движок страниц. В Windows 11 он есть всегда.
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${EndIf}
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    MessageBox MB_YESNO|MB_ICONQUESTION "Qenix нужен движок Microsoft WebView2, а в этой Windows его нет. Скачать его с сайта Microsoft?" /SD IDNO IDNO skip
    ExecShell "open" "https://go.microsoft.com/fwlink/p/?LinkId=2124703"
    skip:
  ${EndIf}
SectionEnd

Section "Ярлык на рабочем столе"
  ; Ярлык с прежним названием
  Delete "$DESKTOP\Искра.lnk"
  CreateShortcut "$DESKTOP\Qenix.lnk" "$INSTDIR\iskra.exe"
SectionEnd

Section "Ярлык в меню «Пуск»"
  Delete "$SMPROGRAMS\Искра.lnk"
  CreateShortcut "$SMPROGRAMS\Qenix.lnk" "$INSTDIR\iskra.exe"
SectionEnd

Section "Uninstall"
  Call un.WaitClosed
  Delete "$INSTDIR\iskra.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\iskra-bench.exe"
  Delete "$INSTDIR\iskra-bench.txt"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\iskra.exe.*.old"
  Delete "$INSTDIR\iskra-bench.exe.*.old"
  Delete "$INSTDIR\WebView2Loader.dll.*.old"
  Delete "$INSTDIR\README.md.*.old"
  Delete "$INSTDIR\uninstall.exe"
  ; Папку убираем, только если в ней не осталось ничего чужого.
  SetOutPath "$TEMP"
  RMDir "$INSTDIR"
  Delete "$DESKTOP\Qenix.lnk"
  Delete "$DESKTOP\Искра.lnk"
  Delete "$SMPROGRAMS\Искра.lnk"
  Delete "$SMPROGRAMS\Qenix.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "${CLIENT}"
  DeleteRegKey HKCU "${CLASS}"
  DeleteRegValue HKCU "Software\RegisteredApplications" "Iskra"
  DeleteRegKey HKCU "Software\Iskra"
  ${un.RefreshShellIcons}
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Стереть и данные Qenix: вкладки, закладки, историю, пароли и профили? Вернуть их будет нельзя." /SD IDNO IDNO keep
  RMDir /r "$LOCALAPPDATA\Iskra"
  keep:
SectionEnd
