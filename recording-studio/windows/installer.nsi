; The installation file for Windows. windows/bundle.py makes it, and gives VERSION, SIZE, STRIPE, FOLDER and OUTPUT.
;
; It is for whoever is signed in, so it needs no administrator. It has no signature that Windows knows, because there is no
; paid certificate, so Windows asks once: More info, Run anyway.

Unicode true
ManifestDPIAware true
ManifestSupportedOS Win10
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 64 ; the two programs are almost the same, and so the second one takes no room

!include LogicLib.nsh
!include MUI2.nsh
!include WinVer.nsh
!include x64.nsh

!define NAME "GeekNet Recording"
!define REMOVAL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"

Name "${NAME}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
BrandingText " "
InstallButtonText "$(install)"
UninstallButtonText "$(remove)"
ShowInstDetails nevershow
ShowUninstDetails nevershow

VIProductVersion "${VERSION}.0"
VIAddVersionKey "CompanyName" "GeekNet"
VIAddVersionKey "FileDescription" "${NAME}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "GeekNet"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "ProductVersion" "${VERSION}"

Var before ; the version that is there already
Var text

!define MUI_ICON "icon.ico"
!define MUI_UNICON "icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${FOLDER}\stripe.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "${FOLDER}\stripe.bmp"

; The window of the studio speaks this language too, so an update asks again: it is the place to change it.
!define MUI_LANGDLL_REGISTRY_ROOT HKCU
!define MUI_LANGDLL_REGISTRY_KEY "Software\${NAME}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "Language"
!define MUI_LANGDLL_WINDOWTITLE "${NAME}"
!define MUI_LANGDLL_INFO "Language / שפה / اللغة"
!define MUI_LANGDLL_ALLLANGUAGES
!define MUI_LANGDLL_ALWAYSSHOW

!define MUI_WELCOMEPAGE_TITLE "$(title)"
!define MUI_WELCOMEPAGE_TEXT "$text"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW welcome
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_HEADER_TEXT "$(works)"
!define MUI_PAGE_HEADER_SUBTEXT "$(soon)"
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "$(done)"
!define MUI_FINISHPAGE_TEXT "$(where)"
!define MUI_FINISHPAGE_BUTTON "$(finish)"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${NAME}.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(open)"
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(desktop)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION desktop
!define MUI_PAGE_CUSTOMFUNCTION_SHOW finish
!insertmacro MUI_PAGE_FINISH

!define MUI_WELCOMEPAGE_TITLE "$(remove_title)"
!define MUI_WELCOMEPAGE_TEXT "$(remove_text)"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.picture
!insertmacro MUI_UNPAGE_WELCOME
!define MUI_PAGE_HEADER_TEXT "$(remove_works)"
!define MUI_PAGE_HEADER_SUBTEXT "$(soon)"
!insertmacro MUI_UNPAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "$(remove_done)"
!define MUI_FINISHPAGE_TEXT "$(remove_where)"
!define MUI_FINISHPAGE_BUTTON "$(finish)"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.picture
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "English" ; for whoever has none of the three
!insertmacro MUI_LANGUAGE "Hebrew"
!insertmacro MUI_LANGUAGE "Arabic"
; As in the other windows of Windows 10 and 11. It has the letters of all three, so no line is higher than its place.
SetFont /LANG=${LANG_ENGLISH} "Segoe UI" 9
SetFont /LANG=${LANG_HEBREW} "Segoe UI" 9
SetFont /LANG=${LANG_ARABIC} "Segoe UI" 9

!macro said name english hebrew arabic
    LangString ${name} ${LANG_ENGLISH} "${english}"
    LangString ${name} ${LANG_HEBREW} "${hebrew}"
    LangString ${name} ${LANG_ARABIC} "${arabic}"
!macroend
!define NL "$\r$\n$\r$\n"

!insertmacro said title "Install the recording studio" "התקנת אולפן ההקלטות" "تثبيت استوديو التسجيل"
!insertmacro said new "${NAME} is installed for the current user of this computer. It needs neither an administrator nor the internet.${NL}You work in the studio in a browser. The projects and recordings are kept on this computer, in the folder ${NAME} of your user." \
    "התוכנה GeekNet Recording תותקן למשתמש הנוכחי במחשב הזה. לא צריך הרשאת מנהל, ולא צריך אינטרנט.${NL}עובדים באולפן בדפדפן. הפרויקטים וההקלטות נשמרים במחשב הזה, בתיקייה GeekNet Recording שבתיקיית המשתמש." \
    "يُثبَّت برنامج GeekNet Recording للمستخدم الحالي لهذا الحاسوب. لا يلزم إذن مدير ولا إنترنت.${NL}تعملون في الاستوديو في المتصفح. تُحفظ المشاريع والتسجيلات على هذا الحاسوب، في المجلد GeekNet Recording داخل مجلد المستخدم."
