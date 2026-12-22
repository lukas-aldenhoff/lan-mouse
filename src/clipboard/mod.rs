pub mod auth;
pub mod protocol;
pub mod transport;

pub mod file_task;
pub mod task;
pub mod tests;

#[cfg(all(unix, not(target_os = "macos")))]
pub mod os_linux;

#[cfg(target_os = "windows")]
pub mod os_windows;

use lan_mouse_ipc::{ClientHandle, FrontendEvent};
use protocol::ClipboardMessage;
use std::path::PathBuf;
use std::sync::LazyLock;
use tokio::sync::{broadcast, watch};

pub static ACTIVE_CLIPBOARD_PEER: LazyLock<watch::Sender<Option<ClientHandle>>> =
    LazyLock::new(|| {
        let (tx, _) = watch::channel(None);
        tx
    });

pub static CLIPBOARD_OUTGOING: LazyLock<broadcast::Sender<ClipboardMessage>> =
    LazyLock::new(|| {
        let (tx, _) = broadcast::channel(16);
        tx
    });

pub static CLIPBOARD_INCOMING: LazyLock<broadcast::Sender<ClipboardMessage>> =
    LazyLock::new(|| {
        let (tx, _) = broadcast::channel(16);
        tx
    });

pub static CLIPBOARD_TRANSPORT_CONNECTED: LazyLock<broadcast::Sender<()>> = LazyLock::new(|| {
    let (tx, _) = broadcast::channel(2);
    tx
});

pub static LOCAL_CLIPBOARD_CHANGED: LazyLock<broadcast::Sender<()>> = LazyLock::new(|| {
    let (tx, _) = broadcast::channel(4);
    tx
});

/// Protocol versions of the clipboard connections that are currently open,
/// keyed by a per-connection id. Maintained by [`OpenConnection`].
static OPEN_CONNECTIONS: LazyLock<std::sync::Mutex<std::collections::HashMap<u64, u16>>> =
    LazyLock::new(Default::default);
static NEXT_CONNECTION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Registers an open clipboard connection for as long as it is alive.
pub(crate) struct OpenConnection(u64);

impl OpenConnection {
    pub(crate) fn new(protocol_version: u16) -> Self {
        let id = NEXT_CONNECTION_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        OPEN_CONNECTIONS.lock().unwrap().insert(id, protocol_version);
        Self(id)
    }
}

impl Drop for OpenConnection {
    fn drop(&mut self) {
        OPEN_CONNECTIONS.lock().unwrap().remove(&self.0);
    }
}

/// Why files can't be sent right now, if they can't.
pub fn send_files_unavailable() -> Option<&'static str> {
    let open = OPEN_CONNECTIONS.lock().unwrap();
    if open.is_empty() {
        Some(
            "not connected to the other computer: the clipboard/file connection is down \
             (is lan-mouse running there, and TCP on the lan-mouse port open in its firewall?)",
        )
    } else if !open.values().any(|&v| v >= 5) {
        Some("the other computer runs an older lan-mouse that can't receive sent files")
    } else {
        None
    }
}

/// Highest clipboard protocol version this build speaks.
/// v5 adds [`ClipboardMessage::FileSend`].
pub const PROTOCOL_VERSION: u16 = 5;

/// Files to push to the peer into its drop folder ("Send to", drop zone).
pub static SEND_FILES: LazyLock<broadcast::Sender<Vec<PathBuf>>> = LazyLock::new(|| {
    let (tx, _) = broadcast::channel(8);
    tx
});

/// Folder that files received through [`SEND_FILES`] on the peer are saved
/// to: `<Downloads>/LanMouse`.
pub fn drop_dir() -> PathBuf {
    downloads_dir().join("LanMouse")
}

#[cfg(windows)]
fn downloads_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    home.unwrap_or_else(std::env::temp_dir).join("Downloads")
}

#[cfg(not(windows))]
fn downloads_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let home = home.unwrap_or_else(std::env::temp_dir);
    // honour XDG_DOWNLOAD_DIR (env or ~/.config/user-dirs.dirs)
    let configured = std::env::var("XDG_DOWNLOAD_DIR").ok().or_else(|| {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).ok()?;
        dirs.lines()
            .find_map(|l| l.strip_prefix("XDG_DOWNLOAD_DIR="))
            .map(|v| v.trim_matches('"').to_string())
    });
    match configured {
        Some(dir) => PathBuf::from(dir.replace("$HOME", &home.to_string_lossy())),
        None => home.join("Downloads"),
    }
}

pub static TRANSFER_EVENTS: LazyLock<broadcast::Sender<FrontendEvent>> = LazyLock::new(|| {
    let (tx, _) = broadcast::channel(32);
    tx
});

// A small utility function to initialize the OS clipboard loop.
pub fn init_clipboard_task() {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        os_linux::init_clipboard_task();
    }

    #[cfg(target_os = "windows")]
    {
        os_windows::init_clipboard_task();
    }

    file_task::init_file_task();
}

pub fn validate_image_dimensions(data: &[u8]) -> Result<(), String> {
    if data.len() < 24 {
        return Ok(()); // let actual image parser fail
    }
    if &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]) as usize;
        let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]) as usize;
        if width > 8192 || height > 8192 {
            return Err(format!(
                "Image dimensions exceed 8192x8192 ({}x{})",
                width, height
            ));
        }
        if width
            .checked_mul(height)
            .and_then(|a| a.checked_mul(4))
            .unwrap_or(usize::MAX)
            > 256 * 1024 * 1024
        {
            return Err("Decoded image size exceeds 256 MiB limit".to_string());
        }
    }
    Ok(())
}

/// Detects if an HTML snippet is merely a structural wrapper for an image (like what Firefox
/// produces when you "Copy Image"). We consider it "image only" if it contains an <img> tag
/// and contains no meaningful text outside of HTML tags.
pub fn is_image_only_html(html: &str) -> bool {
    let lower = html.to_lowercase();
    if !lower.contains("<img ") {
        return false;
    }

    let mut in_tag = false;
    let mut text_content = String::new();
    for c in html.chars() {
        if c == '<' {
            in_tag = true;
        } else if c == '>' {
            in_tag = false;
        } else if !in_tag && !c.is_whitespace() {
            text_content.push(c);
        }
    }

    let cleaned = text_content.replace("&nbsp;", "").replace("&#160;", "");
    cleaned.is_empty()
}
