//! VPN через официальную программу Cloudflare WARP. В режиме прокси через неё идёт только Qenix,
//! остальные программы компьютера не затрагиваются.

use std::{net::TcpStream, path::PathBuf, process::Command, time::Duration};

/// Порт WARP по умолчанию.
pub const ADDRESS: &str = "127.0.0.1:40000";

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Outcome {
    Ready,
    /// WARP уже работает для всего компьютера, отдельное подключение не нужно.
    WholeSystem,
    Missing,
    Failed,
}

fn program() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ISKRA_WARP") {
        return Some(path.into());
    }
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join("Cloudflare/Cloudflare WARP/warp-cli.exe"))
        .find(|p| p.exists())
}

fn ask(arguments: &[&str]) -> Option<String> {
    let mut command = Command::new(program()?);
    command.args(arguments);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // без чёрного окна консоли
    }
    let output = command.output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn listening() -> bool {
    TcpStream::connect_timeout(&ADDRESS.parse().unwrap(), Duration::from_millis(400)).is_ok()
}

/// Может занять несколько секунд, поэтому вызывается из отдельного потока.
pub fn connect() -> Outcome {
    if program().is_none() {
        return Outcome::Missing;
    }
    let proxy_mode = ask(&["settings"]).is_some_and(|s| s.contains("WarpProxy"));
    let connected = ask(&["status"]).is_some_and(|s| s.contains("Connected"));
    if connected && !proxy_mode {
        return Outcome::WholeSystem;
    }
    if !proxy_mode && ask(&["mode", "proxy"]).is_none() {
        return Outcome::Failed;
    }
    if !connected && ask(&["connect"]).is_none() {
        return Outcome::Failed;
    }
    for _ in 0..30 {
        if listening() {
            return Outcome::Ready;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Outcome::Failed
}

pub fn disconnect() {
    std::thread::spawn(|| ask(&["disconnect"]));
}