!insertmacro said again "Version $before is on this computer. Version ${VERSION} takes its place. The projects, recordings and users stay.${NL}If the studio is running, it is stopped." \
    "במחשב הזה מותקנת גרסה $before, ובמקומה תותקן גרסה ${VERSION}. הפרויקטים, ההקלטות והמשתמשים נשארים.${NL}אם האולפן פועל עכשיו, הוא נעצר." \
    "الإصدار $before مثبَّت على هذا الحاسوب، ويحل محله الإصدار ${VERSION}. تبقى المشاريع والتسجيلات والمستخدمون.${NL}إذا كان الاستوديو يعمل الآن فسيتوقف."
!insertmacro said install "Install" "התקנה" "تثبيت"
!insertmacro said works "Installing the recording studio" "מתקינים את אולפן ההקלטות" "جارٍ تثبيت استوديو التسجيل"
!insertmacro said soon "It takes a few seconds." "זה לוקח כמה שניות." "يستغرق ذلك بضع ثوانٍ."
!insertmacro said done "The studio is installed" "האולפן מותקן" "الاستوديو مثبَّت"
!insertmacro said where "It is in the Start menu, under the name ${NAME}." "פותחים אותו מתפריט התחל, בשם GeekNet Recording." "يُفتح من قائمة ابدأ، واسمه GeekNet Recording."
!insertmacro said open "Open the studio now" "לפתוח את האולפן עכשיו" "فتح الاستوديو الآن"
!insertmacro said desktop "Add an icon to the desktop" "להוסיף סמל לשולחן העבודה" "إضافة أيقونة إلى سطح المكتب"
!insertmacro said finish "Finish" "סיום" "إنهاء"
!insertmacro said remove_title "Remove the recording studio" "הסרת אולפן ההקלטות" "إزالة استوديو التسجيل"
!insertmacro said remove_text "The program is removed from this computer.${NL}The projects and recordings stay in the folder ${NAME} of your user. When the studio is installed again, it finds them there." \
    "התוכנה תוסר מהמחשב הזה.${NL}הפרויקטים וההקלטות נשארים בתיקייה GeekNet Recording שבתיקיית המשתמש. אם מתקינים את האולפן שוב, הוא מוצא אותם שם." \
    "يُزال البرنامج من هذا الحاسوب.${NL}تبقى المشاريع والتسجيلات في المجلد GeekNet Recording داخل مجلد المستخدم. إذا ثُبِّت الاستوديو ثانية فسيجدها هناك."
!insertmacro said remove "Remove" "הסרה" "إزالة"
!insertmacro said remove_works "Removing the recording studio" "מסירים את אולפן ההקלטות" "جارٍ إزالة استوديو التسجيل"
!insertmacro said remove_done "The studio is removed" "האולפן הוסר" "أُزيل الاستوديو"
!insertmacro said remove_where "The projects and recordings are here:${NL}$PROFILE\${NAME}" "הפרויקטים וההקלטות נמצאים כאן:${NL}$PROFILE\${NAME}" "المشاريع والتسجيلات هنا:${NL}$PROFILE\${NAME}"
!insertmacro said runs "The studio goes on running, so nothing was changed. Stop it, and then try again." "האולפן ממשיך לפעול, ולכן לא השתנה דבר. עוצרים אותו ומנסים שוב." "الاستوديو مستمر في العمل، لذلك لم يتغير شيء. أوقفوه ثم حاولوا ثانية."
!insertmacro said needs "${NAME} needs Windows 10 or 11, with 64 bits." "התוכנה GeekNet Recording צריכה Windows 10 או 11, של 64 ביט." "يحتاج GeekNet Recording إلى Windows 10 أو 11 بنظام 64 بت."


