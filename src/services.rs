//! Windows services through the Service Control Manager. Services are only ever
//! asked to stop; their processes are never terminated.

use crate::catalog::{self, ServiceGroup};
use crate::i18n::t;
use crate::metrics::Process;
use crate::win::{self, from_wide_ptr, wide};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Services::*;

const STOP_TIMEOUT: Duration = Duration::from_secs(180);
const START_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Stopped,
    Running,
    Paused,
    /// Starting, stopping, pausing...
    Pending,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Stopped => t("Arrêté", "Stopped"),
            State::Running => t("En marche", "Running"),
            State::Paused => t("En pause", "Paused"),
            State::Pending => t("En cours...", "Changing..."),
        }
    }

    fn from_raw(v: u32) -> Self {
        match v {
            SERVICE_STOPPED => State::Stopped,
            SERVICE_RUNNING => State::Running,
            SERVICE_PAUSED => State::Paused,
            _ => State::Pending,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartMode {
    Auto,
    Manual,
    Disabled,
    Unknown,
}

impl StartMode {
    pub fn label(self) -> &'static str {
        match self {
            StartMode::Auto => t("Auto", "Auto"),
            StartMode::Manual => t("Manuel", "Manual"),
            StartMode::Disabled => t("Désactivé", "Disabled"),
            StartMode::Unknown => "?",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub state: State,
    pub mode: StartMode,
    pub pid: u32,
    /// The host process also runs other services (shared svchost).
    pub shared: bool,
    pub ws: u64,
    pub private_ws: u64,
    pub commit: u64,
    pub group: Option<&'static ServiceGroup>,
}

struct Sc(SC_HANDLE);

impl Drop for Sc {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn check(h: SC_HANDLE) -> Result<Sc, String> {
    if h.is_null() {
        Err(win::last_error())
    } else {
        Ok(Sc(h))
    }
}

fn manager(access: u32) -> Result<Sc, String> {
    check(unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), access) })
}

fn open(m: &Sc, name: &str, access: u32) -> Result<Sc, String> {
    check(unsafe { OpenServiceW(m.0, wide(name).as_ptr(), access) })
}

/// All Win32 services with state and PID. Start modes are filled separately.
pub fn list() -> Result<Vec<Service>, String> {
    let m = manager(SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut buf = vec![0u64; 32 * 1024];
    let mut resume = 0;
    let mut out = Vec::with_capacity(300);
    loop {
        let (mut needed, mut count) = (0, 0);
        let ok = unsafe {
            EnumServicesStatusExW(
                m.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut needed,
                &mut count,
                &mut resume,
                std::ptr::null(),
            )
        };
        let more = ok == 0 && unsafe { GetLastError() } == ERROR_MORE_DATA;
        if ok == 0 && !more {
            return Err(win::last_error());
        }
        // SAFETY: the SCM wrote `count` records at the start of the buffer.
        let rows = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize) };
        for r in rows {
            let name = unsafe { from_wide_ptr(r.lpServiceName) };
            out.push(Service {
                display: unsafe { from_wide_ptr(r.lpDisplayName) },
                state: State::from_raw(r.ServiceStatusProcess.dwCurrentState),
                mode: StartMode::Unknown,
                pid: r.ServiceStatusProcess.dwProcessId,
                shared: false,
                ws: 0,
                private_ws: 0,
                commit: 0,
                group: catalog::service_group(&name),
                name,
            });
        }
        if !more {
            break;
        }
        if count == 0 {
            buf.resize(buf.len() + (needed as usize).div_ceil(8), 0);
        }
    }
    out.sort_by_cached_key(|s| s.name.to_lowercase());
    Ok(out)
}

pub fn start_modes<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<String, StartMode> {
    let Ok(m) = manager(SC_MANAGER_CONNECT) else {
        return HashMap::new();
    };
    names.map(|n| (n.to_owned(), start_mode(&m, n).unwrap_or(StartMode::Unknown))).collect()
}

fn start_mode(m: &Sc, name: &str) -> Result<StartMode, String> {
    let s = open(m, name, SERVICE_QUERY_CONFIG)?;
    let mut buf = [0u64; 1024];
    let mut needed = 0;
    let ok = unsafe { QueryServiceConfigW(s.0, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut needed) };
    if ok == 0 {
        return Err(win::last_error());
    }
    let config = unsafe { &*buf.as_ptr().cast::<QUERY_SERVICE_CONFIGW>() };
    Ok(match config.dwStartType {
        SERVICE_AUTO_START => StartMode::Auto,
        SERVICE_DEMAND_START => StartMode::Manual,
        SERVICE_DISABLED => StartMode::Disabled,
        _ => StartMode::Unknown,
    })
}

