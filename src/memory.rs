//! Memory and scheduling controls: trim, Standby purge, eco mode, pause.

use crate::i18n::t;
use crate::metrics;
use crate::win::{self, Handle};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows_sys::Win32::System::SystemInformation::*;
use windows_sys::Win32::System::Threading::*;

const SYSTEM_MEMORY_LIST_INFORMATION: i32 = 80;
const MEMORY_PURGE_STANDBY_LIST: u32 = 4;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSetSystemInformation(class: i32, data: *const core::ffi::c_void, len: u32) -> i32;
    fn NtQuerySystemInformation(class: i32, data: *mut core::ffi::c_void, len: u32, out: *mut u32) -> i32;
    fn NtSuspendProcess(process: HANDLE) -> i32;
    fn NtResumeProcess(process: HANDLE) -> i32;
}

/// `SYSTEM_MEMORY_LIST_INFORMATION`, in pages.
#[repr(C)]
#[derive(Default)]
struct MemoryList {
    zeroed: usize,
    free: usize,
    modified: usize,
    modified_no_write: usize,
    bad: usize,
    standby: [usize; 8],
    repurposed: [usize; 8],
    modified_page_file: usize,
}

pub fn available() -> u64 {
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut m);
        m.ullAvailPhys
    }
}

/// Size of the Standby list: file cache that Windows hands out on demand.
fn standby() -> Option<u64> {
    let mut list = MemoryList::default();
    let mut out = 0;
    let status = unsafe {
        NtQuerySystemInformation(SYSTEM_MEMORY_LIST_INFORMATION, (&raw mut list).cast(), size_of::<MemoryList>() as u32, &mut out)
    };
    (status >= 0).then(|| list.standby.iter().sum::<usize>() as u64 * 4096)
}

/// Pushes unused pages of a process out of RAM. They come back if it needs them.
pub fn trim(pid: u32) -> Result<(), String> {
    let h = Handle::process(pid, PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION)?;
    if unsafe { EmptyWorkingSet(h.0) } == 0 {
        Err(win::last_error())
    } else {
        Ok(())
    }
}

/// Empties the Standby list. Returns the size of the cache dropped.
pub fn purge_standby() -> Result<u64, String> {
    enable_privilege("SeProfileSingleProcessPrivilege")?;
    let before = standby();
    let command = MEMORY_PURGE_STANDBY_LIST;
    let status = unsafe { NtSetSystemInformation(SYSTEM_MEMORY_LIST_INFORMATION, (&raw const command).cast(), size_of::<u32>() as u32) };
    if status < 0 {
        return Err(crate::tf!("Windows a refusé ({:#x}).", "Windows refused ({:#x}).", status));
    }
    Ok(before.unwrap_or(0).saturating_sub(standby().unwrap_or(0)))
}

fn enable_privilege(name: &str) -> Result<(), String> {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            return Err(win::last_error());
        }
        let token = Handle(token);
        let mut p: TOKEN_PRIVILEGES = std::mem::zeroed();
        p.PrivilegeCount = 1;
        p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(std::ptr::null(), win::wide(name).as_ptr(), &mut p.Privileges[0].Luid) == 0 {
            return Err(win::last_error());
        }
        let ok = AdjustTokenPrivileges(token.0, 0, &p, 0, std::ptr::null_mut(), std::ptr::null_mut());
        // It "succeeds" even when the privilege is missing: the error code tells.
        if ok == 0 || GetLastError() == ERROR_NOT_ALL_ASSIGNED {
            return Err(t("Droits administrateur nécessaires.", "Administrator rights are needed.").into());
        }
    }
    Ok(())
}

/// Efficiency mode, like the green leaf of Task Manager: slow cores, low priority.
pub fn set_eco(pid: u32, on: bool) -> Result<(), String> {
    let h = Handle::process(pid, PROCESS_SET_INFORMATION)?;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    unsafe {
        // Older systems ignore throttling; the priority below still applies.
        SetProcessInformation(h.0, ProcessPowerThrottling, (&raw const state).cast(), size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32);
        if SetPriorityClass(h.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }) == 0 {
            return Err(win::last_error());
        }
    }
    Ok(())
}

pub fn set_paused(pid: u32, on: bool) -> Result<(), String> {
    let h = Handle::process(pid, PROCESS_SUSPEND_RESUME)?;
    let status = unsafe {
        if on {
            NtSuspendProcess(h.0)
        } else {
            NtResumeProcess(h.0)
        }
    };
    if status < 0 {
        Err(format!("NTSTATUS {status:#x}"))
    } else {
        Ok(())
    }
}

/// Trims every process accepted by `keep`; returns (processes, RAM regained).
pub fn trim_many(select: impl Fn(&metrics::Process) -> bool) -> (usize, u64) {
    let before = available();
    let done = metrics::list_processes().iter().filter(|p| select(p) && trim(p.pid).is_ok()).count();
    std::thread::sleep(std::time::Duration::from_millis(400));
    (done, available().saturating_sub(before))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_apply_to_a_child() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(trim(pid).is_ok());
        assert!(set_eco(pid, true).is_ok() && set_eco(pid, false).is_ok());
        assert!(set_paused(pid, true).is_ok() && set_paused(pid, false).is_ok());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(size_of::<MemoryList>(), 22 * 8);
    }
}