; What the installer and the removal have in common.
!macro both un
    ; The program's own picture in the middle of the stripe, as sharp as this screen can show it. How wide the stripe is
    ; depends on the letters: 109 of the units in which a window is measured.
    Function ${un}picture
        System::Call 'user32::GetDpiForWindow(p $HWNDPARENT) i .r1'
        System::Call '*(i 0, i 0, i 109, i 0) p .r5'
        System::Call 'user32::MapDialogRect(p $HWNDPARENT, p r5)'
        System::Call '*$5(i, i, i .r2, i)'
        System::Free $5
        IntOp $2 $2 - $1
        IntOp $2 $2 / 2
        nsDialogs::CreateControl STATIC ${__NSD_Icon_STYLE} ${__NSD_Icon_EXSTYLE} $2 $2 $1 $1 ""
        Pop $3
        System::Call 'kernel32::GetModuleHandle(p 0) p .r4'
        System::Call 'comctl32::LoadIconWithScaleDown(p r4, p 103, i r1, i r1, *p .r5)'
        SendMessage $3 ${STM_SETICON} $5 0
        SetCtlColors $3 "" "${STRIPE}"
        System::Call 'user32::SetWindowPos(p r3, p 0, i 0, i 0, i 0, i 0, i 0x13)' ; before the stripe
    FunctionEnd

    ; Whoever records may go on with it, and then nothing is changed.
    Function ${un}leave
        ${DoWhile} ${FileExists} "$INSTDIR\geeknet-recording.exe"
            nsExec::Exec '"$INSTDIR\geeknet-recording.exe" quit'
            Pop $0
            ${If} $0 == 0
                ${ExitDo}
            ${EndIf}
            MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(runs)" /SD IDCANCEL IDRETRY +3
            SetErrorLevel 2
            Quit
        ${Loop}
    FunctionEnd
!macroend
!insertmacro both ""
!insertmacro both "un."

Function .onInit
    ${IfNot} ${AtLeastWin10}
    ${OrIfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "$(needs)" /SD IDOK
        SetErrorLevel 2
        Quit
    ${EndIf}
    !insertmacro MUI_LANGDLL_DISPLAY
    ReadRegStr $before HKCU "${REMOVAL}" "DisplayVersion"
    ReadRegStr $0 HKCU "${REMOVAL}" "InstallLocation"
    ${If} $0 != ""
        StrCpy $INSTDIR $0
    ${EndIf}
FunctionEnd

Function un.onInit
    !insertmacro MUI_UNGETLANGUAGE
FunctionEnd

Function welcome
    Call picture
    ${If} $before == ""
        StrCpy $text "$(new)"
    ${Else}
        StrCpy $text "$(again)"
    ${EndIf}
    SendMessage $mui.WelcomePage.Text ${WM_SETTEXT} 0 "STR:$text"
    GetDlgItem $0 $HWNDPARENT 1
    SendMessage $0 ${WM_SETTEXT} 0 "STR:$(install)"
FunctionEnd

Function finish
    Call picture
    ; Whoever took the icon away before does not get it again.
    ${If} $before != ""
    ${AndIfNot} ${FileExists} "$DESKTOP\${NAME}.lnk"
        ${NSD_Uncheck} $mui.FinishPage.ShowReadme
    ${EndIf}
FunctionEnd

Function desktop
    CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${NAME}.exe"
FunctionEnd

Section
    Call leave
    SetOutPath "$INSTDIR"
    File "${FOLDER}\${NAME}.exe"
    File "${FOLDER}\geeknet-recording.exe"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${NAME}.exe"
    WriteRegStr HKCU "${REMOVAL}" "DisplayName" "${NAME}"
    WriteRegStr HKCU "${REMOVAL}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${REMOVAL}" "DisplayIcon" "$INSTDIR\${NAME}.exe"
    WriteRegStr HKCU "${REMOVAL}" "Publisher" "GeekNet"
    WriteRegStr HKCU "${REMOVAL}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${REMOVAL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${REMOVAL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${REMOVAL}" "EstimatedSize" ${SIZE}
    WriteRegDWORD HKCU "${REMOVAL}" "NoModify" 1
    WriteRegDWORD HKCU "${REMOVAL}" "NoRepair" 1
SectionEnd

; The projects and the settings stay.
Section "Uninstall"
    Call un.leave
    Delete "$INSTDIR\${NAME}.exe"
    Delete "$INSTDIR\geeknet-recording.exe"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    Delete "$SMPROGRAMS\${NAME}.lnk"
    Delete "$DESKTOP\${NAME}.lnk"
    DeleteRegKey HKCU "${REMOVAL}"
    DeleteRegKey HKCU "Software\${NAME}"
SectionEnd