/// Adds live memory. A service that owns its process also gets its child
/// processes: PostgreSQL's service is `pg_ctl`, the memory is in its children.
pub fn attach_memory(services: &mut [Service], processes: &[Process]) {
    let by_pid: HashMap<u32, &Process> = processes.iter().map(|p| (p.pid, p)).collect();
    let mut children: HashMap<u32, Vec<&Process>> = HashMap::new();
    for p in processes {
        // A parent younger than its child is a recycled PID, not the real parent.
        if by_pid.get(&p.ppid).is_some_and(|parent| parent.created <= p.created) {
            children.entry(p.ppid).or_default().push(p);
        }
    }
    let mut uses: HashMap<u32, u32> = HashMap::new();
    for s in services.iter().filter(|s| s.pid != 0) {
        *uses.entry(s.pid).or_default() += 1;
    }
    for s in services.iter_mut() {
        let Some(root) = by_pid.get(&s.pid).filter(|_| s.pid != 0) else {
            continue;
        };
        s.shared = uses[&s.pid] > 1;
        let mut todo = vec![*root];
        let mut seen = HashSet::from([root.pid]);
        while let Some(p) = todo.pop() {
            s.ws += p.ws;
            s.private_ws += p.private_ws;
            s.commit += p.commit;
            if root.key != "svchost" {
                todo.extend(children.get(&p.pid).into_iter().flatten().filter(|c| seen.insert(c.pid)));
            }
        }
    }
}

fn status(s: &Sc) -> Result<SERVICE_STATUS_PROCESS, String> {
    unsafe {
        let mut st: SERVICE_STATUS_PROCESS = std::mem::zeroed();
        let mut needed = 0;
        let size = size_of::<SERVICE_STATUS_PROCESS>() as u32;
        if QueryServiceStatusEx(s.0, SC_STATUS_PROCESS_INFO, (&raw mut st).cast(), size, &mut needed) == 0 {
            return Err(win::last_error());
        }
        Ok(st)
    }
}

