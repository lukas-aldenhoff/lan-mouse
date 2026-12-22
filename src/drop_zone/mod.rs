//! Drop zone: a target at the screen edge facing the other computer.
//! Files dropped onto it are sent to that computer's drop folder, just like
//! `lan-mouse send` / "Send to".
//!
//! The zone is invisible until a drag (mouse button held) comes close to
//! that edge. Switching machines is suppressed while a mouse button is held
//! (see the input-capture backends), so the drag can reach the zone instead
//! of crossing over.

use std::path::PathBuf;

use lan_mouse_ipc::Position;

use crate::config::ConfigClient;

#[cfg(windows)]
mod windows;

/// The computer files dropped onto the zone go to.
#[derive(Clone, Debug)]
#[cfg_attr(not(windows), allow(dead_code))] // no Linux zone yet
pub struct DropTarget {
    /// edge of this screen that faces the other computer
    pub position: Position,
    /// shown in the zone
    pub name: String,
}

impl DropTarget {
    /// The first client that is activated on startup, otherwise the first one.
    pub fn from_clients(clients: &[ConfigClient]) -> Option<Self> {
        let client = clients
            .iter()
            .find(|c| c.active)
            .or_else(|| clients.first())?;
        Some(Self {
            position: client.pos,
            name: client
                .hostname
                .clone()
                .or_else(|| client.ips.iter().next().map(|ip| ip.to_string()))
                .unwrap_or_else(|| "other computer".into()),
        })
    }
}

/// Show the drop zone for `target` (no-op on platforms without one yet).
pub fn spawn(target: DropTarget) {
    #[cfg(windows)]
    windows::spawn(target);
    #[cfg(not(windows))]
    log::debug!("no drop zone on this platform yet ({target:?})");
}

/// Hand dropped paths to the file transfer. Returns a short status line for
/// the zone to show. Callable from any thread.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn send(paths: Vec<PathBuf>) -> Result<String, String> {
    let total = paths.len();
    let files: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_file()).collect();
    let skipped = total - files.len();
    if files.is_empty() {
        return Err("Only files can be sent, not folders".into());
    }
    if let Some(reason) = crate::clipboard::send_files_unavailable() {
        return Err(reason.to_string());
    }
    let count = files.len();
    crate::clipboard::SEND_FILES
        .send(files)
        .map_err(|_| "The file transfer is not running".to_string())?;
    log::info!("drop zone: sending {count} file(s), skipped {skipped} folder(s)");
    let mut status = match count {
        1 => "Sending 1 file".to_string(),
        n => format!("Sending {n} files"),
    };
    if skipped > 0 {
        status.push_str(&format!(" ({skipped} folder(s) skipped)"));
    }
    Ok(status)
}
