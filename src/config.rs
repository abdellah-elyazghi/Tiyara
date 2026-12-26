//! JSON files under `%APPDATA%\Tiyara`.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn dir() -> PathBuf {
    PathBuf::from(crate::win::expand_env(r"%APPDATA%\Tiyara"))
}

/// Brings over, once, what the versions named RAM Manager had saved.
pub fn migrate() {
    let old = [r"%APPDATA%\RamManagerPro", r"%APPDATA%\ram_manager"].map(|p| PathBuf::from(crate::win::expand_env(p)));
    let Some(old) = old.into_iter().find(|p| p.exists()).filter(|_| !dir().exists()) else { return };
    let copy = |from: &Path, to: &Path| {
        let _ = to.parent().map(std::fs::create_dir_all);
        let _ = std::fs::copy(from, to);
    };
    for f in ["settings.json", "automation_config.json", "workspace_profiles.json", "saved_apps.json", "startup_backup.json"] {
        copy(&old.join(f), &dir().join(f));
    }
    for source in ["UserFolder", "CommonFolder"] {
        let from = old.join("startup_files").join(source);
        for f in std::fs::read_dir(&from).into_iter().flatten().filter_map(Result::ok) {
            copy(&f.path(), &dir().join("startup_files").join(source).join(f.file_name()));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub english: bool,
    pub always_admin: bool,
    pub close_to_tray: bool,
    pub notify: bool,
    pub notify_ram: u32,
    pub notify_commit: u32,
    pub hud: bool,
    pub hud_position: Option<[f32; 2]>,
    pub custom_apps: Vec<CustomApp>,
    pub tray: TrayMetric,
    pub hotkeys: bool,
    /// The welcome window was answered.
    pub welcomed: bool,
}

/// Figure shown near the clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrayMetric {
    #[default]
    Ram,
    Commit,
    Cpu,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            english: false,
            always_admin: true,
            close_to_tray: false,
            notify: true,
            notify_ram: 92,
            notify_commit: 88,
            hud: false,
            hud_position: None,
            custom_apps: Vec::new(),
            tray: TrayMetric::Ram,
            hotkeys: true,
            welcomed: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomApp {
    pub key: String,
    pub label: String,
}

pub fn load_settings() -> Settings {
    load(&dir().join("settings.json")).unwrap_or_default()
}

pub fn save_settings(s: &Settings) -> Result<(), String> {
    save(&dir().join("settings.json"), s)
}

pub fn load_automation() -> crate::automation::Config {
    load(&dir().join("automation_config.json")).unwrap_or_default()
}

pub fn save_automation(c: &crate::automation::Config) -> Result<(), String> {
    save(&dir().join("automation_config.json"), c)
}

/// `None` when the file does not exist or is damaged. A damaged file is kept
/// aside as `.bad` so nothing is lost.
fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(v) => Some(v),
        Err(_) => {
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            None
        }
    }
}

/// Writes to a temporary file first: a crash never leaves a half-written file.
fn save<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(value)?)?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| format!("Could not save {}: {e}", path.display()))
}

/// How to start an application again once it is closed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedApp {
    pub path: String,
    /// Set for Store apps, started through `shell:AppsFolder`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
}

pub type SavedApps = BTreeMap<String, SavedApp>;

pub fn load_apps() -> SavedApps {
    load(&dir().join("saved_apps.json")).unwrap_or_default()
}

pub fn save_apps(apps: &SavedApps) -> Result<(), String> {
    save(&dir().join("saved_apps.json"), apps)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Toggle {
    On,
    Off,
}

/// Anything not listed in a profile is left as it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// Service group key -> wanted state.
    pub services: BTreeMap<String, Toggle>,
    /// App key -> wanted state.
    pub apps: BTreeMap<String, Toggle>,
    /// Set the services this profile stops to Manual, so they stay off after a reboot.
    pub stopped_to_manual: bool,
    /// More services, by keyword, comma separated.
    pub stop_keywords: String,
    pub start_keywords: String,
    /// Program names, comma separated.
    pub eco: String,
    pub normal: String,
    pub close: String,
    pub kill: String,
    pub trim: bool,
    pub purge: bool,
}

pub const DATABASES: [&str; 7] = ["oracle", "sqlserver", "postgres", "mysql", "mongodb", "redis", "neo4j"];

fn toggles(items: &[&str], t: Toggle) -> BTreeMap<String, Toggle> {
    items.iter().map(|k| (k.to_string(), t)).collect()
}

pub fn default_profiles() -> Vec<Profile> {
    let off = |items: &[&str]| toggles(items, Toggle::Off);
    let on = |items: &[&str]| toggles(items, Toggle::On);
    vec![
        Profile {
            name: "Deep Coding".into(),
            services: off(&DATABASES),
            apps: [off(&["steam", "discord", "whatsapp", "gemini"]), on(&["code"])].into_iter().flatten().collect(),
            normal: "code".into(),
            trim: true,
            ..Default::default()
        },
        Profile {
            name: "DB Work".into(),
            services: on(&["oracle", "sqlserver", "postgres"]),
            apps: off(&["steam", "discord", "gemini"]),
            trim: true,
            ..Default::default()
        },
        Profile {
            name: "Gaming".into(),
            services: [off(&DATABASES), off(&["docker"])].into_iter().flatten().collect(),
            apps: off(&["code", "docker", "whatsapp", "gemini"]),
            eco: "firefox, chrome, msedge".into(),
            trim: true,
            purge: true,
            ..Default::default()
        },
        Profile {
            name: "Meeting".into(),
            services: off(&["oracle", "sqlserver"]),
            apps: off(&["steam", "utorrent"]),
            eco: "code, idea64".into(),
            trim: true,
            ..Default::default()
        },
    ]
}

pub fn load_profiles() -> Vec<Profile> {
    let path = dir().join("workspace_profiles.json");
    load(&path).unwrap_or_else(|| {
        let p = default_profiles();
        let _ = save(&path, &p);
        p
    })
}

pub fn save_profiles(p: &[Profile]) -> Result<(), String> {
    save(&dir().join("workspace_profiles.json"), &p)
}

/// Copy of a startup entry, taken before disabling it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartupBackup {
    pub source: crate::startup::Source,
    pub name: String,
    /// Registry command line, or the original file path for Startup folders.
    pub command: String,
    #[serde(default)]
    pub expandable: bool,
}

pub fn load_startup_backup() -> Vec<StartupBackup> {
    load(&dir().join("startup_backup.json")).unwrap_or_default()
}

pub fn save_startup_backup(b: &[StartupBackup]) -> Result<(), String> {
    save(&dir().join("startup_backup.json"), &b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    #[test]
    fn profiles_round_trip_and_keys_exist() {
        let p = default_profiles();
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Profile>>(&text).unwrap(), p);
        for profile in &p {
            for k in profile.services.keys() {
                assert!(catalog::SERVICE_GROUPS.iter().any(|g| g.key == k), "{k}");
            }
            for k in profile.apps.keys() {
                assert!(catalog::app_by_key(k).is_some(), "{k}");
            }
        }
    }

    #[test]
    fn damaged_file_is_kept_aside() {
        let d = std::env::temp_dir().join("rm_cfg_test");
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("x.json");
        std::fs::write(&f, "{oops").unwrap();
        assert!(load::<SavedApps>(&f).is_none());
        assert!(d.join("x.json.bad").exists() && !f.exists());
        save(&f, &SavedApps::new()).unwrap();
        save(&f, &SavedApps::new()).unwrap(); // overwriting works too
        assert!(load::<SavedApps>(&f).is_some());
        std::fs::remove_dir_all(d).unwrap();
    }
}