fn wait_for(s: &Sc, wanted: u32, timeout: Duration) -> Result<(), String> {
    let begin = Instant::now();
    loop {
        let st = status(s)?;
        if st.dwCurrentState == wanted {
            return Ok(());
        }
        if wanted == SERVICE_RUNNING && st.dwCurrentState == SERVICE_STOPPED {
            return Err(match st.dwWin32ExitCode {
                0 => t("Le service a démarré, puis s'est arrêté tout seul.", "The service started, then stopped by itself.").into(),
                ERROR_SERVICE_SPECIFIC_ERROR => {
                    crate::tf!(
                        "Le service a échoué avec son propre code {}.",
                        "The service failed with its own error {}.",
                        st.dwServiceSpecificExitCode
                    )
                }
                code => win::error_text(code),
            });
        }
        if begin.elapsed() > timeout {
            return Err(crate::tf!(
                "Toujours pas terminé après {} s. Je l'ai laissé faire, sans le forcer : revérifie bientôt.",
                "Still not finished after {} s. It was left alone (never force-killed); check again shortly.",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

pub fn start(name: &str) -> Result<(), String> {
    let m = manager(SC_MANAGER_CONNECT)?;
    let s = open(&m, name, SERVICE_START | SERVICE_QUERY_STATUS)?;
    if unsafe { StartServiceW(s.0, 0, std::ptr::null()) } == 0 {
        let code = unsafe { GetLastError() };
        if code != ERROR_SERVICE_ALREADY_RUNNING {
            return Err(win::error_text(code));
        }
    }
    wait_for(&s, SERVICE_RUNNING, START_TIMEOUT)
}

/// Active services that need `name`, in the order they must be stopped.
fn dependents(s: &Sc) -> Result<Vec<String>, String> {
    let (mut needed, mut count) = (0, 0);
    let mut buf: Vec<u64> = Vec::new();
    loop {
        let ok = unsafe {
            EnumDependentServicesW(s.0, SERVICE_ACTIVE, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut needed, &mut count)
        };
        if ok != 0 {
            break;
        }
        if unsafe { GetLastError() } != ERROR_MORE_DATA {
            return Err(win::last_error());
        }
        buf.resize((needed as usize).div_ceil(8) + 64, 0);
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let rows = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUSW>(), count as usize) };
    Ok(rows.iter().map(|r| unsafe { from_wide_ptr(r.lpServiceName) }).collect())
}

/// Stops a service, after the services that depend on it.
/// Returns the names of the dependents that were stopped too.
pub fn stop(name: &str) -> Result<Vec<String>, String> {
    if catalog::is_protected_service(name) {
        return Err(
            t("Ce service est vital pour Windows : il est protégé.", "This service is essential to Windows and is protected.").into()
        );
    }
    let m = manager(SC_MANAGER_CONNECT)?;
    let access = SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS;
    let s = open(&m, name, access)?;
    let deps = dependents(&s)?;
    if let Some(p) = deps.iter().find(|d| catalog::is_protected_service(d)) {
        return Err(crate::tf!(
            "{p}, vital pour Windows, dépend de ce service.",
            "{p}, which is essential to Windows, depends on this service."
        ));
    }
    for d in &deps {
        let dep = open(&m, d, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
        stop_one(&dep).map_err(|e| format!("{d}: {e}"))?;
    }
    stop_one(&s)?;
    Ok(deps)
}

fn stop_one(s: &Sc) -> Result<(), String> {
    let state = status(s)?.dwCurrentState;
    if state != SERVICE_STOPPED && state != SERVICE_STOP_PENDING {
        let mut st: SERVICE_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut st) } == 0 {
            let code = unsafe { GetLastError() };
            if code != ERROR_SERVICE_NOT_ACTIVE {
                return Err(win::error_text(code));
            }
        }
    }
    wait_for(s, SERVICE_STOPPED, STOP_TIMEOUT)
}

pub fn set_start_mode(name: &str, mode: StartMode) -> Result<(), String> {
    if catalog::is_protected_service(name) {
        return Err(
            t("Ce service est vital pour Windows : il est protégé.", "This service is essential to Windows and is protected.").into()
        );
    }
    let raw = match mode {
        StartMode::Auto => SERVICE_AUTO_START,
        StartMode::Manual => SERVICE_DEMAND_START,
        StartMode::Disabled => SERVICE_DISABLED,
        StartMode::Unknown => return Err("?".into()),
    };
    let m = manager(SC_MANAGER_CONNECT)?;
    let s = open(&m, name, SERVICE_CHANGE_CONFIG)?;
    let none = std::ptr::null();
    let ok = unsafe {
        ChangeServiceConfigW(s.0, SERVICE_NO_CHANGE, raw, SERVICE_NO_CHANGE, none, none, std::ptr::null_mut(), none, none, none, none)
    };
    if ok == 0 {
        Err(win::last_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, ppid: u32, created: i64, key: &str, mb: u64) -> Process {
        Process { pid, ppid, created, key: key.into(), commit: mb, ws: mb, ..Default::default() }
    }

    fn service(name: &str, pid: u32) -> Service {
        Service {
            name: name.into(),
            display: name.into(),
            state: State::Running,
            mode: StartMode::Auto,
            pid,
            shared: false,
            ws: 0,
            private_ws: 0,
            commit: 0,
            group: catalog::service_group(name),
        }
    }

    #[test]
    fn lists_services() {
        let all = list().unwrap();
        assert!(!all.is_empty());
        assert_eq!(start_modes(all.iter().map(|s| s.name.as_str())).len(), all.len());
    }

    #[test]
    fn postgres_counts_children_but_svchost_does_not() {
        let procs = [
            proc(10, 1, 5, "pg_ctl", 1),
            proc(11, 10, 6, "postgres", 20),
            proc(12, 11, 7, "postgres", 30),
            proc(13, 10, 2, "unrelated", 999), // older than its "parent": recycled PID
            proc(20, 1, 5, "svchost", 7),
            proc(21, 20, 6, "dllhost", 100),
        ];
        let mut s = [service("postgresql-x64-16", 10), service("a", 20), service("b", 20)];
        attach_memory(&mut s, &procs);
        assert_eq!(s[0].commit, 51);
        assert_eq!((s[1].commit, s[1].shared), (7, true));
        assert!(!s[0].shared);
    }

    #[test]
    fn protected_services_refused() {
        assert!(stop("RpcSs").is_err());
        assert!(set_start_mode("WinDefend", StartMode::Disabled).is_err());
    }
}
