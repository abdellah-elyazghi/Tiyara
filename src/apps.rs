//! Closing, ending and starting desktop applications.

use crate::catalog::{self, TrackedApp};
use crate::config::{SavedApp, SavedApps};
use crate::i18n::t;
use crate::metrics::{self, Process};
use crate::tf;
use crate::{security, services, win};
use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

/// Why a process may not be terminated, or `None` if it may.
pub fn kill_refusal(p: &Process, service_pids: &HashSet<u32>) -> Option<&'static str> {
    if p.pid <= 4 || p.pid == std::process::id() || catalog::is_protected(&p.key) {
        Some(t("Protégé : le terminer ferait planter Windows ou l'exposerait.", "Protected: ending it would crash or expose Windows."))
    } else if catalog::is_db_engine(&p.key) {
        Some(t(
            "Moteur de base de données : arrête plutôt son service, pour protéger les données.",
            "Database engine: stop its service instead, to keep the data safe.",
        ))
    } else if service_pids.contains(&p.pid) {
        Some(t("C'est un service Windows : arrête-le dans l'onglet Services.", "This is a Windows service: stop it from the Services tab."))
    } else {
        None
    }
}

pub fn service_pids() -> HashSet<u32> {
    let list = services::list().unwrap_or_default();
    list.iter().map(|s| s.pid).filter(|p| *p != 0).collect()
}

/// Result of an action: what to say, and the RAM it gave back.
pub type Outcome = Result<(String, u64), String>;

/// Terminates every allowed process among those selected, children first.
/// An impostor using a Windows name is not protected by that name.
pub fn kill(select: impl Fn(&Process) -> bool) -> Outcome {
    let service_pids = service_pids();
    let (mut ended, mut freed, mut errors) = (0, 0, Vec::new());
    let list = metrics::list_processes();
    let mut chosen: Vec<&Process> = list.iter().filter(|p| select(p)).collect();
    chosen.sort_by_key(|p| std::cmp::Reverse(p.created));
    for p in chosen {
        let refusal = if catalog::is_protected(&p.key) && security::may_end(p) { None } else { kill_refusal(p, &service_pids) };
        let result = match refusal {
            Some(why) => Err(why.to_owned()),
            None => metrics::terminate(p.pid, p.created),
        };
        match result {
            Err(e) if is_alive(p) => errors.push(format!("PID {}: {e}", p.pid)),
            // Children often end with their parent before their turn comes.
            _ => {
                ended += 1;
                freed += p.private_ws;
            }
        }
    }
    match (ended, errors.first()) {
        (0, None) => Ok((t("Il ne tournait déjà plus.", "It was not running any more.").into(), 0)),
        (n, None) => Ok((tf!("{n} processus terminé(s).", "{n} process(es) ended."), freed)),
        (n, Some(e)) => Err(tf!("{n} terminé(s), {} non. {e}", "{n} ended, {} not. {e}", errors.len())),
    }
}

/// A process and everything it started, found through parent links.
pub fn tree(processes: &[Process], root: u32, created: i64) -> HashSet<(u32, i64)> {
    let mut set = HashSet::new();
    let mut todo: Vec<(u32, i64)> =
        processes.iter().filter(|p| p.pid == root && p.created == created).map(|p| (p.pid, p.created)).collect();
    while let Some(id) = todo.pop() {
        if set.insert(id) {
            // A child older than its parent only reuses the PID of a dead one.
            todo.extend(processes.iter().filter(|p| p.ppid == id.0 && p.created >= id.1 && p.pid != id.0).map(|p| (p.pid, p.created)));
        }
    }
    set
}

fn is_alive(p: &Process) -> bool {
    metrics::list_processes().iter().any(|q| q.pid == p.pid && q.created == p.created)
}

fn running(names: &[&str]) -> Vec<Process> {
    let mut l = metrics::list_processes();
    l.retain(|p| names.contains(&p.key.as_str()));
    l
}

