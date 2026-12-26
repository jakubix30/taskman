//! Windows quick repair & maintenance tools (`Tools` tab).
//!
//! Reuses the existing interactive `explorer_restart` routine and the
//! `ShellExecuteW("runas")` elevation helper in `process_ops` — no kernel
//! drivers, no new dependencies.

use crate::tools::RepairToolId;
use std::process::Command;

pub fn run(id: RepairToolId) -> Result<String, String> {
    match id {
        RepairToolId::FreeRam => super::process_ops::empty_all_working_sets()
            .map(|(count, freed)| {
                format!(
                    "Trimmed {count} processes (freed {}).",
                    tm_core::format::format_bytes_loc(freed)
                )
            })
            .map_err(|e| format!("Failed to free RAM: {e}")),
        RepairToolId::RestartExplorer => restart_explorer(),
        RepairToolId::IconCacheLight => icon_cache_light(),
        RepairToolId::IconCacheHard => icon_cache_hard(),
        RepairToolId::ResetSpooler => run_elevated_cmd(
            r#"net stop spooler & del /q /f /s "%systemroot%\system32\spool\PRINTERS\*.*" & net start spooler"#,
            "Print Spooler reset requested (administrator prompt).",
        ),
        RepairToolId::RestartSearch => run_elevated_cmd(
            "net stop WSearch & net start WSearch",
            "Windows Search restart requested (administrator prompt).",
        ),
        RepairToolId::RestartFontCache => run_elevated_cmd(
            "net stop FontCache & net start FontCache",
            "Font Cache restart requested (administrator prompt).",
        ),
        RepairToolId::RestartAudio => run_elevated_cmd(
            "net stop audiosrv & net stop AudioEndpointBuilder & net start AudioEndpointBuilder & net start audiosrv",
            "Audio services restart requested (administrator prompt).",
        ),
    }
}

fn restart_explorer() -> Result<String, String> {
    if let Some(pid) = super::explorer_restart::shell_window_owner_pid() {
        super::explorer_restart::restart(pid, None)
            .map(|()| "Windows Explorer restarted.".into())
            .map_err(|e| format!("Failed to restart Explorer: {e}"))
    } else {
        super::process_ops::run_new_task("explorer.exe", false)
            .map(|()| "Started Windows Explorer.".into())
            .map_err(|e| format!("Failed to start Explorer: {e}"))
    }
}

fn icon_cache_light() -> Result<String, String> {
    let status = Command::new("ie4uinit.exe")
        .arg("-show")
        .status()
        .map_err(|e| format!("Failed to run ie4uinit.exe: {e}"))?;
    if status.success() {
        Ok("Icon cache refreshed (ie4uinit.exe -show).".into())
    } else {
        Err(format!("ie4uinit.exe exited with {status}"))
    }
}

fn icon_cache_hard() -> Result<String, String> {
    let script = r#"taskkill /f /im explorer.exe & del /a /q "%localappdata%\IconCache.db" & del /a /f /q "%localappdata%\Microsoft\Windows\Explorer\iconcache*" & start explorer.exe"#;
    Command::new("cmd.exe")
        .args(["/C", script])
        .spawn()
        .map(|_| "Icon cache hard reset started (Explorer will restart).".into())
        .map_err(|e| format!("Failed to reset icon cache: {e}"))
}

fn run_elevated_cmd(script: &str, ok_msg: &str) -> Result<String, String> {
    let cmdline = format!("cmd.exe /C {script}");
    let elevated = !super::process_ops::is_elevated();
    super::process_ops::run_new_task(&cmdline, elevated)
        .map(|()| ok_msg.into())
        .map_err(|e| format!("Failed to launch repair command: {e}"))
}
