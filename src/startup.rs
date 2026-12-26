//! Programs started at sign-in: Run keys, Startup folders and Store app tasks.
//!
//! Entries are switched the way Task Manager does it (`StartupApproved`), so the
//! original entry is never deleted and both tools always agree. A copy is also
//! kept in `startup_backup.json`, to restore entries that vanish later.

use crate::config::{self, StartupBackup};
use crate::i18n::t;
use crate::{catalog, ps, win};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use windows_sys::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const STORE: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    UserRun,
    MachineRun,
    MachineRun32,
    UserFolder,
    CommonFolder,
    StoreTask,
    ScheduledTask,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::UserRun => "HKCU Run",
            Source::MachineRun => "HKLM Run",
            Source::MachineRun32 => "HKLM Run (32-bit)",
            Source::UserFolder => t("Dossier Démarrage", "Startup folder"),
            Source::CommonFolder => t("Démarrage commun", "Common Startup"),
            Source::StoreTask => t("Appli du Store", "Store app"),
            Source::ScheduledTask => t("Tâche planifiée", "Scheduled task"),
        }
    }

    pub fn needs_admin(self) -> bool {
        matches!(self, Source::MachineRun | Source::MachineRun32 | Source::CommonFolder | Source::ScheduledTask)
    }

    fn hive(self) -> RegKey {
        RegKey::predef(if self.needs_admin() { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER })
    }

    fn run_key(self) -> Option<&'static str> {
        match self {
            Source::UserRun | Source::MachineRun => Some(RUN),
            Source::MachineRun32 => Some(RUN32),
            _ => None,
        }
    }

    fn folder(self) -> Option<PathBuf> {
        match self {
            Source::UserFolder => win::known_folder(&FOLDERID_Startup),
            Source::CommonFolder => win::known_folder(&FOLDERID_CommonStartup),
            _ => None,
        }
    }

    fn approved_key(self) -> String {
        let leaf = match self {
            Source::MachineRun32 => "Run32",
            Source::UserFolder | Source::CommonFolder => "StartupFolder",
            _ => "Run",
        };
        format!(r"{APPROVED}\{leaf}")
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub source: Source,
    /// Registry value name, file name, or `package\task` for Store apps.
    pub name: String,
    pub command: String,
    pub enabled: bool,
    /// Only the backup is left: the original entry has disappeared.
    pub missing: bool,
    pub clutter: bool,
    /// When a scheduled task runs.
    pub trigger: String,
}

impl Entry {
    fn new(source: Source, name: String, command: String, enabled: bool) -> Self {
        let clutter = catalog::is_clutter(&name) || catalog::is_clutter(&file_stem(&command));
        Self { source, name, command, enabled, missing: false, clutter, trigger: String::new() }
    }

    pub fn id(&self) -> String {
        format!("{:?}|{}", self.source, self.name)
    }

    pub fn title(&self) -> &str {
        match self.source {
            // "Microsoft.ScreenSketch_8wek\SnippingTool": the task is the clearest part.
            Source::StoreTask | Source::ScheduledTask => self.name.rsplit('\\').next().unwrap_or(&self.name),
            _ => self.name.strip_suffix(".lnk").unwrap_or(&self.name),
        }
    }
}

/// Program inside a command line such as `"C:\x y\App.exe" --flag`.
fn program_text(command: &str) -> &str {
    let c = command.trim();
    match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        None => {
            // `find` runs on an ASCII-lowered copy, so byte positions still match.
            let lower = c.to_ascii_lowercase();
            [".exe", ".lnk", ".bat", ".cmd", ".vbs", ".ps1"].iter().filter_map(|e| lower.find(e)).min().map_or(c, |i| &c[..i + 4])
        }
    }
}

pub fn file_stem(command: &str) -> String {
    let program = program_text(command);
    let file = program.rsplit(['\\', '/']).next().unwrap_or(program);
    crate::metrics::process_key(file)
}

/// Full path of the program, when the command line gives one.
pub fn program(command: &str) -> Option<String> {
    let p = win::expand_env(program_text(command)).replace('/', "\\");
    (p.get(1..3) == Some(":\\") && !p.to_lowercase().ends_with(".lnk")).then_some(p)
}

/// Scheduled tasks other than those of Windows itself.
pub fn scheduled_tasks() -> Result<Vec<Entry>, String> {
    #[derive(Deserialize)]
    struct Row {
        n: String,
        p: String,
        on: bool,
        c: String,
        t: String,
    }
    let script = r"$r=@(Get-ScheduledTask | Where-Object { $_.TaskPath -notlike '\Microsoft\*' } | ForEach-Object {
        [pscustomobject]@{ n=$_.TaskName; p=$_.TaskPath; on=($_.State -ne 'Disabled');
        c=[string](($_.Actions | ForEach-Object { ('' + $_.Execute + ' ' + $_.Arguments).Trim() }) -join '; ');
        t=[string](($_.Triggers | ForEach-Object { $_.CimClass.CimClassName -replace 'MSFT_Task','' -replace 'Trigger','' }) -join ', ') } });
        if($r.Count -eq 0){'[]'}else{ConvertTo-Json -InputObject $r -Compress -Depth 2}";
    let rows: Vec<Row> = serde_json::from_str(&ps::run(script, &[])?).map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let mut e = Entry::new(Source::ScheduledTask, format!("{}{}", r.p, r.n), r.c, r.on);
            e.trigger = r.t;
            e
        })
        .collect())
}