/// Asks an app to close, exactly like clicking the X of each of its windows.
/// With `end_background`, what is left of an app that keeps no unsaved work
/// (tray icon, helper processes) is ended afterwards.
pub fn close(app: &TrackedApp, end_background: bool) -> Outcome {
    let steam = app.key == "steam";
    close_windows(app.names, steam, end_background && app.background_ok)
}

/// Same, for a program known only by its process name.
pub fn close_named(names: &[&str]) -> Outcome {
    close_windows(names, false, false)
}

fn close_windows(names: &[&str], steam: bool, end_background: bool) -> Outcome {
    let before = running(names);
    if before.is_empty() {
        return Ok((t("Déjà fermé.", "Already closed.").into(), 0));
    }
    let size = |l: &[Process]| l.iter().map(|p| p.private_ws).sum::<u64>();
    let done = || Ok((t("Fermé.", "Closed.").into(), size(&before)));
    let mut asked = 0;
    let steam = steam.then(|| before.iter().find_map(|p| metrics::exe_path(p.pid))).flatten();
    if let Some(exe) = steam {
        win::launch(&exe, "-shutdown")?;
        asked = 1;
    } else {
        for window in windows_of(&before.iter().map(|p| p.pid).collect()) {
            asked += i32::from(unsafe { PostMessageW(window as HWND, WM_CLOSE, 0, 0) } != 0);
        }
    }
    let begin = Instant::now();
    while asked > 0 && begin.elapsed() < CLOSE_TIMEOUT {
        std::thread::sleep(Duration::from_millis(400));
        if running(names).is_empty() {
            return done();
        }
    }
    let left = running(names).len();
    if left == 0 {
        return done();
    }
    if end_background {
        return kill(|p| names.contains(&p.key.as_str())).and_then(|_| done());
    }
    Err(if asked == 0 {
        tf!(
            "{left} processus sans fenêtre à fermer. Utilise « Forcer » pour les terminer.",
            "{left} process(es) without any window to close. Use Kill to end them."
        )
    } else {
        tf!("{left} processus encore actifs : une demande d'enregistrement attend peut-être, ou l'appli reste près de l'horloge. Utilise « Forcer » pour la terminer.", "{left} process(es) still running: a save prompt may be waiting, or it stays in the tray. Use Kill to end it.")
    })
}

struct Search<'a> {
    pids: &'a HashSet<u32>,
    found: Vec<isize>,
}

fn windows_of(pids: &HashSet<u32>) -> Vec<isize> {
    unsafe extern "system" fn visit(window: HWND, param: LPARAM) -> BOOL {
        // SAFETY: `param` is the `Search` passed to EnumWindows just below.
        let search = unsafe { &mut *(param as *mut Search) };
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
            if search.pids.contains(&pid) && IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null() {
                search.found.push(window as isize);
            }
        }
        1
    }
    let mut search = Search { pids, found: Vec::new() };
    unsafe { EnumWindows(Some(visit), &raw mut search as LPARAM) };
    search.found
}

