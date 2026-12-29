; AUTEVICO Mediaverse Podcasts - Windows setup (NSIS).
;
; This is Tauri's own installer template (tauri-bundler of @tauri-apps/cli 2.13.1) with a few changes, all marked "AUTEVICO". When
; @tauri-apps/cli is updated, compare this file with the template of the new version and carry the changes over. The changes:
;
;   1. Language: the setup opens with a language dialog, preselected with the language of Windows - or English if the setup has no
;      translation for it (AUTEVICO_LANGUAGE_OF_WINDOWS below). The dialog is shown on every run (a language chosen
;      before is preselected); updates (passive mode) keep the language without asking.
;   2. Installation for all users of the computer, the preselected choice of the page "Installation type". The setup runs without
;      administrator rights; when "all users" is chosen without them, it starts itself again with them - Windows then asks for a
;      confirmation, or for the password of an administrator if the user is none (AutevicoLeaveInstallMode). The restarted setup skips
;      the pages already seen (/ELEVATED) and keeps the language (/LANGID=). Afterwards the first setup removes an older installation
;      for this user only (AutevicoRemoveUserInstall), so that there is no second copy. Updates keep the type of the installation they
;      update; an update of an installation for all users asks for administrator rights as well. So does the uninstaller.
;   3. The option "Create desktop shortcut" on the last page is no longer checked, and passive or silent installs no longer create a
;      desktop shortcut (an update still adjusts an existing one).
;
; The texts of the changes are in this file (after the language files, "own texts"), the installer texts Tauri ships none for (Danish,
; Irish, Czech, Slovak, Welsh) in lang/ (both generated for the 15 languages of the program).

Target {{installer_target}}
Unicode {{unicode}}
ManifestDPIAware true
; Add in `dpiAwareness` `PerMonitorV2` to manifest for Windows 10 1607+ (note this should not affect lower versions since they should be able to ignore this and pick up `dpiAware` `true` set by `ManifestDPIAware true`)
; Currently undocumented on NSIS's website but is in the Docs folder of source tree, see
; https://github.com/kichik/nsis/blob/5fc0b87b819a9eec006df4967d08e522ddd651c9/Docs/src/attributes.but#L286-L300
; https://github.com/tauri-apps/tauri/pull/10106
ManifestDPIAwareness PerMonitorV2

!if "{{compression}}" == "none"
  SetCompress off
!else
  ; Set the compression algorithm. We default to LZMA.
  SetCompressor /SOLID "{{compression}}"
!endif

