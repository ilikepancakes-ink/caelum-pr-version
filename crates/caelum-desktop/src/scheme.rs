// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Links that Windows opens with this app. There is no installer to register
//! them, so the app does when it starts.

use std::path::Path;

use caelum_core::app;
use windows_registry::CURRENT_USER;

/// Has links of the app's scheme open with this program, unless another app
/// has them already.
pub fn register() {
    let Some(scheme) = app().scheme else {
        return;
    };
    let result = std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|program| register_for(scheme, &program).map_err(|e| e.to_string()));
    if let Err(e) = result {
        log::warn!("{scheme}: links do not open here: {e}");
    }
}

fn register_for(scheme: &str, program: &Path) -> windows_registry::Result<()> {
    let key = format!(r"Software\Classes\{scheme}");
    let command = format!(r"{key}\shell\open\command");
    let wanted = format!("\"{}\" \"%1\"", program.display());
    let taken = CURRENT_USER
        .open(&command)
        .and_then(|key| key.get_string(""))
        .ok();
    match taken {
        // This program, perhaps where it was before.
        Some(command) if command == wanted => return Ok(()),
        Some(command) if !is_this(&command, program) => return Ok(()),
        _ => {}
    }
    let class = CURRENT_USER.create(&key)?;
    class.set_string("", format!("URL:{scheme}"))?;
    class.set_string("URL Protocol", "")?;
    CURRENT_USER.create(&command)?.set_string("", wanted)
}

/// Whether `command` runs a program of the same name as `program`.
fn is_this(command: &str, program: &Path) -> bool {
    let named = command.trim_start_matches('"').split('"').next();
    named.is_some_and(|other| Path::new(other).file_name() == program.file_name())
}
