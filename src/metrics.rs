//! System and per-process figures, read from the same kernel counters as Task Manager.
//!
//! Processes come from one `NtQuerySystemInformation` call. Its `PrivatePageCount`
//! is the counter behind `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage`, but it is also
//! available for service processes (Oracle, SQL Server...) without admin rights,
//! where `GetProcessMemoryInfo` would be refused.

use crate::win::{self, Handle};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows_sys::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows_sys::Win32::System::ProcessStatus::*;
use windows_sys::Win32::System::SystemInformation::*;
use windows_sys::Win32::System::Threading::*;

const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;

#[derive(Clone, Debug, Default)]
pub struct SystemStats {
    pub installed: u64,
    pub total: u64,
    pub available: u64,
    pub commit: u64,
    pub commit_limit: u64,
    pub commit_peak: u64,
    pub pagefile_total: u64,
    pub pagefile_used: u64,
    pub pagefile_peak: u64,
    pub nonpaged: u64,
    pub paged: u64,
    pub cache: u64,
    pub handles: u32,
    pub processes: u32,
    pub threads: u32,
    pub uptime: Duration,
    pub cpu: f32,
}

impl SystemStats {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Process {
    pub pid: u32,
    pub ppid: u32,
    /// Creation time; together with the PID it identifies a process for good.
    pub created: i64,
    pub name: String,
    /// Lower-case name without `.exe`.
    pub key: String,
    pub ws: u64,
    /// Part of the working set not shared with other processes: what really
    /// comes back when the process ends.
    pub private_ws: u64,
    pub commit: u64,
    pub handles: u32,
    pub cpu: f32,
    pub cpu_time: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Group {
    pub key: String,
    pub name: String,
    pub count: usize,
    pub ws: u64,
    pub private_ws: u64,
    pub commit: u64,
    pub handles: u64,
    pub cpu: f32,
    pub category: crate::catalog::Category,
}

pub fn process_key(name: &str) -> String {
    let lower = name.to_lowercase();
    lower.strip_suffix(".exe").map(str::to_owned).unwrap_or(lower)
}

pub fn group(processes: &[Process]) -> Vec<Group> {
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for p in processes {
        let i = *index.entry(&p.key).or_insert_with(|| {
            groups.push(Group { key: p.key.clone(), name: p.name.clone(), ..Default::default() });
            groups.len() - 1
        });
        let g = &mut groups[i];
        g.count += 1;
        g.ws += p.ws;
        g.private_ws += p.private_ws;
        g.commit += p.commit;
        g.handles += u64::from(p.handles);
        g.cpu += p.cpu;
    }
    groups
}

/// Layout of `SYSTEM_PROCESS_INFORMATION` (stable since Windows 7).
#[repr(C)]
struct RawProcess {
    next: u32,
    threads: u32,
    private_ws: i64,
    hard_faults: u32,
    threads_high: u32,
    cycles: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    name: UNICODE_STRING,
    base_priority: i32,
    pid: usize,
    ppid: usize,
    handles: u32,
    session: u32,
    unique_key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_ws: usize,
    ws: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_nonpaged: usize,
    quota_nonpaged: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private_pages: usize,
}

/// One-off list of processes (CPU % left at zero).
pub fn list_processes() -> Vec<Process> {
    read_processes(&mut Vec::new())
}

fn read_processes(buffer: &mut Vec<u64>) -> Vec<Process> {
    if buffer.is_empty() {
        buffer.resize(64 * 1024, 0);
    }
    loop {
        let mut needed = 0;
        let bytes = buffer.len() * 8;
        let status = unsafe { NtQuerySystemInformation(SystemProcessInformation, buffer.as_mut_ptr().cast(), bytes as u32, &mut needed) };
        if status == STATUS_INFO_LENGTH_MISMATCH && bytes < 64 << 20 {
            let wanted = (needed as usize).max(bytes) + 64 * 1024;
            buffer.resize(wanted.div_ceil(8), 0);
            continue;
        }
        if status < 0 {
            return Vec::new();
        }
        break;
    }
    let base = buffer.as_ptr().cast::<u8>();
    let mut out = Vec::with_capacity(300);
    let mut offset = 0;
    loop {
        // SAFETY: the kernel filled the buffer with chained records. Their
        // alignment is not documented, hence the unaligned read.
        let raw = unsafe { base.add(offset).cast::<RawProcess>().read_unaligned() };
        if raw.pid != 0 {
            let name = if raw.name.Buffer.is_null() { "System".to_owned() } else { unsafe { unicode_string(&raw.name) } };
            let ws = raw.ws as u64;
            let commit = match raw.private_pages as u64 {
                0 if ws > 0 => private_usage(raw.pid as u32).unwrap_or(0),
                n => n,
            };
            out.push(Process {
                pid: raw.pid as u32,
                ppid: raw.ppid as u32,
                created: raw.create_time,
                key: process_key(&name),
                name,
                ws,
                private_ws: if raw.private_ws > 0 { raw.private_ws as u64 } else { ws.min(commit) },
                commit,
                handles: raw.handles,
                cpu: 0.0,
                cpu_time: raw.user_time + raw.kernel_time,
            });
        }
        if raw.next == 0 {
            return out;
        }
        offset += raw.next as usize;
    }
}

/// `PrivateUsage` from the documented API, if the kernel list left it empty.
fn private_usage(pid: u32) -> Option<u64> {
    let h = Handle::process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = GetProcessMemoryInfo(h.0, (&raw mut c).cast(), c.cb);
        (ok != 0).then_some(c.PrivateUsage as u64)
    }
}

/// Keeps the previous readings needed to turn CPU times into percentages.
pub struct Sampler {
    buffer: Vec<u64>,
    cpu_times: HashMap<(u32, i64), i64>,
    last: Instant,
    system_times: (u64, u64),
    cores: f64,
    installed: u64,
}

impl Sampler {
    pub fn new() -> Self {
        let mut kb = 0;
        unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) };
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self {
            buffer: Vec::new(),
            cpu_times: HashMap::new(),
            last: Instant::now(),
            system_times: system_times(),
            cores: cores as f64,
            installed: kb * 1024,
        }
    }

    pub fn processes(&mut self) -> Vec<Process> {
        let mut list = read_processes(&mut self.buffer);
        let elapsed = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();
        // CPU times are in units of 100 ns.
        let scale = 100.0 / (elapsed * 1e7 * self.cores);
        for p in &mut list {
            if let Some(before) = self.cpu_times.get(&(p.pid, p.created)) {
                p.cpu = ((p.cpu_time - before).max(0) as f64 * scale).min(100.0) as f32;
            }
        }
        self.cpu_times = list.iter().map(|p| ((p.pid, p.created), p.cpu_time)).collect();
        list
    }

    pub fn system(&mut self) -> SystemStats {
        let mut s = SystemStats { installed: self.installed, ..Default::default() };
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut m) != 0 {
                s.total = m.ullTotalPhys;
                s.available = m.ullAvailPhys;
            }
            let mut p: PERFORMANCE_INFORMATION = std::mem::zeroed();
            p.cb = size_of::<PERFORMANCE_INFORMATION>() as u32;
            if GetPerformanceInfo(&mut p, p.cb) != 0 {
                let page = p.PageSize as u64;
                s.commit = p.CommitTotal as u64 * page;
                s.commit_limit = p.CommitLimit as u64 * page;
                s.commit_peak = p.CommitPeak as u64 * page;
                s.nonpaged = p.KernelNonpaged as u64 * page;
                s.paged = p.KernelPaged as u64 * page;
                s.cache = p.SystemCache as u64 * page;
                s.handles = p.HandleCount;
                s.processes = p.ProcessCount;
                s.threads = p.ThreadCount;
                let mut pages = [0u64; 3];
                EnumPageFilesW(Some(add_page_file), pages.as_mut_ptr().cast());
                s.pagefile_total = pages[0] * page;
                s.pagefile_used = pages[1] * page;
                s.pagefile_peak = pages[2] * page;
            }
            s.uptime = Duration::from_millis(GetTickCount64());
        }
        let now = system_times();
        let idle = now.0.saturating_sub(self.system_times.0) as f32;
        let all = now.1.saturating_sub(self.system_times.1) as f32;
        self.system_times = now;
        if all > 0.0 {
            s.cpu = (100.0 * (1.0 - idle / all)).clamp(0.0, 100.0);
        }
        s
    }
}

