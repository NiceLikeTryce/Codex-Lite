use super::*;

pub const ACTION: u32 = WM_APP + 57;
pub const FINISHED: u32 = WM_APP + 58;
pub const AGY_CONNECTED: u32 = WM_APP + 59;

pub fn install(antigravity: bool) -> std::io::Result<()> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let runtime = paths::data_dir()?.join("runtime");
    let script: Vec<_> = include_str!("install-cli.ps1").encode_utf16().flat_map(u16::to_le_bytes).collect();
    let script = STANDARD.encode(script);
    let status = system_command("WindowsPowerShell/v1.0/powershell.exe")?
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-EncodedCommand"])
        .arg(script)
        .env("CODEXLITE_CLI_RUNTIME", runtime)
        .env("CODEXLITE_CLI_PROVIDER", if antigravity { "antigravity" } else { "codex" })
        .status()?;
    if !status.success() {
        return Err(std::io::Error::other("CLI installation failed. Check your connection and try again."));
    }
    Ok(())
}

fn system_command(relative: &str) -> std::io::Result<std::process::Command> {
    let system = std::env::var_os("SystemRoot").ok_or_else(|| std::io::Error::other("Windows folder is unavailable."))?;
    Ok(hidden(std::path::PathBuf::from(system).join("System32").join(relative)))
}

fn hidden(executable: std::path::PathBuf) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    let mut command = std::process::Command::new(executable);
    command.creation_flags(0x08000000)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

pub fn codex_sign_in() -> std::io::Result<()> {
    let exe = Server::codex_executable()?;
    if !hidden(exe).arg("login").status()?.success() {
        return Err(std::io::Error::other("ChatGPT sign-in failed or expired. Try again."));
    }
    Ok(())
}
