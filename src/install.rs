//! Permanent install and start with Windows.
//!
//! Starting elevated without a prompt takes a scheduled task with the highest
//! rights. Such a task must not point at a file any program can replace, or
//! malware could borrow its rights: Tiyara is first copied to Program Files,
//! where only administrators can write.

use crate::i18n::t;
use crate::{ps, win};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const TASK: &str = "Tiyara";
/// Start hidden, near the clock.
pub const TRAY: &str = "--tray";

pub fn path() -> PathBuf {
    PathBuf::from(win::expand_env(r"%ProgramFiles%\Tiyara\Tiyara.exe"))
}

fn schtasks(args: &[&str]) -> bool {
    Command::new(win::system_exe(r"System32\schtasks.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success())
}

pub fn enabled() -> bool {
    path().is_file() && schtasks(&["/query", "/tn", TASK])
}

/// Starts the installed copy, elevated, without any prompt.
pub fn run_task() -> bool {
    schtasks(&["/run", "/tn", TASK])
}

fn same_file(a: &Path, b: &Path) -> bool {
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    size(a).is_some() && size(a) == size(b) && std::fs::read(a).ok() == std::fs::read(b).ok()
}

/// True when the running program is not the installed version.
pub fn outdated() -> bool {
    std::env::current_exe().is_ok_and(|me| !same_file(&me, &path()))
}

/// Copies the running program to Program Files. Needs administrator rights.
pub fn copy() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let to = path();
    if same_file(&me, &to) {
        return Ok(());
    }
    let work = || -> std::io::Result<()> {
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d)?;
        }
        // A running program cannot be overwritten, but it can be renamed.
        let old = to.with_extension("old");
        let _ = std::fs::remove_file(&old);
        if to.exists() {
            std::fs::rename(&to, &old)?;
        }
        std::fs::copy(&me, &to)?;
        let _ = std::fs::remove_file(&old);
        Ok(())
    };
    work().map_err(|e| format!("{}: {e}", to.display()))
}

pub fn enable() -> Result<String, String> {
    if !win::is_elevated() {
        return Err(t("Passe d'abord Tiyara en administrateur.", "Relaunch Tiyara as administrator first.").into());
    }
    copy()?;
    let script = "$u=[Security.Principal.WindowsIdentity]::GetCurrent().Name;\
        $a=New-ScheduledTaskAction -Execute ('\"'+$env:RM_EXE+'\"') -Argument $env:RM_ARG;\
        $t=New-ScheduledTaskTrigger -AtLogOn -User $u;\
        $p=New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Highest;\
        $s=New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero);\
        Register-ScheduledTask -TaskName $env:RM_TASK -Action $a -Trigger $t -Principal $p -Settings $s -Force | Out-Null";
    ps::run(script, &[("RM_EXE", &path().to_string_lossy()), ("RM_ARG", TRAY), ("RM_TASK", TASK)])?;
    Ok(t("Tiyara démarrera avec Windows, près de l'horloge.", "Tiyara will start with Windows, near the clock.").into())
}

pub fn disable() -> Result<String, String> {
    ps::run("Unregister-ScheduledTask -TaskName $env:RM_TASK -Confirm:$false", &[("RM_TASK", TASK)])?;
    Ok(t("Tiyara ne démarre plus avec Windows.", "Tiyara no longer starts with Windows.").into())
}
