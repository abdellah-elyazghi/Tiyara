//! Disk cleaning. Everything is listed with its size first; nothing is removed
//! without the user ticking it.

use crate::i18n::t;
use crate::{fileinfo, win};
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const REPARSE_POINT: u32 = 0x400;
/// Temporary files younger than this may still be in use.
const TEMP_AGE: Duration = Duration::from_secs(86_400);
const DEPTH: u32 = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Temp,
    NodeModules,
    DockerImages,
    DockerCache,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub path: PathBuf,
    pub name: String,
    pub note: String,
    pub bytes: u64,
}

impl Item {
    pub fn id(&self) -> String {
        format!("{:?}|{}", self.kind, self.path.display())
    }
}

/// A link or junction: never followed, it may lead anywhere.
fn is_link(m: &std::fs::Metadata) -> bool {
    m.file_attributes() & REPARSE_POINT != 0
}

fn size(dir: &Path) -> u64 {
    let Ok(l) = std::fs::read_dir(dir) else { return 0 };
    l.filter_map(Result::ok)
        .filter_map(|e| e.metadata().ok().map(|m| (e, m)))
        .map(|(e, m)| match () {
            () if is_link(&m) => 0,
            () if m.is_dir() => size(&e.path()),
            () => m.file_size(),
        })
        .sum()
}

/// Old temporary files: measured, or removed when `delete` is set.
fn temp(dir: &Path, limit: SystemTime, delete: bool) -> u64 {
    let Ok(l) = std::fs::read_dir(dir) else { return 0 };
    let mut total = 0;
    for e in l.filter_map(Result::ok) {
        let Ok(m) = e.metadata() else { continue };
        if is_link(&m) {
            continue;
        }
        let path = e.path();
        if m.is_dir() {
            total += temp(&path, limit, delete);
            if delete && m.modified().is_ok_and(|t| t < limit) {
                // Only succeeds on an empty folder.
                let _ = std::fs::remove_dir(&path);
            }
        } else if m.modified().is_ok_and(|t| t < limit) && (!delete || std::fs::remove_file(&path).is_ok()) {
            total += m.file_size();
        }
    }
    total
}

fn temp_dirs() -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = [r"%LOCALAPPDATA%\Temp", r"%SystemRoot%\Temp"].iter().map(|p| PathBuf::from(win::expand_env(p))).collect();
    l.retain(|p| p.is_dir());
    l
}

fn find_modules(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(l) = std::fs::read_dir(dir) else { return };
    for e in l.filter_map(Result::ok) {
        let Ok(m) = e.metadata() else { continue };
        if !m.is_dir() || is_link(&m) {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name == "node_modules" {
            // Without package.json next to it, it could not be rebuilt.
            if dir.join("package.json").is_file() {
                out.push(e.path());
            }
        } else if depth > 0 && !name.starts_with('.') && name != "appdata" && name != "$recycle.bin" {
            find_modules(&e.path(), depth - 1, out);
        }
    }
}

pub fn scan(progress: impl Fn(String)) -> Vec<Item> {
    let mut out = Vec::new();
    let limit = SystemTime::now() - TEMP_AGE;
    for path in temp_dirs() {
        progress(t("Fichiers temporaires...", "Temporary files...").into());
        let windows = path.to_string_lossy().to_lowercase().contains(r"\windows\");
        out.push(Item {
            kind: Kind::Temp,
            bytes: temp(&path, limit, false),
            name: if windows {
                t("Temporaires de Windows", "Windows temporary files")
            } else {
                t("Temporaires de tes applis", "Your apps' temporary files")
            }
            .into(),
            note: t("Plus vieux que 24 h ; ceux en cours d'utilisation sont gardés.", "Older than 24 h; files in use are kept.").into(),
            path,
        });
    }
    progress(t("Recherche des node_modules...", "Looking for node_modules...").into());
    let mut modules = Vec::new();
    find_modules(Path::new(&win::expand_env("%USERPROFILE%")), DEPTH, &mut modules);
    for path in modules {
        let project = path.parent().unwrap_or(&path);
        let name = project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        progress(name.clone());
        let date = std::fs::metadata(project.join("package.json")).and_then(|m| m.modified()).map(fileinfo::date).unwrap_or_default();
        let date = date.get(..10).unwrap_or("").to_owned();
        out.push(Item {
            kind: Kind::NodeModules,
            bytes: size(&path),
            name,
            note: crate::tf!("package.json du {date} ; se recrée avec npm install.", "package.json from {date}; npm install rebuilds it."),
            path,
        });
    }
    progress("Docker...".into());
    out.extend(docker_usage());
    out.retain(|i| i.bytes > 1 << 20);
    out.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    out
}

fn docker(args: &[&str]) -> Result<String, String> {
    let o = Command::new("docker")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| t("Docker n'est pas installé.", "Docker is not installed.").to_owned())?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().chars().take(200).collect())
    }
}

