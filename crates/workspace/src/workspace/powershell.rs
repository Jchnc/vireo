//! What the user is told when a PowerShell file has no language server to open it.
//!
//! PowerShell Editor Services is not on the `PATH`: it is a folder that its release archive is
//! unpacked to, started by a PowerShell, so the notice says where Vireo looks and how to point it
//! to another place.

use vireo_ui::form::ButtonKind;
use vireo_ui::toast::Toast;

/// Name of the language, as the registry of languages and of servers has it.
pub(super) const LANGUAGE: &str = "PowerShell";

/// The page the releases of PowerShell Editor Services are on.
const RELEASES: &str = "https://github.com/PowerShell/PowerShellEditorServices/releases";

/// The name the notice is turned off by.
pub(super) const MISSING_SERVER_HINT: &str = "powershell-editor-services-missing";

/// The notice, once a run unless the user turned it off for good: PowerShell files are colored
/// and outlined without a server, so it says what the server adds and where to get it.
pub(super) fn missing_server() -> Toast {
    Toast::info(
        "PowerShell Editor Services adds completion, hover, diagnostics and formatting to \
         PowerShell files. Unpack its release to a folder called PowerShellEditorServices in your \
         home folder, or name the folder in the PowerShell Editor Services setting, and have pwsh \
         or powershell installed; then run Language Servers: Restart.",
    )
    .title("No PowerShell language server")
    .action("Get the Release", ButtonKind::Ghost, |_, cx| {
        cx.open_url(RELEASES);
    })
    .action("Don't Show Again", ButtonKind::Ghost, |_, cx| {
        // The window is being updated while its button is pressed.
        cx.defer(|cx| {
            if let Some(target) = crate::windows::last_used(cx) {
                target.update(cx, |this, _, cx| this.dismiss_hint(MISSING_SERVER_HINT, cx));
            }
        });
    })
}
