#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::Manager;

struct Args {
    archive: Option<String>,
    port: u16,
    headless: bool,
    frozen: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        archive: None,
        port: 0,
        headless: false,
        frozen: false,
    };

    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "-h" || arg == "--help" {
            println!("Usage: pst-viewer-desktop [archive] [--port <port>] [--headless] [--frozen]");
            std::process::exit(0);
        } else if arg.starts_with("-psn_") {
            // macOS LaunchServices passes -psn_<pid> when launched from Finder.
            continue;
        } else if arg == "--headless" {
            args.headless = true;
        } else if arg == "--frozen" {
            args.frozen = true;
        } else if arg == "--port" {
            let value = iter
                .next()
                .ok_or_else(|| "--port requires a numeric port value".to_string())?;
            args.port = value
                .parse::<u16>()
                .map_err(|_| format!("invalid --port value: {value}"))?;
        } else if let Some(value) = arg.strip_prefix("--port=") {
            args.port = value
                .parse::<u16>()
                .map_err(|_| format!("invalid --port value: {value}"))?;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option: {arg}"));
        } else if args.archive.is_none() {
            args.archive = Some(arg);
        } else {
            return Err(format!("unexpected extra argument: {arg}"));
        }
    }

    Ok(args)
}

fn resolve_archive_arg(raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if raw == "~" || raw.starts_with("~/") || raw.starts_with("~\\") || path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    }
}

fn wait_for_server(port: u16, server: &std::thread::JoinHandle<()>, timeout: Duration) -> Result<(), String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let deadline = Instant::now() + timeout;
    let request = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );

    while Instant::now() < deadline {
        if server.is_finished() {
            return Err("The local viewer exited before becoming ready.".into());
        }
        if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            if stream.write_all(request.as_bytes()).is_ok() {
                let mut buf = [0u8; 256];
                if let Ok(n) = stream.read(&mut buf) {
                    let head = std::str::from_utf8(&buf[..n]).unwrap_or("");
                    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
                        return Ok(());
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    Err("The local viewer did not start in time.".into())
}

fn show_startup_error(message: &str) {
    #[cfg(target_os = "macos")]
    {
        let escaped = message.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("display alert \"PST Viewer\" message \"{escaped}\" as critical");
        let _ = std::process::Command::new("osascript")
            .args(["-e", &script])
            .output();
    }
    #[cfg(target_os = "windows")]
    {
        let escaped = message.replace('\'', "''");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.MessageBox]::Show('{escaped}', 'PST Viewer', 'OK', 'Error')"
        );
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("zenity")
            .args(["--error", "--title=PST Viewer", &format!("--text={message}")])
            .output();
    }
}

#[cfg(target_os = "macos")]
fn open_archive_via_http(port: u16, path: &Path) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let body = serde_json::json!({ "path": path }).to_string();
    let req = format!(
        "POST /api/open HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 256];
    matches!(stream.read(&mut buf), Ok(n) if n > 0)
}

async fn wait_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };

    if !cfg!(debug_assertions) || args.frozen {
        std::env::set_var("PST_FROZEN", "1");
    }

    if let Some(ref archive) = args.archive {
        let resolved = resolve_archive_arg(archive);
        std::env::set_var("PST_PATH", resolved);
    }

    let std_listener = TcpListener::bind(("127.0.0.1", args.port)).unwrap_or_else(|err| {
        let message = format!("PST Viewer could not bind 127.0.0.1:{}: {err}", args.port);
        eprintln!("{message}");
        if !args.headless {
            show_startup_error(&message);
        }
        std::process::exit(1);
    });
    let port = std_listener
        .local_addr()
        .expect("listener local_addr")
        .port();
    std_listener
        .set_nonblocking(true)
        .expect("set_nonblocking");

    let server_handle = std::thread::Builder::new()
        .name("pst-viewer-http".into())
        .spawn(move || {
            let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
            rt.block_on(async move {
                let listener =
                    tokio::net::TcpListener::from_std(std_listener).expect("tokio TcpListener");
                pst_server::run_with_listener(listener).await;
            });
        })
        .expect("spawn server thread");

    if let Err(err) = wait_for_server(port, &server_handle, Duration::from_secs(10)) {
        let message = format!("PST Viewer could not start: {err}");
        eprintln!("{message}");
        if !args.headless {
            show_startup_error(&message);
        }
        std::process::exit(1);
    }

    let url_str = format!("http://127.0.0.1:{port}");

    if args.headless {
        println!("{url_str}");
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let waiter_tx = done_tx.clone();
        std::thread::spawn(move || {
            let _ = server_handle.join();
            let _ = waiter_tx.send(());
        });
        std::thread::spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                rt.block_on(wait_shutdown_signal());
            }
            let _ = done_tx.send(());
        });
        let _ = done_rx.recv();
        return;
    }

    let app = tauri::Builder::default()
        .setup(move |app| {
            let url = url_str
                .parse()
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{err}")))?;
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::External(url))
                .title("PST Viewer")
                .inner_size(1440.0, 900.0)
                .min_inner_size(900.0, 600.0)
                .build()?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(move |app_handle, event| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Opened { urls } = event {
            let paths: Vec<PathBuf> = urls
                .into_iter()
                .filter_map(|url| url.to_file_path().ok())
                .collect();
            if !paths.is_empty() {
                let handle = app_handle.clone();
                std::thread::spawn(move || {
                    for path in paths {
                        let _ = open_archive_via_http(port, &path);
                    }
                    if let Some(window) = handle.get_webview_window("main") {
                        let _ = window.eval("window.location.reload()");
                        let _ = window.set_focus();
                    }
                });
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (&app_handle, &event);
    });
}