fn docker_usage() -> Vec<Item> {
    docker(&["system", "df", "--format", "{{json .}}"]).map(|s| parse_usage(&s)).unwrap_or_default()
}

fn parse_usage(text: &str) -> Vec<Item> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Row {
        r#type: String,
        reclaimable: String,
    }
    let rows = text.lines().filter_map(|l| serde_json::from_str::<Row>(l).ok());
    rows.filter_map(|r| {
        let (kind, name, note) = match r.r#type.as_str() {
            "Images" => (
                Kind::DockerImages,
                t("Images Docker inutilisées", "Unused Docker images"),
                t(
                    "Images sans conteneur ; Docker les retélécharge si besoin.",
                    "Images without a container; Docker downloads them again if needed.",
                ),
            ),
            "Build Cache" => (
                Kind::DockerCache,
                t("Cache de compilation Docker", "Docker build cache"),
                t("Le prochain build sera plus lent.", "The next build will be slower."),
            ),
            _ => return None,
        };
        Some(Item { kind, path: PathBuf::from("docker"), name: name.into(), note: note.into(), bytes: docker_bytes(&r.reclaimable) })
    })
    .collect()
}

/// `"1.2GB (80%)"` -> bytes. Docker counts in powers of 1000.
fn docker_bytes(s: &str) -> u64 {
    let s = s.split_whitespace().next().unwrap_or("");
    let digits = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = match &s[digits.len()..] {
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => 1.0,
    };
    (digits.parse::<f64>().unwrap_or(0.0) * unit) as u64
}

/// Removes one item; returns the space given back.
pub fn clean(i: &Item) -> Result<u64, String> {
    match i.kind {
        Kind::Temp => {
            // The path is checked again: only the two known folders are allowed.
            if !temp_dirs().contains(&i.path) {
                return Err("?".into());
            }
            Ok(temp(&i.path, SystemTime::now() - TEMP_AGE, true))
        }
        Kind::NodeModules => {
            let m = std::fs::symlink_metadata(&i.path).map_err(|e| e.to_string())?;
            let named = i.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("node_modules"));
            let rebuildable = i.path.parent().is_some_and(|p| p.join("package.json").is_file());
            if !named || !rebuildable || is_link(&m) {
                return Err(t("Ce dossier a changé depuis l'analyse.", "This folder changed since the scan.").into());
            }
            std::fs::remove_dir_all(&i.path).map(|()| i.bytes).map_err(|e| {
                crate::tf!("{e} Un programme l'utilise peut-être (serveur, VS Code).", "{e} A program may be using it (server, VS Code).")
            })
        }
        Kind::DockerImages | Kind::DockerCache => {
            let args: &[&str] = if i.kind == Kind::DockerImages { &["image", "prune", "-a", "-f"] } else { &["builder", "prune", "-f"] };
            docker(args).map(|_| i.bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_output() {
        let l = parse_usage("{\"Active\":\"1\",\"Reclaimable\":\"1.5GB (80%)\",\"Size\":\"2GB\",\"Type\":\"Images\"}\n{\"Reclaimable\":\"0B\",\"Type\":\"Containers\"}\n{\"Reclaimable\":\"300.5MB\",\"Type\":\"Build Cache\"}\n");
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].bytes, l[1].bytes), (1_500_000_000, 300_500_000));
    }

    #[test]
    fn modules_need_a_project() {
        let root = std::env::temp_dir().join("ty_clean");
        let _ = std::fs::remove_dir_all(&root);
        for d in [r"app\node_modules\x\node_modules", r"orphan\node_modules", r".hidden\node_modules"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join(r"app\package.json"), "{}").unwrap();
        std::fs::write(root.join(r"app\index.js"), "keep").unwrap();
        std::fs::write(root.join(r"app\node_modules\x\a.js"), vec![0; 5000]).unwrap();
        let mut l = Vec::new();
        find_modules(&root, DEPTH, &mut l);
        assert_eq!(l, [root.join(r"app\node_modules")]);
        let item = |path: PathBuf| Item { kind: Kind::NodeModules, bytes: size(&path), path, name: String::new(), note: String::new() };
        assert!(clean(&item(root.join("app"))).is_err(), "not a node_modules folder");
        assert!(clean(&item(root.join(r"orphan\node_modules"))).is_err());
        assert_eq!(clean(&item(l.remove(0))), Ok(5000));
        assert!(root.join(r"app\index.js").exists() && !root.join(r"app\node_modules").exists());
        assert!(clean(&Item { kind: Kind::Temp, ..item(root.clone()) }).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn young_temporary_files_stay() {
        let root = std::env::temp_dir().join("ty_temp");
        std::fs::create_dir_all(root.join("d")).unwrap();
        std::fs::write(root.join(r"d\a.tmp"), "1234").unwrap();
        assert_eq!(temp(&root, SystemTime::now() - TEMP_AGE, true), 0);
        assert!(root.join(r"d\a.tmp").exists());
        assert_eq!(temp(&root, SystemTime::now() + TEMP_AGE, true), 4);
        assert!(!root.join("d").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