/// Where a running app was started from, to start it again later.
pub fn discover(app: &TrackedApp, processes: &[Process]) -> Option<SavedApp> {
    // The first name is the main program; the others are helpers.
    let p = app.names.iter().find_map(|n| processes.iter().find(|p| p.key == *n))?;
    let path = metrics::exe_path(p.pid)?;
    let store = path.to_lowercase().contains(r"\windowsapps\");
    Some(SavedApp { app_id: if store { metrics::app_user_model_id(p.pid) } else { None }, path })
}

pub fn launch(app: &TrackedApp, saved: &SavedApps) -> Result<String, String> {
    let known = saved.get(app.key).cloned().unwrap_or_default();
    if let Some(id) = &known.app_id {
        return launch_store(id);
    }
    // Discord moves to a new folder at each update; only Update.exe stays put.
    let paths = app.paths.iter().map(|p| win::expand_env(p));
    let candidates: Vec<String> =
        if app.key == "discord" { paths.chain([known.path]).collect() } else { std::iter::once(known.path).chain(paths).collect() };
    if let Some(path) = candidates.into_iter().find(|p| !p.is_empty() && Path::new(p).is_file()) {
        let updater = app.key == "discord" && path.to_lowercase().ends_with("update.exe");
        win::launch(&path, if updater { "--processStart Discord.exe" } else { "" })?;
        return Ok(tf!("Lancé : {path}", "Started {path}"));
    }
    match find_in_start_menu(app) {
        Some(id) => launch_store(&id),
        None => Err(tf!(
            "{} est introuvable. Ouvre-le une fois à la main : Tiyara retiendra où il est.",
            "{} was not found. Start it once by hand: Tiyara will remember where it is.",
            app.label
        )),
    }
}

fn launch_store(id: &str) -> Result<String, String> {
    win::launch(&win::system_exe("explorer.exe"), &format!(r"shell:AppsFolder\{id}"))?;
    Ok(t("Lancé depuis le menu Démarrer.", "Started from the Start menu entry.").into())
}

/// Looks an app up by name among the Start menu entries (Store apps included).
fn find_in_start_menu(app: &TrackedApp) -> Option<String> {
    let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; ConvertTo-Json -Compress @(Get-StartApps)";
    let out = Command::new(win::system_exe(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    match_start_app(app, &String::from_utf8_lossy(&out.stdout))
}

fn match_start_app(app: &TrackedApp, json: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct StartApp {
        name: String,
        #[serde(rename = "AppID")]
        app_id: String,
    }
    let list: Vec<StartApp> = serde_json::from_str(json.trim_start_matches('\u{feff}').trim()).ok()?;
    let wanted = [app.label.to_lowercase(), app.names[0].to_owned()];
    let exact = list.iter().find(|a| wanted.contains(&a.name.to_lowercase()));
    let partial = || {
        list.iter().find(|a| {
            let n = a.name.to_lowercase();
            n.split_whitespace().any(|w| wanted.iter().any(|x| x == w)) && !n.contains("uninstall")
        })
    };
    exact.or_else(partial).map(|a| a.app_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals() {
        let p = |pid, key: &str| Process { pid, key: key.into(), ..Default::default() };
        let services = HashSet::from([50]);
        assert!(kill_refusal(&p(4, "system"), &services).is_some());
        assert!(kill_refusal(&p(99, "oracle"), &services).unwrap().contains("service"));
        assert!(kill_refusal(&p(50, "anydesk"), &services).is_some());
        assert!(kill_refusal(&p(std::process::id(), "x"), &services).is_some());
        assert!(kill_refusal(&p(51, "anydesk"), &services).is_none());
    }

    #[test]
    fn trees_follow_real_parents() {
        let p = |pid, ppid, created| Process { pid, ppid, created, ..Default::default() };
        let l = [p(1, 0, 10), p(2, 1, 11), p(3, 2, 12), p(4, 1, 5), p(9, 9, 1)];
        let pids = |r, c| {
            let mut v: Vec<u32> = tree(&l, r, c).into_iter().map(|x| x.0).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(pids(1, 10), [1, 2, 3]);
        assert_eq!(pids(9, 1), [9]);
        assert!(pids(1, 99).is_empty());
    }

    #[test]
    fn start_menu_lookup() {
        let json = r#"[{"Name":"Google Gemini","AppID":"G!1"},{"Name":"WhatsApp","AppID":"W!App"}]"#;
        let find = |k| match_start_app(catalog::app_by_key(k).unwrap(), json);
        assert_eq!(find("whatsapp").as_deref(), Some("W!App"));
        assert_eq!(find("gemini").as_deref(), Some("G!1"));
        assert_eq!(find("steam"), None);
    }
}
