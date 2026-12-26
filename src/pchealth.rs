//! Battery, drives and temperatures.

use crate::{ps, win};
use serde::Deserialize;
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const FIXED: u32 = 3;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub plugged: bool,
    pub charging: bool,
    pub minutes_left: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub letter: char,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

/// What a battery lost since it was new, in mWh.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wear {
    pub design: u64,
    pub full: u64,
    pub cycles: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Disk {
    pub n: String,
    pub h: String,
    /// °C
    pub t: Option<f32>,
    /// % of the write life already used.
    pub w: Option<f32>,
    pub o: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Slow {
    pub wear: Option<Wear>,
    /// Name and °C of the thermal zones declared by the maker.
    pub zones: Vec<(String, f32)>,
    pub disks: Vec<Disk>,
    pub time: String,
}

/// `None` on a desktop PC.
pub fn battery() -> Option<Battery> {
    unsafe {
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        // Flag 128: no battery. 255: unknown.
        if GetSystemPowerStatus(&mut s) == 0 || s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 {
            return None;
        }
        Some(Battery {
            percent: s.BatteryLifePercent,
            plugged: s.ACLineStatus == 1,
            charging: s.BatteryFlag & 8 != 0,
            minutes_left: (s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime / 60),
        })
    }
}

pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask >> i & 1 == 1)
        .filter_map(|(_, letter)| unsafe {
            let root = win::wide(&format!("{letter}:\\"));
            if GetDriveTypeW(root.as_ptr()) != FIXED {
                return None;
            }
            let (mut available, mut total) = (0, 0);
            if GetDiskFreeSpaceExW(root.as_ptr(), &mut available, &mut total, std::ptr::null_mut()) == 0 || total == 0 {
                return None;
            }
            let mut name = [0u16; 64];
            let none = std::ptr::null_mut();
            GetVolumeInformationW(root.as_ptr(), name.as_mut_ptr(), 64, none, none, none, std::ptr::null_mut(), 0);
            Some(Drive { letter, label: win::from_wide_ptr(name.as_ptr()), total, free: available })
        })
        .collect()
}

/// The figures that take a few seconds.
pub fn slow() -> Slow {
    let mut out = Slow { time: crate::metrics::clock(), ..Default::default() };
    if battery().is_some() {
        out.wear = battery_report();
    }
    // Zones need administrator rights, and many laptops declare none.
    let script = "$z=@(try{Get-CimInstance -Namespace root/wmi -ClassName MSAcpi_ThermalZoneTemperature|ForEach-Object{\
        [pscustomobject]@{n=[string]$_.InstanceName;c=[double]$_.CurrentTemperature/10-273.15}}}catch{});\
        $d=@(try{Get-PhysicalDisk|ForEach-Object{$r=$null;try{$r=$_|Get-StorageReliabilityCounter}catch{};\
        [pscustomobject]@{n=[string]$_.FriendlyName;h=[string]$_.HealthStatus;t=$r.Temperature;w=$r.Wear;o=$r.PowerOnHours}}}catch{});\
        ConvertTo-Json -InputObject ([pscustomobject]@{z=$z;d=$d}) -Compress -Depth 4";
    if let Ok(text) = ps::run(script, &[]) {
        (out.zones, out.disks) = parse(&text);
    }
    out
}

fn parse(text: &str) -> (Vec<(String, f32)>, Vec<Disk>) {
    #[derive(Deserialize)]
    struct Zone {
        n: String,
        c: f32,
    }
    #[derive(Deserialize)]
    struct All {
        z: Vec<Zone>,
        d: Vec<Disk>,
    }
    let Ok(all) = serde_json::from_str::<All>(text) else { return Default::default() };
    // Some makers report a constant or absurd value.
    let sane = |c: &f32| (5.0..=120.0).contains(c);
    let zones = all
        .z
        .into_iter()
        .filter(|z| sane(&z.c))
        .map(|z| (z.n.rsplit('\\').next().unwrap_or("").trim_end_matches("_0").to_owned(), z.c))
        .collect();
    let disks = all
        .d
        .into_iter()
        .map(|mut d| {
            d.t = d.t.filter(sane);
            d.o = d.o.filter(|h| *h > 0);
            d
        })
        .collect();
    (zones, disks)
}

fn battery_report() -> Option<Wear> {
    let file = std::env::temp_dir().join(format!("tiyara_battery_{}.xml", std::process::id()));
    let ok = Command::new(win::system_exe(r"System32\powercfg.exe"))
        .args(["/batteryreport", "/xml", "/output"])
        .arg(&file)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success());
    let text = std::fs::read(&file).ok().filter(|_| ok);
    let _ = std::fs::remove_file(&file);
    wear(&String::from_utf8_lossy(&text?))
}

/// First installed battery of a `powercfg` report.
fn wear(xml: &str) -> Option<Wear> {
    let battery = xml.split("<Battery>").nth(1)?.split("</Battery>").next()?;
    let value = |tag: &str| -> Option<u64> { battery.split(&format!("<{tag}>")).nth(1)?.split('<').next()?.trim().parse().ok() };
    let w = Wear { design: value("DesignCapacity")?, full: value("FullChargeCapacity")?, cycles: value("CycleCount").unwrap_or(0) };
    (w.design > 0 && w.full > 0).then_some(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_xml() {
        let xml = "<BatteryReport><Batteries><Battery><Id>HP</Id><DesignCapacity>41040</DesignCapacity><FullChargeCapacity>30780</FullChargeCapacity><CycleCount>312</CycleCount></Battery></Batteries></BatteryReport>";
        assert_eq!(wear(xml), Some(Wear { design: 41040, full: 30780, cycles: 312 }));
        assert_eq!(wear("<Batteries></Batteries>"), None);
    }

    #[test]
    fn sensors() {
        let (z, d) = parse(
            r#"{"z":[{"n":"ACPI\\ThermalZone\\CPUZ_0","c":61.05},{"n":"X","c":-273.15}],"d":[{"n":"SSD","h":"Healthy","t":41,"w":3,"o":null},{"n":"USB","h":"Healthy","t":0,"w":null,"o":0}]}"#,
        );
        assert_eq!(z, [("CPUZ".to_owned(), 61.05)]);
        assert_eq!((d[0].t, d[0].w, d[1].t, d[1].o), (Some(41.0), Some(3.0), None, None));
        assert!(!drives().is_empty());
    }
}