; Keep above !include to stay ahead of any plugin command
; see https://github.com/tauri-apps/tauri/pull/15422#discussion_r3289239624
{{#if signed_plugins_path}}
!addplugindir "{{signed_plugins_path}}"
{{else}}
{{#each additional_plugins_paths}}
!addplugindir "{{this}}"
{{/each}}
{{/if}}

!include MUI2.nsh
!include FileFunc.nsh
!include x64.nsh
!include WordFunc.nsh
!include "FileAssociation.nsh"
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"
!include "Win\RestartManager.nsh"
!include "StrFunc.nsh"
${StrCase}
${StrLoc}

; The tauri directory, i.e. the one holding `tauri.conf.json`. Defined here
; rather than with the other defines below because the installer hooks are
; included on the next line and a hook can only use what is already defined,
; and pointing at a file kept next to the config is what a hook needs it for:
;   !define MUI_UNICON "${TAURIDIR}\nsis\uninstall.ico"
{{#if tauri_dir}}
!define TAURIDIR "{{tauri_dir}}"
{{/if}}

{{#if installer_hooks}}
!include "{{installer_hooks}}"
{{/if}}

!define MANUFACTURER "{{manufacturer}}"
!define PRODUCTNAME "{{product_name}}"
!define VERSION "{{version}}"
!define VERSIONWITHBUILD "{{version_with_build}}"
!define HOMEPAGE "{{homepage}}"
!define INSTALLMODE "{{install_mode}}"
!define LICENSE "{{license}}"
!define INSTALLERICON "{{installer_icon}}"
!define SIDEBARIMAGE "{{sidebar_image}}"
!define HEADERIMAGE "{{header_image}}"
!define UNINSTALLERICON "{{uninstaller_icon}}"
!define UNINSTALLERHEADERIMAGE "{{uninstaller_header_image}}"
!define MAINBINARYNAME "{{main_binary_name}}"
!define MAINBINARYSRCPATH "{{main_binary_path}}"
!define BUNDLEID "{{bundle_id}}"
!define COPYRIGHT "{{copyright}}"
!define OUTFILE "{{out_file}}"
!define ARCH "{{arch}}"
!define ALLOWDOWNGRADES "{{allow_downgrades}}"
!define DISPLAYLANGUAGESELECTOR "{{display_language_selector}}"
!define INSTALLWEBVIEW2MODE "{{install_webview2_mode}}"
!define WEBVIEW2INSTALLERARGS "{{webview2_installer_args}}"
!define WEBVIEW2BOOTSTRAPPERPATH "{{webview2_bootstrapper_path}}"
!define WEBVIEW2INSTALLERPATH "{{webview2_installer_path}}"
!define MINIMUMWEBVIEW2VERSION "{{minimum_webview2_version}}"
!define WINDOWSUNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall"
!define UNINSTKEY "${WINDOWSUNINSTKEY}\${PRODUCTNAME}"
!define MANUKEY "Software\${MANUFACTURER}"
!define MANUPRODUCTKEY "${MANUKEY}\${PRODUCTNAME}"
!define UNINSTALLERSIGNCOMMAND "{{uninstaller_sign_cmd}}"
!define ESTIMATEDSIZE "{{estimated_size}}"
!define STARTMENUFOLDER "{{start_menu_folder}}"

# additional plugins
;
; Keep above the includes below, they use plugin commands
!addplugindir "${ADDITIONALPLUGINSPATH}"

; Command line arguments without the executable path
Var InstallerArgs

; Command line flags, set to 1 when the flag was passed to the installer
Var PassiveMode    ; /P
Var UpdateMode     ; /UPDATE
Var NoShortcutMode ; /NS

; Start menu folder picked in the start menu page,
; also used by the uninstaller to find the shortcut to delete
Var AppStartMenuFolder

; Uninstall registry key of a previous WiX installation,
; empty when we are not migrating away from WiX
Var WixUninstallKey

; Install directory of a previous installation, read from the registry
Var PreviousInstallDir

; Main binary name of a previous installation, read from the registry.
; We used to use the product name as main binary name,
; so this is not necessarily `${MAINBINARYNAME}.exe`
Var OldMainBinaryName

; Install directory passed with `/D=`, empty if there is none.
; Kept because `MULTIUSER_INIT` overwrites $INSTDIR when install mode is `both`
Var CmdLineInstallDir

; Version of a previous installation, empty if there is none
Var ExistingVersion

; How ${VERSION} compares to the version of a previous installation,
; 0 if equal, 1 if we are upgrading and -1 if we are downgrading
Var VersionCompareResult

; Macros and variables only, with no instructions and no dependency on installer
; state, so that they stay safe to include from anywhere in a template
!include "console.nsh"
!include "context.nsh"
!include "dpi.nsh"
!include "process.nsh"
!include "shell.nsh"

; Functions built on top of the macros above
!include "shortcuts.nsh"

Name "${PRODUCTNAME}"
BrandingText "${COPYRIGHT}"
OutFile "${OUTFILE}"

; We don't actually use this value as default install path,
; it's just for nsis to append the product name folder in the directory selector
; https://nsis.sourceforge.io/Reference/InstallDir
!define PLACEHOLDER_INSTALL_DIR "placeholder\${PRODUCTNAME}"
InstallDir "${PLACEHOLDER_INSTALL_DIR}"

VIProductVersion "${VERSIONWITHBUILD}"
VIAddVersionKey "ProductName" "${PRODUCTNAME}"
VIAddVersionKey "FileDescription" "${PRODUCTNAME}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

; Uninstaller signing command
!if "${UNINSTALLERSIGNCOMMAND}" != ""
  !uninstfinalize '${UNINSTALLERSIGNCOMMAND}'
!endif

; Handle install mode, `perUser`, `perMachine` or `both`
!if "${INSTALLMODE}" == "perMachine"
  RequestExecutionLevel admin
!endif

!if "${INSTALLMODE}" == "currentUser"
  RequestExecutionLevel user
!endif

!if "${INSTALLMODE}" == "both"
  !define MULTIUSER_MUI
  !define MULTIUSER_INSTALLMODE_INSTDIR "${PRODUCTNAME}"
  !define MULTIUSER_INSTALLMODE_COMMANDLINE
  !if "${ARCH}" == "x64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !else if "${ARCH}" == "arm64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !endif
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_KEY "${UNINSTKEY}"
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_VALUENAME "CurrentUser"
  !define MULTIUSER_INSTALLMODEPAGE_SHOWUSERNAME
  !define MULTIUSER_INSTALLMODE_FUNCTION SetMultiUserInstallLocation
  !define MULTIUSER_EXECUTIONLEVEL Highest
  !include MultiUser.nsh
  ; AUTEVICO: MultiUser.nsh asks Windows for the highest rights the user has (an administrator would confirm them before the language
  ; dialog, a standard user could never install for all users). The setup starts without them instead and asks for them only when
  ; they are needed (see AutevicoLeaveInstallMode); the last RequestExecutionLevel counts.
  RequestExecutionLevel user
!endif

; AUTEVICO: 1 = this setup was started again with administrator rights (/ELEVATED, see AutevicoLeaveInstallMode)
Var AutevicoElevated
; AUTEVICO: 1 = install for all users (the preselected choice of the page "Installation type")
Var AutevicoWantAllUsers
; AUTEVICO: uninstaller of an installation for this user only, found at the start ("" = none)
Var AutevicoUserInstall
; AUTEVICO: the two choices of the page "Installation type"
Var AutevicoModeAll
Var AutevicoModeMe

; Installer icon, unless an installer hook already defined one
!if "${INSTALLERICON}" != ""
  !ifndef MUI_ICON
    !define MUI_ICON "${INSTALLERICON}"
  !endif
!endif

; Installer sidebar image
!if "${SIDEBARIMAGE}" != ""
  !define MUI_WELCOMEFINISHPAGE_BITMAP "${SIDEBARIMAGE}"
!endif

; Enable header images for installer and uninstaller pages when either image is configured.
!if "${HEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE
!else if "${UNINSTALLERHEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE
!endif

; Installer header image
!if "${HEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE_BITMAP "${HEADERIMAGE}"
!endif

; Uninstaller header image
!if "${UNINSTALLERHEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE_UNBITMAP "${UNINSTALLERHEADERIMAGE}"
!endif

; Uninstaller icon, unless an installer hook already defined one
!if "${UNINSTALLERICON}" != ""
  !ifndef MUI_UNICON
    !define MUI_UNICON "${UNINSTALLERICON}"
  !endif
!endif

; Define registry key to store installer language
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "${MANUPRODUCTKEY}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "Installer Language"
; AUTEVICO: show the language dialog on every run (with the language chosen before preselected), offer every language (not only those
; of the code page of Windows) and title it in the language it opens with (set in $R8/$R9 by AUTEVICO_LANGDLL_TEXTS)
!define MUI_LANGDLL_ALWAYSSHOW
!define MUI_LANGDLL_ALLLANGUAGES
!define MUI_LANGDLL_WINDOWTITLE "$R8"
!define MUI_LANGDLL_INFO "$R9"

; Installer pages, must be ordered as they appear
; 1. Welcome Page
; AUTEVICO: also skipped in the setup started again with administrator rights (the user has seen it already)
!define MUI_PAGE_CUSTOMFUNCTION_PRE AutevicoSkipIfPassiveOrElevated
!insertmacro MUI_PAGE_WELCOME

; 2. License Page (if defined)
!if "${LICENSE}" != ""
  !define MUI_PAGE_CUSTOMFUNCTION_PRE AutevicoSkipIfPassiveOrElevated
  !insertmacro MUI_PAGE_LICENSE "${LICENSE}"
!endif

; 3. Install mode (if it is set to `both`)
!if "${INSTALLMODE}" == "both"
  ; AUTEVICO: own page instead of MULTIUSER_PAGE_INSTALLMODE, which MultiUser.nsh skips for users without administrator rights - they
  ; could then only install for themselves. See AutevicoPageInstallMode.
  Page custom AutevicoPageInstallMode AutevicoLeaveInstallMode
!endif

; 4. Custom page to ask user if he wants to reinstall/uninstall
;    only if a previous installation was detected
!include "pages\reinstall.nsh"
Page custom PageReinstall PageLeaveReinstall

; 5. Choose install directory page
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_DIRECTORY

; 6. Start menu shortcut page
!if "${STARTMENUFOLDER}" != ""
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  !define MUI_STARTMENUPAGE_DEFAULTFOLDER "${STARTMENUFOLDER}"
!else
  !define MUI_PAGE_CUSTOMFUNCTION_PRE Skip
!endif
!insertmacro MUI_PAGE_STARTMENU Application $AppStartMenuFolder

; 7. Installation page
!insertmacro MUI_PAGE_INSTFILES

; 8. Finish page
;
; Don't auto jump to finish page after installation page,
; because the installation page has useful info that can be used debug any issues with the installer.
!define MUI_FINISHPAGE_NOAUTOCLOSE
; Use show readme button in the finish page as a button create a desktop shortcut
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(createDesktop)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateOrUpdateDesktopShortcut
; AUTEVICO: not checked - a desktop shortcut only if the user asks for it
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
; Show run app after installation.
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunMainBinary
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
; Allow hooks to `!undef` or redefine the finish page defines above
!ifmacrodef NSIS_HOOK_PREFINISHPAGE
  !insertmacro NSIS_HOOK_PREFINISHPAGE
!endif
!insertmacro MUI_PAGE_FINISH

Function RunMainBinary
  nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
FunctionEnd

; Uninstaller Pages
; 1. Confirm uninstall page
!include "pages\uninstall-confirm.nsh"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ConfirmShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ConfirmLeave
!define MUI_PAGE_CUSTOMFUNCTION_PRE un.SkipIfPassive
!insertmacro MUI_UNPAGE_CONFIRM

; 2. Uninstalling Page
!insertmacro MUI_UNPAGE_INSTFILES

;Languages
; PageReinstall reads the misspelled `choowHowToInstall` as a fallback, and makensis warns
; about a language string that is read but never set, so default it to an empty string for
; every language. This runs before the language files are included, so a custom language
; file that only defines the old spelling overrides the default and the fallback shows its
; text. `0` as the language id means the language inserted right above.
; TODO: remove the `choowHowToInstall` fallback in a future major version
{{#each languages}}
!insertmacro MUI_LANGUAGE "{{this}}"
LangString choowHowToInstall 0 ""
{{/each}}
!insertmacro MUI_RESERVEFILE_LANGDLL
{{#each language_files}}
  !include "{{this}}"
{{/each}}
; ---------------------------------------------------------------------------------------------------------------------------------
; AUTEVICO: own texts (page "Installation type", messages about administrator rights, language dialog) in the 15 languages of the
; program - generated. They stand here and are not included from a file of their own, because the makensis of the Windows build did
; not find such a file next to the template. After the language files, as the LANG_ constants only exist from then on.

; The page "Installation type" and the messages about administrator rights

; English
LangString autevicoModeTitle ${LANG_ENGLISH} "Installation type"
LangString autevicoModeSubtitle ${LANG_ENGLISH} "Choose who can use ${PRODUCTNAME} on this computer."
LangString autevicoModeAll ${LANG_ENGLISH} "For all users of this computer (recommended)"
LangString autevicoModeMe ${LANG_ENGLISH} "Only for me"
LangString autevicoModeAdmin ${LANG_ENGLISH} "Installing for all users requires administrator rights. After you click Next, Windows asks for a confirmation or for the password of an administrator."
LangString autevicoElevateFailed ${LANG_ENGLISH} "Without administrator rights, ${PRODUCTNAME} cannot be installed for all users. Try again or choose “Only for me”."
LangString autevicoUpdateNeedsAdmin ${LANG_ENGLISH} "${PRODUCTNAME} is installed for all users. Administrator rights are needed for the update."
LangString autevicoUninstallNeedsAdmin ${LANG_ENGLISH} "${PRODUCTNAME} is installed for all users. Administrator rights are needed to uninstall it."

; German
LangString autevicoModeTitle ${LANG_GERMAN} "Installationsart"
LangString autevicoModeSubtitle ${LANG_GERMAN} "Wählen Sie, wer ${PRODUCTNAME} auf diesem Computer verwenden kann."
LangString autevicoModeAll ${LANG_GERMAN} "Für alle Benutzer dieses Computers (empfohlen)"
LangString autevicoModeMe ${LANG_GERMAN} "Nur für mich"
LangString autevicoModeAdmin ${LANG_GERMAN} "Für die Installation für alle Benutzer sind Administratorrechte nötig. Nach „Weiter“ fragt Windows nach einer Bestätigung oder nach dem Kennwort eines Administrators."
LangString autevicoElevateFailed ${LANG_GERMAN} "Ohne Administratorrechte kann ${PRODUCTNAME} nicht für alle Benutzer installiert werden. Versuchen Sie es erneut oder wählen Sie „Nur für mich“."
LangString autevicoUpdateNeedsAdmin ${LANG_GERMAN} "${PRODUCTNAME} ist für alle Benutzer installiert. Für das Update sind Administratorrechte nötig."
LangString autevicoUninstallNeedsAdmin ${LANG_GERMAN} "${PRODUCTNAME} ist für alle Benutzer installiert. Zum Deinstallieren sind Administratorrechte nötig."

; Danish
LangString autevicoModeTitle ${LANG_DANISH} "Installationstype"
LangString autevicoModeSubtitle ${LANG_DANISH} "Vælg, hvem der kan bruge ${PRODUCTNAME} på denne computer."
LangString autevicoModeAll ${LANG_DANISH} "For alle brugere af denne computer (anbefales)"
LangString autevicoModeMe ${LANG_DANISH} "Kun for mig"
LangString autevicoModeAdmin ${LANG_DANISH} "Installation for alle brugere kræver administratorrettigheder. Når du klikker på Næste, beder Windows om en bekræftelse eller om en administrators adgangskode."
LangString autevicoElevateFailed ${LANG_DANISH} "Uden administratorrettigheder kan ${PRODUCTNAME} ikke installeres for alle brugere. Prøv igen, eller vælg »Kun for mig«."
LangString autevicoUpdateNeedsAdmin ${LANG_DANISH} "${PRODUCTNAME} er installeret for alle brugere. Opdateringen kræver administratorrettigheder."
LangString autevicoUninstallNeedsAdmin ${LANG_DANISH} "${PRODUCTNAME} er installeret for alle brugere. Afinstallation kræver administratorrettigheder."

; French
LangString autevicoModeTitle ${LANG_FRENCH} "Type d'installation"
LangString autevicoModeSubtitle ${LANG_FRENCH} "Choisissez qui peut utiliser ${PRODUCTNAME} sur cet ordinateur."
LangString autevicoModeAll ${LANG_FRENCH} "Pour tous les utilisateurs de cet ordinateur (recommandé)"
LangString autevicoModeMe ${LANG_FRENCH} "Uniquement pour moi"
LangString autevicoModeAdmin ${LANG_FRENCH} "L'installation pour tous les utilisateurs nécessite des droits d'administrateur. Après avoir cliqué sur Suivant, Windows demande une confirmation ou le mot de passe d'un administrateur."
LangString autevicoElevateFailed ${LANG_FRENCH} "Sans droits d'administrateur, ${PRODUCTNAME} ne peut pas être installé pour tous les utilisateurs. Réessayez ou choisissez « Uniquement pour moi »."
LangString autevicoUpdateNeedsAdmin ${LANG_FRENCH} "${PRODUCTNAME} est installé pour tous les utilisateurs. La mise à jour nécessite des droits d'administrateur."
LangString autevicoUninstallNeedsAdmin ${LANG_FRENCH} "${PRODUCTNAME} est installé pour tous les utilisateurs. La désinstallation nécessite des droits d'administrateur."

; Irish
LangString autevicoModeTitle ${LANG_IRISH} "Cineál suiteála"
LangString autevicoModeSubtitle ${LANG_IRISH} "Roghnaigh cé a fhéadfaidh ${PRODUCTNAME} a úsáid ar an ríomhaire seo."
LangString autevicoModeAll ${LANG_IRISH} "Do gach úsáideoir ar an ríomhaire seo (molta)"
LangString autevicoModeMe ${LANG_IRISH} "Domsa amháin"
LangString autevicoModeAdmin ${LANG_IRISH} "Teastaíonn cearta riarthóra chun suiteáil do gach úsáideoir. Tar éis duit Ar Aghaidh a chliceáil, iarrfaidh Windows deimhniú nó pasfhocal riarthóra."
LangString autevicoElevateFailed ${LANG_IRISH} "Gan cearta riarthóra, ní féidir ${PRODUCTNAME} a shuiteáil do gach úsáideoir. Bain triail eile as nó roghnaigh “Domsa amháin”."
LangString autevicoUpdateNeedsAdmin ${LANG_IRISH} "Tá ${PRODUCTNAME} suiteáilte do gach úsáideoir. Teastaíonn cearta riarthóra don nuashonrú."
LangString autevicoUninstallNeedsAdmin ${LANG_IRISH} "Tá ${PRODUCTNAME} suiteáilte do gach úsáideoir. Teastaíonn cearta riarthóra chun é a dhíshuiteáil."

; Italian
LangString autevicoModeTitle ${LANG_ITALIAN} "Tipo di installazione"
LangString autevicoModeSubtitle ${LANG_ITALIAN} "Scegli chi può usare ${PRODUCTNAME} su questo computer."
LangString autevicoModeAll ${LANG_ITALIAN} "Per tutti gli utenti di questo computer (consigliato)"
LangString autevicoModeMe ${LANG_ITALIAN} "Solo per me"
LangString autevicoModeAdmin ${LANG_ITALIAN} "L'installazione per tutti gli utenti richiede i diritti di amministratore. Dopo aver fatto clic su Avanti, Windows chiede una conferma o la password di un amministratore."
LangString autevicoElevateFailed ${LANG_ITALIAN} "Senza diritti di amministratore, ${PRODUCTNAME} non può essere installato per tutti gli utenti. Riprova o scegli «Solo per me»."
LangString autevicoUpdateNeedsAdmin ${LANG_ITALIAN} "${PRODUCTNAME} è installato per tutti gli utenti. L'aggiornamento richiede i diritti di amministratore."
LangString autevicoUninstallNeedsAdmin ${LANG_ITALIAN} "${PRODUCTNAME} è installato per tutti gli utenti. La disinstallazione richiede i diritti di amministratore."

; Dutch
LangString autevicoModeTitle ${LANG_DUTCH} "Installatietype"
LangString autevicoModeSubtitle ${LANG_DUTCH} "Kies wie ${PRODUCTNAME} op deze computer kan gebruiken."
LangString autevicoModeAll ${LANG_DUTCH} "Voor alle gebruikers van deze computer (aanbevolen)"
LangString autevicoModeMe ${LANG_DUTCH} "Alleen voor mij"
LangString autevicoModeAdmin ${LANG_DUTCH} "Voor installatie voor alle gebruikers zijn beheerdersrechten nodig. Nadat u op Volgende hebt geklikt, vraagt Windows om een bevestiging of om het wachtwoord van een beheerder."
LangString autevicoElevateFailed ${LANG_DUTCH} "Zonder beheerdersrechten kan ${PRODUCTNAME} niet voor alle gebruikers worden geïnstalleerd. Probeer het opnieuw of kies ‘Alleen voor mij’."
LangString autevicoUpdateNeedsAdmin ${LANG_DUTCH} "${PRODUCTNAME} is voor alle gebruikers geïnstalleerd. Voor de update zijn beheerdersrechten nodig."
LangString autevicoUninstallNeedsAdmin ${LANG_DUTCH} "${PRODUCTNAME} is voor alle gebruikers geïnstalleerd. Voor het verwijderen zijn beheerdersrechten nodig."

; Norwegian
LangString autevicoModeTitle ${LANG_NORWEGIAN} "Installasjonstype"
LangString autevicoModeSubtitle ${LANG_NORWEGIAN} "Velg hvem som kan bruke ${PRODUCTNAME} på denne datamaskinen."
LangString autevicoModeAll ${LANG_NORWEGIAN} "For alle brukere av denne datamaskinen (anbefalt)"
LangString autevicoModeMe ${LANG_NORWEGIAN} "Bare for meg"
LangString autevicoModeAdmin ${LANG_NORWEGIAN} "Installasjon for alle brukere krever administratorrettigheter. Når du klikker på Neste, ber Windows om en bekreftelse eller om passordet til en administrator."
LangString autevicoElevateFailed ${LANG_NORWEGIAN} "Uten administratorrettigheter kan ${PRODUCTNAME} ikke installeres for alle brukere. Prøv igjen, eller velg «Bare for meg»."
LangString autevicoUpdateNeedsAdmin ${LANG_NORWEGIAN} "${PRODUCTNAME} er installert for alle brukere. Oppdateringen krever administratorrettigheter."
LangString autevicoUninstallNeedsAdmin ${LANG_NORWEGIAN} "${PRODUCTNAME} er installert for alle brukere. Avinstallering krever administratorrettigheter."

; Portuguese
LangString autevicoModeTitle ${LANG_PORTUGUESE} "Tipo de instalação"
LangString autevicoModeSubtitle ${LANG_PORTUGUESE} "Escolha quem pode utilizar o ${PRODUCTNAME} neste computador."
LangString autevicoModeAll ${LANG_PORTUGUESE} "Para todos os utilizadores deste computador (recomendado)"
LangString autevicoModeMe ${LANG_PORTUGUESE} "Apenas para mim"
LangString autevicoModeAdmin ${LANG_PORTUGUESE} "A instalação para todos os utilizadores requer direitos de administrador. Depois de clicar em Seguinte, o Windows pede uma confirmação ou a palavra-passe de um administrador."
LangString autevicoElevateFailed ${LANG_PORTUGUESE} "Sem direitos de administrador, o ${PRODUCTNAME} não pode ser instalado para todos os utilizadores. Tente novamente ou escolha «Apenas para mim»."
LangString autevicoUpdateNeedsAdmin ${LANG_PORTUGUESE} "O ${PRODUCTNAME} está instalado para todos os utilizadores. A atualização requer direitos de administrador."
LangString autevicoUninstallNeedsAdmin ${LANG_PORTUGUESE} "O ${PRODUCTNAME} está instalado para todos os utilizadores. A desinstalação requer direitos de administrador."

; Swedish
LangString autevicoModeTitle ${LANG_SWEDISH} "Installationstyp"
LangString autevicoModeSubtitle ${LANG_SWEDISH} "Välj vem som kan använda ${PRODUCTNAME} på den här datorn."
LangString autevicoModeAll ${LANG_SWEDISH} "För alla användare av den här datorn (rekommenderas)"
LangString autevicoModeMe ${LANG_SWEDISH} "Bara för mig"
LangString autevicoModeAdmin ${LANG_SWEDISH} "Installation för alla användare kräver administratörsbehörighet. När du klickar på Nästa ber Windows om en bekräftelse eller om en administratörs lösenord."
LangString autevicoElevateFailed ${LANG_SWEDISH} "Utan administratörsbehörighet kan ${PRODUCTNAME} inte installeras för alla användare. Försök igen eller välj ”Bara för mig”."
LangString autevicoUpdateNeedsAdmin ${LANG_SWEDISH} "${PRODUCTNAME} är installerat för alla användare. Uppdateringen kräver administratörsbehörighet."
LangString autevicoUninstallNeedsAdmin ${LANG_SWEDISH} "${PRODUCTNAME} är installerat för alla användare. Avinstallationen kräver administratörsbehörighet."

; Spanish
LangString autevicoModeTitle ${LANG_SPANISH} "Tipo de instalación"
LangString autevicoModeSubtitle ${LANG_SPANISH} "Elija quién puede usar ${PRODUCTNAME} en este equipo."
LangString autevicoModeAll ${LANG_SPANISH} "Para todos los usuarios de este equipo (recomendado)"
LangString autevicoModeMe ${LANG_SPANISH} "Solo para mí"
LangString autevicoModeAdmin ${LANG_SPANISH} "La instalación para todos los usuarios requiere derechos de administrador. Después de hacer clic en Siguiente, Windows pide una confirmación o la contraseña de un administrador."
LangString autevicoElevateFailed ${LANG_SPANISH} "Sin derechos de administrador, ${PRODUCTNAME} no se puede instalar para todos los usuarios. Inténtelo de nuevo o elija «Solo para mí»."
LangString autevicoUpdateNeedsAdmin ${LANG_SPANISH} "${PRODUCTNAME} está instalado para todos los usuarios. La actualización requiere derechos de administrador."
LangString autevicoUninstallNeedsAdmin ${LANG_SPANISH} "${PRODUCTNAME} está instalado para todos los usuarios. La desinstalación requiere derechos de administrador."

; Polish
LangString autevicoModeTitle ${LANG_POLISH} "Typ instalacji"
LangString autevicoModeSubtitle ${LANG_POLISH} "Wybierz, kto może używać ${PRODUCTNAME} na tym komputerze."
LangString autevicoModeAll ${LANG_POLISH} "Dla wszystkich użytkowników tego komputera (zalecane)"
LangString autevicoModeMe ${LANG_POLISH} "Tylko dla mnie"
LangString autevicoModeAdmin ${LANG_POLISH} "Instalacja dla wszystkich użytkowników wymaga uprawnień administratora. Po kliknięciu Dalej system Windows poprosi o potwierdzenie lub o hasło administratora."
LangString autevicoElevateFailed ${LANG_POLISH} "Bez uprawnień administratora nie można zainstalować ${PRODUCTNAME} dla wszystkich użytkowników. Spróbuj ponownie lub wybierz „Tylko dla mnie”."
LangString autevicoUpdateNeedsAdmin ${LANG_POLISH} "${PRODUCTNAME} jest zainstalowany dla wszystkich użytkowników. Aktualizacja wymaga uprawnień administratora."
LangString autevicoUninstallNeedsAdmin ${LANG_POLISH} "${PRODUCTNAME} jest zainstalowany dla wszystkich użytkowników. Odinstalowanie wymaga uprawnień administratora."

; Czech
LangString autevicoModeTitle ${LANG_CZECH} "Typ instalace"
LangString autevicoModeSubtitle ${LANG_CZECH} "Vyberte, kdo může používat ${PRODUCTNAME} na tomto počítači."
LangString autevicoModeAll ${LANG_CZECH} "Pro všechny uživatele tohoto počítače (doporučeno)"
LangString autevicoModeMe ${LANG_CZECH} "Pouze pro mě"
LangString autevicoModeAdmin ${LANG_CZECH} "Instalace pro všechny uživatele vyžaduje oprávnění správce. Po kliknutí na Další požádá Windows o potvrzení nebo o heslo správce."
LangString autevicoElevateFailed ${LANG_CZECH} "Bez oprávnění správce nelze ${PRODUCTNAME} nainstalovat pro všechny uživatele. Zkuste to znovu nebo zvolte „Pouze pro mě“."
LangString autevicoUpdateNeedsAdmin ${LANG_CZECH} "${PRODUCTNAME} je nainstalován pro všechny uživatele. Aktualizace vyžaduje oprávnění správce."
LangString autevicoUninstallNeedsAdmin ${LANG_CZECH} "${PRODUCTNAME} je nainstalován pro všechny uživatele. Odinstalace vyžaduje oprávnění správce."

; Slovak
LangString autevicoModeTitle ${LANG_SLOVAK} "Typ inštalácie"
LangString autevicoModeSubtitle ${LANG_SLOVAK} "Vyberte, kto môže používať ${PRODUCTNAME} na tomto počítači."
LangString autevicoModeAll ${LANG_SLOVAK} "Pre všetkých používateľov tohto počítača (odporúča sa)"
LangString autevicoModeMe ${LANG_SLOVAK} "Iba pre mňa"
LangString autevicoModeAdmin ${LANG_SLOVAK} "Inštalácia pre všetkých používateľov vyžaduje oprávnenia správcu. Po kliknutí na Ďalej požiada Windows o potvrdenie alebo o heslo správcu."
LangString autevicoElevateFailed ${LANG_SLOVAK} "Bez oprávnení správcu nie je možné nainštalovať ${PRODUCTNAME} pre všetkých používateľov. Skúste to znova alebo zvoľte „Iba pre mňa“."
LangString autevicoUpdateNeedsAdmin ${LANG_SLOVAK} "${PRODUCTNAME} je nainštalovaný pre všetkých používateľov. Aktualizácia vyžaduje oprávnenia správcu."
LangString autevicoUninstallNeedsAdmin ${LANG_SLOVAK} "${PRODUCTNAME} je nainštalovaný pre všetkých používateľov. Odinštalovanie vyžaduje oprávnenia správcu."

; Welsh
LangString autevicoModeTitle ${LANG_WELSH} "Math o osod"
LangString autevicoModeSubtitle ${LANG_WELSH} "Dewiswch pwy all ddefnyddio ${PRODUCTNAME} ar y cyfrifiadur hwn."
LangString autevicoModeAll ${LANG_WELSH} "I holl ddefnyddwyr y cyfrifiadur hwn (argymhellir)"
LangString autevicoModeMe ${LANG_WELSH} "I mi yn unig"
LangString autevicoModeAdmin ${LANG_WELSH} "Mae angen hawliau gweinyddwr i osod i bob defnyddiwr. Ar ôl i chi glicio Nesaf, bydd Windows yn gofyn am gadarnhad neu am gyfrinair gweinyddwr."
LangString autevicoElevateFailed ${LANG_WELSH} "Heb hawliau gweinyddwr, nid oes modd gosod ${PRODUCTNAME} i bob defnyddiwr. Rhowch gynnig arall arni neu dewiswch “I mi yn unig”."
LangString autevicoUpdateNeedsAdmin ${LANG_WELSH} "Mae ${PRODUCTNAME} wedi'i osod i bob defnyddiwr. Mae angen hawliau gweinyddwr ar gyfer y diweddariad."
LangString autevicoUninstallNeedsAdmin ${LANG_WELSH} "Mae ${PRODUCTNAME} wedi'i osod i bob defnyddiwr. Mae angen hawliau gweinyddwr i'w ddadosod."

; The language of Windows decides the language the setup starts in (see AutevicoPreselectLanguage): the primary language id of the
; Windows display language -> language of the setup. A language the setup has no translation for starts it in English.
!macro AUTEVICO_LANGUAGE_OF_WINDOWS
  System::Call 'kernel32::GetUserDefaultUILanguage() i .r0'
  IntOp $0 $0 & 0x3FF
  ${Switch} $0
    ${Case} 9
      StrCpy $LANGUAGE ${LANG_ENGLISH}
      ${Break}
    ${Case} 7
      StrCpy $LANGUAGE ${LANG_GERMAN}
      ${Break}
    ${Case} 6
      StrCpy $LANGUAGE ${LANG_DANISH}
      ${Break}
    ${Case} 12
      StrCpy $LANGUAGE ${LANG_FRENCH}
      ${Break}
    ${Case} 60
      StrCpy $LANGUAGE ${LANG_IRISH}
      ${Break}
    ${Case} 16
      StrCpy $LANGUAGE ${LANG_ITALIAN}
      ${Break}
    ${Case} 19
      StrCpy $LANGUAGE ${LANG_DUTCH}
      ${Break}
    ${Case} 20
      StrCpy $LANGUAGE ${LANG_NORWEGIAN}
      ${Break}
    ${Case} 22
      StrCpy $LANGUAGE ${LANG_PORTUGUESE}
      ${Break}
    ${Case} 29
      StrCpy $LANGUAGE ${LANG_SWEDISH}
      ${Break}
    ${Case} 10
      StrCpy $LANGUAGE ${LANG_SPANISH}
      ${Break}
    ${Case} 21
      StrCpy $LANGUAGE ${LANG_POLISH}
      ${Break}
    ${Case} 5
      StrCpy $LANGUAGE ${LANG_CZECH}
      ${Break}
    ${Case} 27
      StrCpy $LANGUAGE ${LANG_SLOVAK}
      ${Break}
    ${Case} 82
      StrCpy $LANGUAGE ${LANG_WELSH}
      ${Break}
    ${Default}
      StrCpy $LANGUAGE ${LANG_ENGLISH}
  ${EndSwitch}
!macroend

; Title and text of the language dialog in the language it opens with (it is shown before a language is chosen, so the language
; strings above cannot be used): written to $R8 and $R9, which MUI_LANGDLL_WINDOWTITLE and MUI_LANGDLL_INFO name
!macro AUTEVICO_LANGDLL_TEXTS
  ${Switch} $LANGUAGE
    ${Case} ${LANG_ENGLISH}
      StrCpy $R8 "Setup language"
      StrCpy $R9 "Please choose the language of the setup."
      ${Break}
    ${Case} ${LANG_GERMAN}
      StrCpy $R8 "Sprache des Setups"
      StrCpy $R9 "Bitte wählen Sie die Sprache des Setups."
      ${Break}
    ${Case} ${LANG_DANISH}
      StrCpy $R8 "Sprog for installationen"
      StrCpy $R9 "Vælg sproget for installationen."
      ${Break}
    ${Case} ${LANG_FRENCH}
      StrCpy $R8 "Langue de l'installation"
      StrCpy $R9 "Veuillez choisir la langue de l'installation."
      ${Break}
    ${Case} ${LANG_IRISH}
      StrCpy $R8 "Teanga na suiteála"
      StrCpy $R9 "Roghnaigh teanga na suiteála, le do thoil."
      ${Break}
    ${Case} ${LANG_ITALIAN}
      StrCpy $R8 "Lingua dell'installazione"
      StrCpy $R9 "Scegli la lingua dell'installazione."
      ${Break}
    ${Case} ${LANG_DUTCH}
      StrCpy $R8 "Taal van de installatie"
      StrCpy $R9 "Kies de taal van de installatie."
      ${Break}
    ${Case} ${LANG_NORWEGIAN}
      StrCpy $R8 "Språk for installasjonen"
      StrCpy $R9 "Velg språket for installasjonen."
      ${Break}
    ${Case} ${LANG_PORTUGUESE}
      StrCpy $R8 "Idioma da instalação"
      StrCpy $R9 "Escolha o idioma da instalação."
      ${Break}
    ${Case} ${LANG_SWEDISH}
      StrCpy $R8 "Installationens språk"
      StrCpy $R9 "Välj språk för installationen."
      ${Break}
    ${Case} ${LANG_SPANISH}
      StrCpy $R8 "Idioma de la instalación"
      StrCpy $R9 "Elija el idioma de la instalación."
      ${Break}
    ${Case} ${LANG_POLISH}
      StrCpy $R8 "Język instalacji"
      StrCpy $R9 "Wybierz język instalacji."
      ${Break}
    ${Case} ${LANG_CZECH}
      StrCpy $R8 "Jazyk instalace"
      StrCpy $R9 "Vyberte jazyk instalace."
      ${Break}
    ${Case} ${LANG_SLOVAK}
      StrCpy $R8 "Jazyk inštalácie"
      StrCpy $R9 "Vyberte jazyk inštalácie."
      ${Break}
    ${Case} ${LANG_WELSH}
      StrCpy $R8 "Iaith y gosodiad"
      StrCpy $R9 "Dewiswch iaith y gosodiad."
      ${Break}
    ${Default}
      StrCpy $R8 "Setup language"
      StrCpy $R9 "Please choose the language of the setup."
  ${EndSwitch}
!macroend
; AUTEVICO: end of the own texts
; ---------------------------------------------------------------------------------------------------------------------------------

Function .onInit
  ${GetParameters} $InstallerArgs
  ${GetOptions} $InstallerArgs "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}

  ${GetOptions} $InstallerArgs "/NS" $NoShortcutMode
  ${IfNot} ${Errors}
    StrCpy $NoShortcutMode 1
  ${EndIf}

  ${GetOptions} $InstallerArgs "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}

  ; AUTEVICO: the language. The setup started again with administrator rights gets it with /LANGID= (and skips the pages seen before,
  ; /ELEVATED). Otherwise the language of Windows (English if the setup has no translation for it), or the one chosen at the last
  ; installation, is preselected in the language dialog; updates (passive mode) take it without asking.
  ${GetOptions} $InstallerArgs "/ELEVATED" $0
  ${IfNot} ${Errors}
    StrCpy $AutevicoElevated 1
  ${EndIf}
  ${GetOptions} $InstallerArgs "/LANGID=" $0
  ${IfNot} ${Errors}
    StrCpy $LANGUAGE $0
  ${Else}
    !insertmacro AUTEVICO_LANGUAGE_OF_WINDOWS
    ReadRegStr $0 HKCU "${MANUPRODUCTKEY}" "Installer Language"
    ${If} $0 != ""
      StrCpy $LANGUAGE $0
    ${EndIf}
    !if "${DISPLAYLANGUAGESELECTOR}" == "true"
      ${If} $PassiveMode <> 1
      ${AndIf} $UpdateMode <> 1
        !insertmacro AUTEVICO_LANGDLL_TEXTS
        !insertmacro MUI_LANGDLL_DISPLAY
      ${EndIf}
    !endif
  ${EndIf}

  !insertmacro SetContext

  ${If} $INSTDIR != "${PLACEHOLDER_INSTALL_DIR}"
    ; Remember the install dir passed with `/D=`,
    ; `MULTIUSER_INIT` overwrites $INSTDIR when install mode is `both`
    StrCpy $CmdLineInstallDir $INSTDIR
  ${Else}
    ; Set default install location
    !if "${INSTALLMODE}" == "perMachine"
      ${If} ${RunningX64}
        !if "${ARCH}" == "x64"
          StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
        !else if "${ARCH}" == "arm64"
          StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
        !else
          StrCpy $INSTDIR "$PROGRAMFILES32\${PRODUCTNAME}"
        !endif
      ${Else}
        StrCpy $INSTDIR "$PROGRAMFILES\${PRODUCTNAME}"
      ${EndIf}
    !else if "${INSTALLMODE}" == "currentUser"
      StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCTNAME}"
    !endif

    Call RestorePreviousInstallLocation
  ${EndIf}


  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_INIT
    ; AUTEVICO: for all users or only for this user (see AutevicoInitInstallMode)
    Call AutevicoInitInstallMode
  !endif

  ; Abort downgrades if they are disabled, in the modes that skip the reinstall page choice:
  ; silent, passive and update
  !if "${ALLOWDOWNGRADES}" == "false"
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    ; Compare with the same installation the reinstall page would: a WiX one first
    Call FindWixInstall
    ${If} $WixSearchResult != ""
      ReadRegStr $ExistingVersion HKLM "$WixSearchResult" "DisplayVersion"
    ${Else}
      ReadRegStr $ExistingVersion SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${EndIf}
    nsis_tauri_utils::SemverCompare "${VERSION}" $ExistingVersion
    Pop $VersionCompareResult
    ; If downgrading
    ${If} $VersionCompareResult = -1
      ${If} ${Silent}
        !insertmacro WriteErrorToConsole "$(silentDowngrades)"
      ${Else}
        MessageBox MB_ICONSTOP "$(silentDowngrades)"
      ${EndIf}
      Abort
    ${EndIf}
  ${EndIf}
  !endif
FunctionEnd

; Sections run in the order they are declared,
; so this has to stay above `Section Install`
!include "webview2.nsh"

; Size of the installation in KB and the amount of files and directories
; it contains, only the size is used but `${GetSize}` needs all three
Var InstalledSize
Var InstalledFileCount
Var InstalledDirCount

Section Install
  SetOutPath $INSTDIR

  !ifmacrodef NSIS_HOOK_PREINSTALL
    !insertmacro NSIS_HOOK_PREINSTALL
  !endif

  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"

  ; Copy main executable
  File "${MAINBINARYSRCPATH}"

  ; Copy resources
  {{#each resources_dirs}}
    CreateDirectory "$INSTDIR\\{{this}}"
  {{/each}}
  {{#each resources}}
    File /a "/oname={{this.[1]}}" "{{no-escape @key}}"
  {{/each}}

  ; Copy external binaries
  {{#each binaries}}
    File /a "/oname={{this}}" "{{no-escape @key}}"
  {{/each}}

  ; Create file associations
  {{#each file_associations as |association| ~}}
    {{#each association.ext as |ext| ~}}
      {{#with (association-description association.description ext) as |description| ~}}
         !insertmacro APP_ASSOCIATE "{{ext}}" "{{or association.name ext}}" "{{description}}" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0" "Open with ${PRODUCTNAME}" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
      {{/with}}
    {{/each}}
  {{/each}}

  ; Register deep links
  {{#each deep_link_protocols as |protocol| ~}}
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}" "URL Protocol" ""
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}" "" "URL:${BUNDLEID} protocol"
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  {{/each}}

  ; Create uninstaller
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Save $INSTDIR in registry for future installations
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" $INSTDIR

  !if "${INSTALLMODE}" == "both"
    ; Save install mode to be selected by default for the next installation such as updating
    ; or when uninstalling
    WriteRegStr SHCTX "${UNINSTKEY}" $MultiUser.InstallMode 1
  !endif

  ; Remove old main binary if it doesn't match new main binary name
  ReadRegStr $OldMainBinaryName SHCTX "${UNINSTKEY}" "MainBinaryName"
  ${If} $OldMainBinaryName != ""
  ${AndIf} $OldMainBinaryName != "${MAINBINARYNAME}.exe"
    Delete "$INSTDIR\$OldMainBinaryName"
  ${EndIf}

  ; Save current MAINBINARYNAME for future updates
  WriteRegStr SHCTX "${UNINSTKEY}" "MainBinaryName" "${MAINBINARYNAME}.exe"

  ; Registry information for add/remove programs
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTKEY}" "Publisher" "${MANUFACTURER}"
  WriteRegStr SHCTX "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoModify" "1"
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoRepair" "1"

  ${GetSize} "$INSTDIR" "/M=uninstall.exe /S=0K /G=0" $InstalledSize $InstalledFileCount $InstalledDirCount
  IntOp $InstalledSize $InstalledSize + ${ESTIMATEDSIZE}
  IntFmt $InstalledSize "0x%08X" $InstalledSize
  WriteRegDWORD SHCTX "${UNINSTKEY}" "EstimatedSize" "$InstalledSize"

  !if "${HOMEPAGE}" != ""
    WriteRegStr SHCTX "${UNINSTKEY}" "URLInfoAbout" "${HOMEPAGE}"
    WriteRegStr SHCTX "${UNINSTKEY}" "URLUpdateInfo" "${HOMEPAGE}"
    WriteRegStr SHCTX "${UNINSTKEY}" "HelpLink" "${HOMEPAGE}"
  !endif

  ; Create start menu shortcut
  !insertmacro MUI_STARTMENU_WRITE_BEGIN Application
    Call CreateOrUpdateStartMenuShortcut
  !insertmacro MUI_STARTMENU_WRITE_END

  ; AUTEVICO: silent and passive installers (without the finish page) create no desktop shortcut any more; an update (/UPDATE) still lets
  ; CreateOrUpdateDesktopShortcut adjust an existing one (it creates none in that mode)
  ${If} $UpdateMode = 1
    ${If} $PassiveMode = 1
    ${OrIf} ${Silent}
      Call CreateOrUpdateDesktopShortcut
    ${EndIf}
  ${EndIf}

  !ifmacrodef NSIS_HOOK_POSTINSTALL
    !insertmacro NSIS_HOOK_POSTINSTALL
  !endif

  ; Auto close this page for passive mode
  ${If} $PassiveMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

; Arguments passed with the `/ARGS` flag,
; forwarded to the app when it is started by the installer
Var LaunchArgs

Function .onInstSuccess
  ; Check for `/R` flag only in silent and passive installers because
  ; GUI installer has a toggle for the user to (re)start the app
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ${GetParameters} $InstallerArgs
    ${GetOptions} $InstallerArgs "/R" $LaunchArgs
    ${IfNot} ${Errors}
      ${GetOptions} $InstallerArgs "/ARGS" $LaunchArgs
      nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "$LaunchArgs"
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro SetContext

  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_UNINIT
  !endif

  ${un.GetParameters} $InstallerArgs

  ; AUTEVICO: the language - passed on by the uninstaller that started this one with administrator rights (/LANGID=), else the one
  ; chosen at the installation, else the language of Windows (English if there is no translation); no language dialog
  ${GetOptions} $InstallerArgs "/LANGID=" $0
  ${If} ${Errors}
    ReadRegStr $0 HKCU "${MANUPRODUCTKEY}" "Installer Language"
  ${EndIf}
  ${If} $0 != ""
    StrCpy $LANGUAGE $0
  ${Else}
    !insertmacro AUTEVICO_LANGUAGE_OF_WINDOWS
  ${EndIf}
  ${GetOptions} $InstallerArgs "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}

  ${GetOptions} $InstallerArgs "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}

  ; Delete app data without user interaction (e.g. in silent or passive mode),
  ; also pre-checks the `Delete app data` check box in interactive mode
  ${GetOptions} $InstallerArgs "/DELETEAPPDATA" $DeleteAppDataCheckboxState
  ${IfNot} ${Errors}
    StrCpy $DeleteAppDataCheckboxState 1
  ${EndIf}

  !if "${INSTALLMODE}" == "both"
    ; AUTEVICO: an installation for all users can only be removed with administrator rights. Without them the uninstaller of the
    ; installation is started again with them (Windows asks for a confirmation or the password of an administrator) and this one ends.
    ReadRegStr $0 HKLM "${UNINSTKEY}" "UninstallString"
    ${If} $0 == "$\"$INSTDIR\uninstall.exe$\""
    ${AndIf} $MultiUser.Privileges != "Admin"
    ${AndIf} $MultiUser.Privileges != "Power"
      StrCpy $1 "/LANGID=$LANGUAGE"
      ${IfThen} $PassiveMode = 1 ${|} StrCpy $1 "$1 /P" ${|}
      ${IfThen} $UpdateMode = 1 ${|} StrCpy $1 "$1 /UPDATE" ${|}
      ${IfThen} $DeleteAppDataCheckboxState = 1 ${|} StrCpy $1 "$1 /DELETEAPPDATA" ${|}
      ${If} ${Silent}
        StrCpy $1 "$1 /S"
      ${EndIf}
      ClearErrors
      ExecShell "runas" "$INSTDIR\uninstall.exe" "$1"
      ${If} ${Errors}
      ${AndIfNot} ${Silent}
        MessageBox MB_ICONEXCLAMATION "$(autevicoUninstallNeedsAdmin)"
      ${EndIf}
      Quit
    ${EndIf}
  !endif
FunctionEnd

{{#if deep_link_protocols}}
; Command a deep link protocol is registered to open,
; used to check whether the protocol belongs to this app
Var DeepLinkCommand
{{/if}}

Section Uninstall

  !ifmacrodef NSIS_HOOK_PREUNINSTALL
    !insertmacro NSIS_HOOK_PREUNINSTALL
  !endif

  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"

  ; Delete the app directory and its content from disk
  ; Copy main executable
  Delete "$INSTDIR\${MAINBINARYNAME}.exe"

  ; Delete resources
  {{#each resources}}
    Delete "$INSTDIR\\{{this.[1]}}"
  {{/each}}

  ; Delete external binaries
  {{#each binaries}}
    Delete "$INSTDIR\\{{this}}"
  {{/each}}

  ; Delete app associations
  {{#each file_associations as |association| ~}}
    {{#each association.ext as |ext| ~}}
      !insertmacro APP_UNASSOCIATE "{{ext}}" "{{or association.name ext}}"
    {{/each}}
  {{/each}}

  ; Delete deep links
  {{#each deep_link_protocols as |protocol| ~}}
    ReadRegStr $DeepLinkCommand SHCTX "Software\Classes\\{{protocol}}\shell\open\command" ""
    ${If} $DeepLinkCommand == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
      DeleteRegKey SHCTX "Software\Classes\\{{protocol}}"
    ${EndIf}
  {{/each}}


  ; Delete uninstaller
  Delete "$INSTDIR\uninstall.exe"

  {{#each resources_ancestors}}
  RMDir /REBOOTOK "$INSTDIR\\{{this}}"
  {{/each}}
  RMDir "$INSTDIR"

  ; Remove shortcuts if not updating
  ${If} $UpdateMode <> 1
    !insertmacro DeleteAppUserModelId

    ; Remove start menu shortcut
    !insertmacro MUI_STARTMENU_GETFOLDER Application $AppStartMenuFolder
    !insertmacro IsShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      RMDir "$SMPROGRAMS\$AppStartMenuFolder"
    ${EndIf}
    !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${EndIf}

    ; Remove desktop shortcuts
    !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "$DESKTOP\${PRODUCTNAME}.lnk"
      Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}

  ; Remove registry information for add/remove programs
  !if "${INSTALLMODE}" == "both"
    DeleteRegKey SHCTX "${UNINSTKEY}"
  !else if "${INSTALLMODE}" == "perMachine"
    DeleteRegKey HKLM "${UNINSTKEY}"
  !else
    DeleteRegKey HKCU "${UNINSTKEY}"
  !endif

  ; Removes the Autostart entry for ${PRODUCTNAME} from the HKCU Run key if it exists.
  ; This ensures the program does not launch automatically after uninstallation if it exists.
  ; If it doesn't exist, it does nothing.
  ; We do this when not updating (to preserve the registry value on updates)
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${EndIf}

  ; Delete app data if the checkbox is selected
  ; and if not updating
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    ; Clear the install location $INSTDIR from registry
    DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty SHCTX "${MANUKEY}"

    ; Clear the install language from registry
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" "Installer Language"
    DeleteRegKey /ifempty HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"

    SetShellVarContext current
    RmDir /r "$APPDATA\${BUNDLEID}"
    RmDir /r "$LOCALAPPDATA\${BUNDLEID}"
  ${EndIf}

  !ifmacrodef NSIS_HOOK_POSTUNINSTALL
    !insertmacro NSIS_HOOK_POSTUNINSTALL
  !endif

  ; Auto close if passive mode or updating
  ${If} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

!if "${INSTALLMODE}" == "both"
Function SetMultiUserInstallLocation
  ; MultiUser defaults to the installer's Program Files folder. Use the app's
  ; architecture when a native x64 installer contains a 32-bit application.
  !if "${ARCH}" == "x86"
    ${If} $MultiUser.InstallMode == "AllUsers"
      StrCpy $INSTDIR "$PROGRAMFILES32\${PRODUCTNAME}"
    ${EndIf}
  !endif

  Call RestorePreviousInstallLocation
FunctionEnd
!endif

Function RestorePreviousInstallLocation
  ; Install dir passed with `/D=` takes precedence
  ${If} $CmdLineInstallDir != ""
    StrCpy $INSTDIR $CmdLineInstallDir
    Return
  ${EndIf}

  Call GetPreviousInstallLocation
  StrCmp $PreviousInstallDir "" +2 0
    StrCpy $INSTDIR $PreviousInstallDir
FunctionEnd

Function GetPreviousInstallLocation
  ; The registered uninstaller path does not depend on the publisher, which may
  ; have changed since the previous installation. Strip its surrounding quotes.
  ReadRegStr $PreviousInstallDir SHCTX "${UNINSTKEY}" "UninstallString"
  StrCpy $PreviousInstallDir $PreviousInstallDir -1 1
  ${GetParent} $PreviousInstallDir $PreviousInstallDir
FunctionEnd

Function Skip
  Abort
FunctionEnd

Function SkipIfPassive
  ${IfThen} $PassiveMode = 1  ${|} Abort ${|}
FunctionEnd
Function un.SkipIfPassive
  ${IfThen} $PassiveMode = 1  ${|} Abort ${|}
FunctionEnd

; ---------------------------------------------------------------------------------------------------------------------------------
; AUTEVICO: language, installation for all users (see the comment at the top)
; ---------------------------------------------------------------------------------------------------------------------------------

; Pre function of the welcome and license page: skipped in passive mode (like SkipIfPassive) and in the setup started again with
; administrator rights
Function AutevicoSkipIfPassiveOrElevated
  ${If} $PassiveMode = 1
  ${OrIf} $AutevicoElevated = 1
    Abort
  ${EndIf}
FunctionEnd

!if "${INSTALLMODE}" == "both"
; Starts this setup again with administrator rights: Windows asks for a confirmation, or for the password of an administrator if the
; user is none. The new setup gets the language (/LANGID=), skips the pages seen here (/ELEVATED) and installs for all users
; (/AllUsers); the arguments of this one follow (/D= must stay last). WAIT = wait | nowait. Sets the error flag if Windows did not
; start it (refused or cancelled).
!macro AUTEVICO_RESTART_ELEVATED WAIT
  ClearErrors
  !if "${WAIT}" == "wait"
    ExecShellWait "runas" "$EXEPATH" '/ELEVATED /LANGID=$LANGUAGE /AllUsers $InstallerArgs'
  !else
    ExecShell "runas" "$EXEPATH" '/ELEVATED /LANGID=$LANGUAGE /AllUsers $InstallerArgs'
  !endif
!macroend

; Called in .onInit after MULTIUSER_INIT: decides between all users (the default) and only this user.
;   - An update (passive or silent, without the page) keeps the type of the installation it updates: an installation for this user
;     only stays one, without asking for administrator rights.
;   - /AllUsers and /CurrentUser on the command line decide as well.
;   - All users with administrator rights: the mode is set right away. Without them the page "Installation type" asks (preselected:
;     all users); without the page (passive, silent) the setup starts again with administrator rights right away.
Function AutevicoInitInstallMode
  ReadRegStr $0 HKLM "${UNINSTKEY}" "UninstallString"
  ReadRegStr $AutevicoUserInstall HKCU "${UNINSTKEY}" "UninstallString"
  StrCpy $AutevicoWantAllUsers 1
  ${If} $0 == ""
  ${AndIf} $AutevicoUserInstall != ""
    ${If} ${Silent}
    ${OrIf} $PassiveMode = 1
    ${OrIf} $UpdateMode = 1
      StrCpy $AutevicoWantAllUsers 0
    ${EndIf}
  ${EndIf}
  ${GetOptions} $InstallerArgs "/CurrentUser" $1
  ${IfNot} ${Errors}
    StrCpy $AutevicoWantAllUsers 0
  ${EndIf}
  ${GetOptions} $InstallerArgs "/AllUsers" $1
  ${IfNot} ${Errors}
    StrCpy $AutevicoWantAllUsers 1
  ${EndIf}

  ${If} $AutevicoWantAllUsers = 0
    Call MultiUser.InstallMode.CurrentUser
  ${ElseIf} $MultiUser.Privileges == "Admin"
  ${OrIf} $MultiUser.Privileges == "Power"
    Call MultiUser.InstallMode.AllUsers
  ${ElseIf} ${Silent}
  ${OrIf} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    !insertmacro AUTEVICO_RESTART_ELEVATED nowait
    ${If} ${Errors}
    ${AndIfNot} ${Silent}
      MessageBox MB_ICONEXCLAMATION "$(autevicoUpdateNeedsAdmin)"
    ${EndIf}
    Quit
  ${EndIf}
FunctionEnd

; The page "Installation type": for all users of the computer (preselected, unless an update keeps an installation for this user only)
; or only for this user. Without administrator rights a note says that Windows will ask for them.
Function AutevicoPageInstallMode
  ${If} $PassiveMode = 1
  ${OrIf} $AutevicoElevated = 1
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "$(autevicoModeTitle)" "$(autevicoModeSubtitle)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 0 8u 100% 12u "$(autevicoModeAll)"
  Pop $AutevicoModeAll
  System::Call 'ADVAPI32::GetUserName(t""r1,*i${NSIS_MAX_STRLEN})'
  ${NSD_CreateRadioButton} 0 26u 100% 12u "$(autevicoModeMe) ($1)"
  Pop $AutevicoModeMe
  ${If} $AutevicoWantAllUsers = 1
    ${NSD_Check} $AutevicoModeAll
  ${Else}
    ${NSD_Check} $AutevicoModeMe
  ${EndIf}
  ${If} $MultiUser.Privileges != "Admin"
  ${AndIf} $MultiUser.Privileges != "Power"
    ${NSD_CreateLabel} 0 52u 100% 36u "$(autevicoModeAdmin)"
    Pop $0
  ${EndIf}
  nsDialogs::Show
FunctionEnd

; Leaving the page: sets the mode. "All users" without administrator rights starts the setup again with them (Windows asks) and waits
; hidden until it has finished; then this setup removes an older installation for this user only and ends. If Windows did not start
; it, the page stays with a message.
Function AutevicoLeaveInstallMode
  ${NSD_GetState} $AutevicoModeAll $0
  ${If} $0 <> ${BST_CHECKED}
    StrCpy $AutevicoWantAllUsers 0
    Call MultiUser.InstallMode.CurrentUser
    Return
  ${EndIf}
  StrCpy $AutevicoWantAllUsers 1
  ${If} $MultiUser.Privileges == "Admin"
  ${OrIf} $MultiUser.Privileges == "Power"
    Call MultiUser.InstallMode.AllUsers
    Return
  ${EndIf}
  ; (the language is remembered for this user here - the restarted setup may run as another user, the administrator)
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "Installer Language" $LANGUAGE
  HideWindow
  !insertmacro AUTEVICO_RESTART_ELEVATED wait
  ${If} ${Errors}
    ShowWindow $HWNDPARENT ${SW_SHOW}
    BringToFront
    MessageBox MB_ICONEXCLAMATION "$(autevicoElevateFailed)"
    Abort
  ${EndIf}
  Call AutevicoRemoveUserInstall
  Quit
FunctionEnd

; After an installation for all users: removes an installation of this program for this user only (an older one, from before the
; setup offered the choice) quietly - the program data stays. Only if the installation for all users of this version exists now and
; is not the same one.
Function AutevicoRemoveUserInstall
  ${If} $AutevicoUserInstall == ""
    Return
  ${EndIf}
  ReadRegStr $0 HKLM "${UNINSTKEY}" "DisplayVersion"
  ReadRegStr $3 HKLM "${UNINSTKEY}" "UninstallString"
  ${If} $0 != "${VERSION}"
  ${OrIf} $3 == $AutevicoUserInstall
    Return
  ${EndIf}
  ; "C:\...\uninstall.exe" -> C:\...\uninstall.exe and its folder
  StrCpy $1 $AutevicoUserInstall 1
  ${If} $1 == '"'
    StrCpy $1 $AutevicoUserInstall -1 1
  ${Else}
    StrCpy $1 $AutevicoUserInstall
  ${EndIf}
  ${GetParent} $1 $2
  ${If} ${FileExists} "$1"
    ExecWait '"$1" /S _?=$2'
    Delete "$1"
    RMDir "$2"
  ${EndIf}
FunctionEnd
!endif