fn set_task(name: &str, enabled: bool) -> Result<(), String> {
    let (path, task) = name.rsplit_once('\\').ok_or("?")?;
    let verb = if enabled { "Enable" } else { "Disable" };
    ps::run(
        &format!("{verb}-ScheduledTask -TaskPath $env:RM_P -TaskName $env:RM_N | Out-Null"),
        &[("RM_P", &format!("{path}\\")), ("RM_N", task)],
    )
    .map(drop)
}

pub fn list() -> Vec<Entry> {
    let mut out = Vec::new();
    for source in [Source::UserRun, Source::MachineRun, Source::MachineRun32] {
        if let Some(key) = source.run_key().and_then(|k| source.hive().open_subkey(k).ok()) {
            for name in key.enum_values().filter_map(Result::ok).map(|(n, _)| n) {
                if let Ok(command) = key.get_value::<String, _>(&name) {
                    if !name.is_empty() {
                        out.push(Entry::new(source, name.clone(), command, approved(source, &name)));
                    }
                }
            }
        }
    }
    for source in [Source::UserFolder, Source::CommonFolder] {
        let files = source.folder().and_then(|d| std::fs::read_dir(d).ok());
        for f in files.into_iter().flatten().filter_map(Result::ok) {
            let name = f.file_name().to_string_lossy().into_owned();
            if !name.eq_ignore_ascii_case("desktop.ini") {
                let enabled = approved(source, &name);
                out.push(Entry::new(source, name, f.path().to_string_lossy().into_owned(), enabled));
            }
        }
    }
    store_tasks(&mut out);
    for b in config::load_startup_backup() {
        if !out.iter().any(|e| e.source == b.source && e.name == b.name) {
            let mut e = Entry::new(b.source, b.name, b.command, false);
            e.missing = true;
            out.push(e);
        }
    }
    out
}

fn store_tasks(out: &mut Vec<Entry>) {
    let Ok(root) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(STORE) else {
        return;
    };
    for package in root.enum_keys().filter_map(Result::ok) {
        let Ok(pk) = root.open_subkey(&package) else { continue };
        for task in pk.enum_keys().filter_map(Result::ok) {
            let Ok(tk) = pk.open_subkey(&task) else { continue };
            let is_task = tk.get_raw_value("UserEnabledStartupOnce").is_ok() || tk.get_raw_value("LastDisabledTime").is_ok();
            if let (true, Ok(state)) = (is_task, tk.get_value::<u32, _>("State")) {
                let enabled = state == 2 || state == 4;
                out.push(Entry::new(
                    Source::StoreTask,
                    format!(r"{package}\{task}"),
                    format!("Microsoft Store package {package}"),
                    enabled,
                ));
            }
        }
    }
}

/// No `StartupApproved` record means enabled; otherwise bit 0 means disabled.
fn approved(source: Source, name: &str) -> bool {
    source
        .hive()
        .open_subkey(source.approved_key())
        .and_then(|k| k.get_raw_value(name))
        .map_or(true, |v| v.bytes.first().is_none_or(|b| b & 1 == 0))
}

/// 12 bytes: state, padding, then the FILETIME at which it was disabled.
fn approved_record(enabled: bool, now: SystemTime) -> Vec<u8> {
    let mut b = vec![if enabled { 2 } else { 3 }, 0, 0, 0];
    let stamp = if enabled { 0 } else { filetime(now) };
    b.extend_from_slice(&stamp.to_le_bytes());
    b
}

fn filetime(t: SystemTime) -> u64 {
    let since_1970 = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    (since_1970.as_nanos() / 100) as u64 + 116_444_736_000_000_000
}

fn io_text(e: std::io::Error) -> String {
    match e.raw_os_error() {
        Some(code) => win::error_text(code as u32),
        None => e.to_string(),
    }
}

pub fn set_enabled(e: &Entry, enabled: bool) -> Result<(), String> {
    if e.source == Source::StoreTask {
        return set_store_task(&e.name, enabled);
    }
    if e.source == Source::ScheduledTask {
        return set_task(&e.name, enabled);
    }
    if !enabled {
        backup(e)?;
    }
    let (key, _) = e.source.hive().create_subkey(e.source.approved_key()).map_err(io_text)?;
    let value = RegValue { bytes: approved_record(enabled, SystemTime::now()), vtype: REG_BINARY };
    key.set_raw_value(&e.name, &value).map_err(io_text)?;
    if enabled {
        forget(e)?;
    }
    Ok(())
}

