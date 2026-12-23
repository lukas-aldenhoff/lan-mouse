use env_logger::Env;
use input_capture::InputCaptureError;
use input_emulation::InputEmulationError;
use lan_mouse::{
    capture_test,
    config::{self, Command, Config, ConfigError},
    emulation_test,
    service::{Service, ServiceError},
};
use lan_mouse_cli::CliError;
#[cfg(feature = "gtk")]
use lan_mouse_gtk::GtkError;
use lan_mouse_ipc::{
    ConnectionError, FrontendEvent, FrontendRequest, IpcError, IpcListenerCreationError,
};
use std::{future::Future, io, process};
use thiserror::Error;
use tokio::task::LocalSet;

#[derive(Debug, Error)]
enum LanMouseError {
    #[error(transparent)]
    Service(#[from] ServiceError),
    #[error(transparent)]
    IpcError(#[from] IpcError),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Capture(#[from] InputCaptureError),
    #[error(transparent)]
    Emulation(#[from] InputEmulationError),
    #[cfg(feature = "gtk")]
    #[error(transparent)]
    Gtk(#[from] GtkError),
    #[error(transparent)]
    Cli(#[from] CliError),
    #[error("lan-mouse is not running: {0}")]
    NotRunning(#[from] ConnectionError),
    #[error("{0}")]
    Send(String),
}

fn main() {
    // init logging
    let env = Env::default().filter_or("LAN_MOUSE_LOG_LEVEL", "info");
    env_logger::init_from_env(env);

    if let Err(e) = run() {
        log::error!("{e}");
        process::exit(1);
    }
}

fn run() -> Result<(), LanMouseError> {
    let config = config::Config::new()?;
    match config.command() {
        Some(command) => match command {
            Command::TestEmulation(args) => run_async(emulation_test::run(config, args))?,
            Command::TestCapture(args) => run_async(capture_test::run(config, args))?,
            Command::Cli(cli_args) => run_async(lan_mouse_cli::run(cli_args))?,
            Command::Send { files } => {
                if let Err(e) = send_files(files) {
                    // launched from Explorer's "Send to": the console is
                    // minimized and gone right away, so show errors visibly
                    #[cfg(windows)]
                    error_dialog(&e.to_string());
                    return Err(e);
                }
            }
            Command::Daemon => {
                // if daemon is specified we run the service
                match run_async(run_service(config)) {
                    Err(LanMouseError::Service(ServiceError::IpcListen(
                        IpcListenerCreationError::AlreadyRunning,
                    ))) => log::info!("service already running!"),
                    r => r?,
                }
            }
        },
        None => {
            //  otherwise start the service as a child process and
            //  run a frontend
            #[cfg(feature = "gtk")]
            {
                // Only spawn a new daemon if one isn't already running
                // started from Explorer / autostart / Start menu: drop the
                // console window Windows opened for us; logs go to a file
                #[cfg(windows)]
                let log_file = windows_console::detach_own_console().then(service_log_path);
                #[cfg(not(windows))]
                let log_file = None;

                let mut service = if lan_mouse_ipc::is_service_running() {
                    log::info!("daemon already running, connecting to existing instance");
                    None
                } else {
                    Some(start_service(log_file)?)
                };
                let res = lan_mouse_gtk::run(config::local_commit(), service.is_some());
                if let Some(ref mut service) = service {
                    #[cfg(unix)]
                    {
                        // on unix we give the service a chance to terminate gracefully
                        let pid = service.id() as libc::pid_t;
                        unsafe {
                            libc::kill(pid, libc::SIGINT);
                        }
                        service.wait()?;
                    }
                    service.kill()?;
                }
                res?;
            }
            #[cfg(not(feature = "gtk"))]
            {
                // run daemon if gtk is diabled
                match run_async(run_service(config)) {
                    Err(LanMouseError::Service(ServiceError::IpcListen(
                        IpcListenerCreationError::AlreadyRunning,
                    ))) => log::info!("service already running!"),
                    r => r?,
                }
            }
        }
    }

    Ok(())
}

/// Hand files to the running lan-mouse service, which sends them to the
/// connected peer's drop folder.
fn send_files(files: Vec<std::path::PathBuf>) -> Result<(), LanMouseError> {
    let mut paths = Vec::with_capacity(files.len());
    for file in files {
        // the service has a different working directory: send absolute paths
        let path = std::fs::canonicalize(&file)
            .map_err(|e| LanMouseError::Send(format!("{}: {e}", file.display())))?;
        if !path.is_file() {
            return Err(LanMouseError::Send(format!(
                "{}: only files can be sent, not folders",
                file.display()
            )));
        }
        paths.push(path);
    }
    let (mut events, mut requests) = lan_mouse_ipc::try_connect()?;
    requests.request(FrontendRequest::SendFiles(paths))?;

    // wait for the service's verdict; other events are for other frontends
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Some(Ok(event)) = events.next_event() {
            if let FrontendEvent::SendFilesResult { error } = event {
                let _ = tx.send(error);
                return;
            }
        }
    });
    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(None) => Ok(()),
        Ok(Some(error)) => Err(LanMouseError::Send(error)),
        Err(_) => Err(LanMouseError::Send(
            "no answer from lan-mouse (is the running lan-mouse up to date?)".into(),
        )),
    }
}

#[cfg(windows)]
fn error_dialog(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::HSTRING;
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            &HSTRING::from("Lan Mouse: send failed"),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn run_async<F, E>(f: F) -> Result<(), LanMouseError>
where
    F: Future<Output = Result<(), E>>,
    LanMouseError: From<E>,
{
    // create single threaded tokio runtime
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;

    // run async event loop
    Ok(runtime.block_on(LocalSet::new().run_until(f))?)
}

/// Start the service as a child process. With `log_file`, it runs without
/// a console window and its log output goes to that file instead.
#[cfg(feature = "gtk")]
fn start_service(log_file: Option<std::path::PathBuf>) -> Result<process::Child, io::Error> {
    let mut command = process::Command::new(std::env::current_exe()?);
    command
        .args(std::env::args().skip(1))
        .arg("--wait-for-window")
        .arg("daemon");
    if let Some(path) = log_file {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // keep the previous run's log around
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
        let log = std::fs::File::create(&path)?;
        command
            .stdin(process::Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
    }
    command.spawn()
}

/// `%LOCALAPPDATA%\lan-mouse\lan-mouse.log`, next to the config file.
#[cfg(all(windows, feature = "gtk"))]
fn service_log_path() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("lan-mouse").join("lan-mouse.log")
}

#[cfg(all(windows, feature = "gtk"))]
mod windows_console {
    use windows::Win32::System::Console::{FreeConsole, GetConsoleProcessList};

    /// Detach from the console if Windows created it just for this process
    /// (started from Explorer, the Start menu or autostart), which closes
    /// its window. A console shared with a shell (started from a terminal)
    /// is kept, so the log stays visible there.
    pub(super) fn detach_own_console() -> bool {
        let mut processes = [0u32; 2];
        let attached = unsafe { GetConsoleProcessList(&mut processes) };
        if attached != 1 {
            return false;
        }
        log::info!(
            "detaching from console; service log: {}",
            super::service_log_path().display()
        );
        unsafe { FreeConsole() }.is_ok()
    }
}

async fn run_service(config: Config) -> Result<(), ServiceError> {
    let release_bind = config.release_bind();
    let config_path = config.config_path().to_owned();
    let mut service = Service::new(config).await?;
    log::info!("using config: {config_path:?}");
    log::info!("Press {release_bind:?} to release the mouse");

    #[cfg(target_os = "windows")]
    {
        let mut rx = lan_mouse::clipboard::TRANSFER_EVENTS.subscribe();
        tokio::task::spawn_local(async move {
            use lan_mouse_ipc::FrontendEvent;
            use winrt_notification::{Duration, Sound, Toast};

            while let Ok(event) = rx.recv().await {
                match event {
                    FrontendEvent::TransferStarted {
                        incoming,
                        total_files,
                        total_bytes,
                        ..
                    } => {
                        let direction = if incoming { "Receiving" } else { "Sending" };
                        let files_str = if total_files == 1 {
                            "file".to_string()
                        } else {
                            format!("{} files", total_files)
                        };
                        let msg = format!("{} {} ({} bytes)...", direction, files_str, total_bytes);

                        let _ = Toast::new(Toast::POWERSHELL_APP_ID)
                            .title(&format!("Lan Mouse: Transfer {}", direction))
                            .text1(&msg)
                            .duration(Duration::Short)
                            .show();
                    }
                    FrontendEvent::TransferCompleted { .. } => {
                        let _ = Toast::new(Toast::POWERSHELL_APP_ID)
                            .title("Lan Mouse: Transfer Complete")
                            .text1("File transfer finished successfully.")
                            .duration(Duration::Short)
                            .sound(Some(Sound::SMS))
                            .show();
                    }
                    FrontendEvent::TransferFailed { reason, .. } => {
                        let _ = Toast::new(Toast::POWERSHELL_APP_ID)
                            .title("Lan Mouse: Transfer Failed")
                            .text1(&reason)
                            .duration(Duration::Long)
                            .show();
                    }
                    _ => {}
                }
            }
        });
    }

    service.run().await?;
    log::info!("service exited!");
    Ok(())
}