unsafe extern "system" fn add_page_file(
    context: *mut core::ffi::c_void,
    info: *mut ENUM_PAGE_FILE_INFORMATION,
    _name: *const u16,
) -> windows_sys::core::BOOL {
    // SAFETY: `context` is the `[u64; 3]` passed to EnumPageFilesW above.
    let (pages, info) = unsafe { (&mut *context.cast::<[u64; 3]>(), &*info) };
    pages[0] += info.TotalSize as u64;
    pages[1] += info.TotalInUse as u64;
    pages[2] += info.PeakUsage as u64;
    1
}

/// (idle, idle + busy) since boot, all cores together.
fn system_times() -> (u64, u64) {
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 3];
    let [idle, kernel, user] = &mut t;
    unsafe { GetSystemTimes(idle, kernel, user) };
    let v = t.map(|f| u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime));
    (v[0], v[1] + v[2])
}

pub fn exe_path(pid: u32) -> Option<String> {
    let h = Handle::process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut buf = vec![0u16; 4096];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

/// Application User Model ID of a Store (packaged) app.
pub fn app_user_model_id(pid: u32) -> Option<String> {
    let h = Handle::process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let r = unsafe { GetApplicationUserModelId(h.0, &mut len, buf.as_mut_ptr()) };
    (r == ERROR_SUCCESS && len > 1).then(|| String::from_utf16_lossy(&buf[..len as usize - 1]))
}

pub fn command_line(pid: u32) -> Result<String, String> {
    let h = Handle::process(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    // UNICODE_STRING header followed by at most 64 KB of text.
    let mut buf = vec![0u64; 9 * 1024];
    let mut len = 0;
    let status = unsafe {
        NtQueryInformationProcess(h.0, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut len)
    };
    if status < 0 {
        return Err(format!("not readable ({status:#x})"));
    }
    // SAFETY: on success the buffer starts with a UNICODE_STRING pointing into itself.
    Ok(unsafe { unicode_string(&*buf.as_ptr().cast()) })
}

/// # Safety
/// `s` must be null or describe readable memory.
unsafe fn unicode_string(s: &UNICODE_STRING) -> String {
    if s.Buffer.is_null() {
        return String::new();
    }
    let len = usize::from(s.Length) / 2;
    let units: Vec<u16> = (0..len).map(|i| unsafe { s.Buffer.add(i).read_unaligned() }).collect();
    String::from_utf16_lossy(&units)
}

/// Ends a process, after checking the PID was not reused in the meantime.
pub fn terminate(pid: u32, created: i64) -> Result<(), String> {
    let h = Handle::process(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [created_now, exited, kernel, user] = &mut t;
    if unsafe { GetProcessTimes(h.0, created_now, exited, kernel, user) } == 0 {
        return Err(win::last_error());
    }
    let now = (u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime)) as i64;
    if now != created {
        return Err(crate::i18n::t("Le processus est déjà terminé.", "The process has already ended.").into());
    }
    if unsafe { TerminateProcess(h.0, 1) } == 0 {
        return Err(win::last_error());
    }
    Ok(())
}

pub fn local_time() -> SYSTEMTIME {
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    }
}

pub fn clock() -> String {
    let t = local_time();
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

pub fn format_bytes(b: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let mb = b as f64 / MB;
    let (gb_unit, mb_unit) = if crate::i18n::english() { ("GB", "MB") } else { ("Go", "Mo") };
    // The non-breaking space keeps the figure and its unit on one line.
    let text = if mb >= 1000.0 {
        format!("{:.2}\u{a0}{gb_unit}", mb / 1024.0)
    } else if mb >= 100.0 || mb < 0.05 {
        format!("{mb:.0}\u{a0}{mb_unit}")
    } else {
        format!("{mb:.1}\u{a0}{mb_unit}")
    };
    if crate::i18n::english() {
        text
    } else {
        text.replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_itself() {
        let mut sampler = Sampler::new();
        let list = sampler.processes();
        let me = list.iter().find(|p| p.pid == std::process::id()).expect("own process");
        assert!(me.ws > 0 && me.created > 0, "{me:?}");
        let documented = private_usage(me.pid).unwrap();
        assert!(me.commit.abs_diff(documented) < 16 << 20, "both counters must agree");
        assert!(exe_path(me.pid).unwrap().to_lowercase().ends_with(".exe"));
        // Wine lacks this query (invalid info class); Windows 8.1+ has it.
        match command_line(me.pid) {
            Ok(c) => assert!(c.contains("tiyara")),
            Err(e) => assert!(e.contains("0xc0000003"), "{e}"),
        }
        let groups = group(&list);
        assert_eq!(groups.iter().map(|g| g.count).sum::<usize>(), list.len());
        let s = sampler.system();
        assert!(s.total > 0 && s.available <= s.total && s.commit_limit > 0);
    }

    #[test]
    fn terminate_checks_identity() {
        let mut child = std::process::Command::new("cmd").args(["/c", "pause"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let p = list_processes().into_iter().find(|p| p.pid == child.id()).unwrap();
        assert!(terminate(p.pid, p.created + 1).is_err());
        assert!(child.try_wait().unwrap().is_none());
        terminate(p.pid, p.created).unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn reads_unicode_strings() {
        let mut text: Vec<u16> = "git status -z -uall|junk".encode_utf16().collect();
        let s = UNICODE_STRING { Length: 38, MaximumLength: 40, Buffer: text.as_mut_ptr() };
        assert_eq!(unsafe { unicode_string(&s) }, "git status -z -uall");
    }

    #[test]
    fn formatting() {
        assert_eq!(format_bytes(1536 << 20), "1,50\u{a0}Go");
        assert_eq!(format_bytes(640 << 20), "640\u{a0}Mo");
        assert_eq!(process_key("Docker Desktop.EXE"), "docker desktop");
        assert_eq!(process_key("WhatsApp.Root.exe"), "whatsapp.root");
    }
}