fn set_store_task(name: &str, enabled: bool) -> Result<(), String> {
    let key =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(format!(r"{STORE}\{name}"), KEY_READ | KEY_WRITE).map_err(io_text)?;
    if key.get_value::<u32, _>("State").map_err(io_text)? > 2 {
        return Err(t("Cette entrée est imposée par une stratégie Windows.", "This entry is controlled by a Windows policy.").into());
    }
    key.set_value("State", &(if enabled { 2u32 } else { 1 })).map_err(io_text)?;
    if enabled {
        key.set_value("UserEnabledStartupOnce", &1u32).map_err(io_text)
    } else {
        let secs = filetime(SystemTime::now()) / 10_000_000 - 11_644_473_600;
        key.set_value("LastDisabledTime", &(secs as u32)).map_err(io_text)
    }
}

fn backup_file(e: &Entry) -> PathBuf {
    config::dir().join("startup_files").join(format!("{:?}", e.source)).join(&e.name)
}

fn backup(e: &Entry) -> Result<(), String> {
    let mut expandable = false;
    if let Some(k) = e.source.run_key() {
        let value = e.source.hive().open_subkey(k).and_then(|k| k.get_raw_value(&e.name)).map_err(io_text)?;
        expandable = value.vtype == REG_EXPAND_SZ;
    } else {
        copy(Path::new(&e.command), &backup_file(e))?;
    }
    let mut all = config::load_startup_backup();
    all.retain(|b| b.source != e.source || b.name != e.name);
    all.push(StartupBackup { source: e.source, name: e.name.clone(), command: e.command.clone(), expandable });
    config::save_startup_backup(&all)
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d).map_err(io_text)?;
    }
    std::fs::copy(from, to).map(drop).map_err(io_text)
}

/// Puts back an entry that only survives in the backup, and enables it.
pub fn restore(e: &Entry) -> Result<(), String> {
    if let Some(k) = e.source.run_key() {
        let saved = config::load_startup_backup();
        let expandable = saved.iter().any(|b| b.source == e.source && b.name == e.name && b.expandable);
        let (key, _) = e.source.hive().create_subkey(k).map_err(io_text)?;
        let bytes: Vec<u8> = win::wide(&e.command).iter().flat_map(|u| u.to_le_bytes()).collect();
        let vtype = if expandable { REG_EXPAND_SZ } else { REG_SZ };
        key.set_raw_value(&e.name, &RegValue { bytes, vtype }).map_err(io_text)?;
    } else {
        copy(&backup_file(e), Path::new(&e.command))?;
    }
    set_enabled(e, true)
}

/// Drops the backup of an entry.
pub fn forget(e: &Entry) -> Result<(), String> {
    let mut all = config::load_startup_backup();
    let before = all.len();
    all.retain(|b| b.source != e.source || b.name != e.name);
    if all.len() == before {
        return Ok(());
    }
    config::save_startup_backup(&all)?;
    if e.source.run_key().is_none() {
        let _ = std::fs::remove_file(backup_file(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_names() {
        assert_eq!(file_stem(r#""C:\Program Files\Steam\steam.exe" -silent"#), "steam");
        assert_eq!(file_stem(r"C:\Apps\Docker Desktop.exe --x"), "docker desktop");
        assert_eq!(file_stem(r"%windir%\system32\SecurityHealthSystray.exe"), "securityhealthsystray");
        assert_eq!(program(r"C:\a b\x.exe -y").as_deref(), Some(r"C:\a b\x.exe"));
        assert_eq!(program("powershell.exe -File x"), None);
    }

    #[test]
    fn record_layout() {
        let r = approved_record(false, SystemTime::UNIX_EPOCH);
        assert_eq!((r.len(), r[0]), (12, 3));
        assert_eq!(u64::from_le_bytes(r[4..].try_into().unwrap()), 116_444_736_000_000_000);
        assert_eq!(approved_record(true, SystemTime::now()), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    /// Full cycle on a real registry value: disable, lose the entry, restore.
    #[test]
    fn disable_and_restore() {
        const NAME: &str = "TiyaraSelfTest";
        let find = || list().into_iter().find(|e| e.name == NAME);
        let (run, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN).unwrap();
        run.set_value(NAME, &r"C:\nowhere\test.exe -a").unwrap();
        let e = find().unwrap();
        assert!(e.enabled);
        set_enabled(&e, false).unwrap();
        let e = find().unwrap();
        assert!(!e.enabled && !e.missing);
        run.delete_value(NAME).unwrap();
        let e = find().unwrap();
        assert!(e.missing);
        restore(&e).unwrap();
        let e = find().unwrap();
        assert!(e.enabled && !e.missing && e.command.ends_with("-a"));
        run.delete_value(NAME).unwrap();
        assert!(find().is_none(), "no backup left behind");
    }
}
