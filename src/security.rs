//! Security Inspector: signatures, location and behaviour of what runs, starts
//! with Windows, or appeared recently. It only reads; it is not an antivirus.

use crate::i18n::t;
use crate::metrics::{self, Process};
use crate::startup::{self, Entry};
use crate::{catalog, fileinfo, ports, ps, win};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use windows_sys::Win32::Security::Cryptography::CertGetNameStringW;
use windows_sys::Win32::Security::WinTrust::*;

const DAY: Duration = Duration::from_secs(86_400);
const MAX_FILES: usize = 1500;
pub const AUTO_HASH_LIMIT: u64 = 80 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signature {
    Valid,
    Unsigned,
    Tampered,
    Revoked,
    Expired,
    Untrusted,
    Invalid,
    Missing,
    /// Windows would not let the file be read.
    Unreadable,
}

impl Signature {
    pub fn label(self) -> &'static str {
        match self {
            Signature::Valid => t("VALIDE", "VALID"),
            Signature::Unsigned => t("NON SIGNÉ", "UNSIGNED"),
            Signature::Tampered => t("ALTÉRÉ", "TAMPERED"),
            Signature::Revoked => t("RÉVOQUÉ", "REVOKED"),
            Signature::Expired => t("EXPIRÉ", "EXPIRED"),
            Signature::Untrusted => t("NON APPROUVÉ", "UNTRUSTED"),
            Signature::Invalid => t("INVALIDE", "INVALID"),
            Signature::Missing => t("ABSENT", "MISSING"),
            Signature::Unreadable => t("NON VÉRIFIÉ", "NOT CHECKED"),
        }
    }

    pub fn bad(self) -> bool {
        !matches!(self, Signature::Valid | Signature::Unreadable)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Risk {
    Clean,
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub name: String,
    pub path: String,
    pub pids: Vec<(u32, i64)>,
    pub parent: String,
    pub command: String,
    pub autorun: Option<String>,
    pub recent: bool,
    pub signature: Signature,
    pub publisher: String,
    pub description: String,
    pub score: u32,
    pub reasons: Vec<String>,
    pub remotes: Vec<String>,
    pub size: u64,
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
    /// A Windows program name running from outside the Windows folder.
    pub spoofed: bool,
}

impl Finding {
    pub fn risk(&self) -> Risk {
        match self.score {
            60.. => Risk::High,
            30..=59 => Risk::Medium,
            1..=29 => Risk::Low,
            0 => Risk::Clean,
        }
    }
}

#[derive(Default)]
pub struct Scan {
    pub findings: Vec<Finding>,
    pub time: String,
}

/// Windows program names malware likes to borrow.
static SYSTEM_NAMES: &[&str] = &[
    "svchost",
    "csrss",
    "lsass",
    "explorer",
    "dwm",
    "winlogon",
    "wininit",
    "services",
    "smss",
    "spoolsv",
    "taskhostw",
    "runtimebroker",
    "conhost",
    "sihost",
    "ctfmon",
    "fontdrvhost",
    "lsaiso",
    "dllhost",
    "searchindexer",
];

pub fn is_spoofed(key: &str, path: &str) -> bool {
    let p = path.replace('/', "\\").to_lowercase();
    let windows = win::expand_env("%SystemRoot%").to_lowercase() + "\\";
    SYSTEM_NAMES.contains(&key) && p.contains('\\') && !p.starts_with(&windows)
}

static EXTENSIONS: &[&str] = &["exe", "dll", "scr", "bat", "cmd", "ps1", "vbs", "js", "hta", "pif", "com"];

fn extension(path: &str) -> String {
    Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn double_extension(name: &str) -> bool {
    let parts: Vec<String> = name.to_lowercase().split('.').map(str::to_owned).collect();
    let [.., inner, outer] = parts.as_slice() else { return false };
    ["exe", "scr", "bat", "cmd", "pif", "com", "vbs", "js", "hta"].contains(&outer.as_str())
        && ["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "jpg", "jpeg", "png", "txt", "mp3", "mp4", "zip", "rar"]
            .contains(&inner.as_str())
}

/// Points and reason for a folder any program can write to.
fn risky_folder(path: &str) -> Option<(u32, &'static str)> {
    let p = path.to_lowercase();
    let root = win::expand_env("%ProgramData%").to_lowercase();
    if p.contains(r"\$recycle.bin\") {
        Some((40, t("Se trouve dans la Corbeille", "Sits in the Recycle Bin")))
    } else if p.contains(r"\users\public\") {
        Some((25, t("Se trouve dans le dossier Public", "Sits in the Public folder")))
    } else if p.contains(r"\temp\") {
        Some((20, t("Se trouve dans un dossier temporaire", "Sits in a temporary folder")))
    } else if Path::new(&p).parent().is_some_and(|d| d == Path::new(&root)) {
        Some((20, t("Se trouve à la racine de ProgramData", "Sits at the root of ProgramData")))
    } else if p.contains(r"\downloads\") {
        Some((10, t("Se trouve dans Téléchargements", "Sits in Downloads")))
    } else if p.contains(r"\appdata\") {
        Some((8, t("Se trouve dans AppData", "Sits in AppData")))
    } else {
        None
    }
}

fn suspicious_command(key: &str, command: &str) -> Option<(u32, &'static str)> {
    let c = command.to_lowercase();
    let writable = [r"\temp\", r"\appdata\", r"\users\public\", "http://", "https://"].iter().any(|x| c.contains(x));
    match key {
        "powershell" | "pwsh" | "cmd" => {
            let words: Vec<&str> = c.split_whitespace().collect();
            let encoded = key != "cmd" && words.iter().any(|w| w.len() >= 3 && "-encodedcommand".starts_with(w) || *w == "-ec");
            let hidden = words.windows(2).any(|w| w[0].starts_with("-w") && w[1].starts_with("hid"));
            let loads = ["frombase64string", "downloadstring", "downloadfile", "iex ", "invoke-expression"].iter().any(|x| c.contains(x));
            if encoded || loads {
                Some((40, t("PowerShell encodé ou qui télécharge du code", "PowerShell that is encoded or downloads code")))
            } else if hidden {
                Some((20, t("PowerShell lancé dans une fenêtre cachée", "PowerShell started in a hidden window")))
            } else {
                None
            }
        }
        "mshta" | "certutil" | "bitsadmin" => Some((
            if writable { 45 } else { 25 },
            t("Outil Windows souvent détourné par les virus", "Windows tool often abused by malware"),
        )),
        "wscript" | "cscript" | "rundll32" | "regsvr32" if writable => Some((
            35,
            t("Outil Windows qui exécute un fichier d'un dossier modifiable", "Windows tool running a file from a writable folder"),
        )),
        _ => None,
    }
}

/// Adds up the evidence. Everything it needs is already in the finding.
fn score(f: &mut Finding, now: SystemTime) {
    let key = metrics::process_key(&f.name);
    let mut add = |points: u32, why: String| {
        f.score += points;
        f.reasons.push(format!("+{points}  {why}"));
    };
    if f.spoofed {
        add(
            75,
            t(
                "Porte le nom d'un programme Windows, mais hors du dossier Windows",
                "Uses the name of a Windows program, outside the Windows folder",
            )
            .into(),
        );
    }
    let weight = match f.signature {
        Signature::Tampered => 80,
        Signature::Revoked => 75,
        Signature::Untrusted | Signature::Invalid => 45,
        Signature::Missing if !f.pids.is_empty() => 45,
        Signature::Unsigned => 18,
        Signature::Expired => 15,
        _ => 0,
    };
    if weight > 0 {
        add(weight, format!("{} : {}", t("Signature", "Signature"), f.signature.label()));
    }
    if double_extension(&f.name) {
        add(50, t("Double extension, comme .pdf.exe", "Double extension, like .pdf.exe").into());
    }
    if let Some((p, why)) = suspicious_command(&key, &f.command) {
        add(p, why.into());
    }
    // A trusted signature makes the folder and the network unremarkable.
    if f.signature.bad() {
        let folder = risky_folder(&f.path);
        if let Some((p, why)) = folder {
            add(p, why.into());
        }
        let age = |t: Option<SystemTime>| t.and_then(|t| now.duration_since(t).ok()).is_some_and(|d| d < DAY * 7);
        if folder.is_some() && (age(f.created) || age(f.modified)) {
            add(12, t("Apparu ou modifié depuis moins de 7 jours", "Created or changed less than 7 days ago").into());
        }
        if !f.remotes.is_empty() {
            add(15, t("Connecté à Internet en ce moment", "Connected to the Internet right now").into());
        }
        if f.autorun.is_some() && f.signature != Signature::Missing {
            add(8, t("Se lance avec Windows", "Starts with Windows").into());
        }
    }
    f.score = f.score.min(100);
}

/// Full scan. `progress` receives a short text for the interface.
pub fn scan(entries: &[Entry], recent_files: bool, progress: impl Fn(String)) -> Scan {
    progress(t("Lecture des processus...", "Reading processes...").into());
    let mut map: HashMap<String, Finding> = HashMap::new();
    let processes = metrics::list_processes();
    let by_pid: HashMap<u32, &Process> = processes.iter().map(|p| (p.pid, p)).collect();
    let mut remotes: HashMap<u32, Vec<String>> = HashMap::new();
    for s in ports::list() {
        if let (ports::Scope::External, Some((ip, port))) = (s.scope(), s.remote) {
            remotes.entry(s.pid).or_default().push(format!("{ip}:{port}"));
        }
    }
    for p in processes.iter().filter(|p| p.pid > 4) {
        let Some(path) = metrics::exe_path(p.pid) else { continue };
        let command = metrics::command_line(p.pid).unwrap_or_default();
        // Script hosts are judged on what they run, so each one gets its own line.
        let host = suspicious_command(&p.key, &command).is_some();
        let id = if host { format!("{path}|{}", p.pid) } else { path.clone() }.to_lowercase();
        let f = map.entry(id).or_insert_with(|| finding(&p.name, &path));
        if f.pids.is_empty() {
            f.command = command;
            f.parent = by_pid.get(&p.ppid).map(|q| format!("{} ({})", q.name, q.pid)).unwrap_or_default();
        }
        f.pids.push((p.pid, p.created));
        f.remotes.extend(remotes.remove(&p.pid).unwrap_or_default());
    }
    for e in entries.iter().filter(|e| e.enabled && !e.missing) {
        let Some(path) = startup::program(&e.command) else { continue };
        let f = map.entry(path.to_lowercase()).or_insert_with(|| finding(&file_name(&path), &path));
        f.autorun = Some(format!("{} ({})", e.title(), e.source.label()));
        if f.command.is_empty() {
            f.command.clone_from(&e.command);
        }
    }
    if recent_files {
        progress(t("Recherche des fichiers récents...", "Looking for recent files...").into());
        for path in recent() {
            let p = path.to_string_lossy().into_owned();
            map.entry(p.to_lowercase()).or_insert_with(|| finding(&file_name(&p), &p)).recent = true;
        }
    }
    let mut findings: Vec<Finding> = map.into_values().collect();
    verify(&mut findings, &progress);
    let now = SystemTime::now();
    findings.iter_mut().for_each(|f| score(f, now));
    findings.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Scan { findings, time: metrics::clock() }
}

fn file_name(path: &str) -> String {
    path.rsplit('\\').next().unwrap_or(path).to_owned()
}

fn finding(name: &str, path: &str) -> Finding {
    let meta = std::fs::metadata(path).ok();
    Finding {
        name: name.to_owned(),
        path: path.to_owned(),
        pids: Vec::new(),
        parent: String::new(),
        command: String::new(),
        autorun: None,
        recent: false,
        signature: Signature::Unreadable,
        publisher: String::new(),
        description: fileinfo::description(path).unwrap_or_default(),
        score: 0,
        reasons: Vec::new(),
        remotes: Vec::new(),
        size: meta.as_ref().map_or(0, MetadataExt::file_size),
        created: meta.as_ref().and_then(|m| m.created().ok()),
        modified: meta.as_ref().and_then(|m| m.modified().ok()),
        spoofed: is_spoofed(&metrics::process_key(name), path),
    }
}

/// Programs and scripts changed in the last 14 days where downloads land.
fn recent() -> Vec<PathBuf> {
    let roots = [
        (r"%TEMP%", 4),
        (r"%LOCALAPPDATA%\Temp", 4),
        (r"%USERPROFILE%\Downloads", 4),
        (r"%APPDATA%", 4),
        (r"%ProgramData%", 0),
        (r"%PUBLIC%", 4),
    ];
    let limit = SystemTime::now() - DAY * 14;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (root, depth) in roots {
        let root = PathBuf::from(win::expand_env(root));
        if seen.insert(root.clone()) {
            walk(&root, depth, limit, &mut out);
        }
    }
    out.sort();
    out.dedup();
    out
}

fn walk(dir: &Path, depth: u32, limit: SystemTime, out: &mut Vec<PathBuf>) {
    const REPARSE_POINT: u32 = 0x400;
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.filter_map(Result::ok) {
        if out.len() >= MAX_FILES {
            return;
        }
        // Metadata comes with the listing on Windows: no extra disk access.
        let Ok(m) = e.metadata() else { continue };
        if m.file_attributes() & REPARSE_POINT != 0 {
            continue;
        }
        let path = e.path();
        if m.is_dir() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if depth > 0 && !["node_modules", ".git", "packages", "winsxs"].contains(&name.as_str()) {
                walk(&path, depth - 1, limit, out);
            }
        } else if m.modified().is_ok_and(|t| t > limit) && EXTENSIONS.contains(&extension(&path.to_string_lossy()).as_str()) {
            out.push(path);
        }
    }
}

type SignatureKey = (String, Option<SystemTime>, u64);
static CACHE: Mutex<Option<HashMap<SignatureKey, (Signature, String)>>> = Mutex::new(None);

fn verify(findings: &mut [Finding], progress: &impl Fn(String)) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    let total = findings.len();
    let mut unsigned = Vec::new();
    for (i, f) in findings.iter_mut().enumerate() {
        if i % 20 == 0 {
            progress(crate::tf!("Signatures : {i} / {total}", "Signatures: {i} / {total}"));
        }
        if !Path::new(&f.path).exists() {
            f.signature = Signature::Missing;
            continue;
        }
        if let Some((s, p)) = cache.get(&(f.path.clone(), f.modified, f.size)) {
            (f.signature, f.publisher) = (*s, p.clone());
            continue;
        }
        (f.signature, f.publisher) = authenticode(&f.path);
        if f.signature == Signature::Unsigned {
            unsigned.push(i);
        } else {
            cache.insert((f.path.clone(), f.modified, f.size), (f.signature, f.publisher.clone()));
        }
    }
    // Most Windows files are signed in a separate catalogue, which only
    // Get-AuthenticodeSignature looks up. One call for all of them.
    if unsigned.is_empty() {
        return;
    }
    progress(t("Vérification dans les catalogues Windows...", "Checking the Windows catalogues...").into());
    let paths: Vec<&str> = unsigned.iter().map(|i| findings[*i].path.as_str()).collect();
    let Some(found) = catalogue(&paths) else {
        // Without the catalogues, "unsigned" would be a false alarm for Windows files.
        let windows = win::expand_env("%SystemRoot%").to_lowercase();
        for i in unsigned {
            if findings[i].path.to_lowercase().starts_with(&windows) {
                findings[i].signature = Signature::Unreadable;
            }
        }
        return;
    };
    for i in unsigned {
        let f = &mut findings[i];
        if let Some((s, p)) = found.get(&f.path) {
            (f.signature, f.publisher) = (*s, p.clone());
        }
        cache.insert((f.path.clone(), f.modified, f.size), (f.signature, f.publisher.clone()));
    }
}

fn catalogue(paths: &[&str]) -> Option<HashMap<String, (Signature, String)>> {
    #[derive(serde::Deserialize)]
    struct Row {
        p: String,
        s: i32,
        c: Option<String>,
    }
    let list = std::env::temp_dir().join(format!("rm_sign_{}.json", std::process::id()));
    std::fs::write(&list, serde_json::to_string(paths).ok()?).ok()?;
    let script = "$r=@(foreach($f in (Get-Content -LiteralPath $env:RM_LIST -Raw -Encoding UTF8 | ConvertFrom-Json)){\
        try{$g=Get-AuthenticodeSignature -LiteralPath $f;[pscustomobject]@{p=$f;s=[int]$g.Status;c=$g.SignerCertificate.GetNameInfo('SimpleName',$false)}}\
        catch{try{[pscustomobject]@{p=$f;s=[int]$g.Status;c=$null}}catch{}}});\
        if($r.Count -eq 0){'[]'}else{ConvertTo-Json -InputObject $r -Compress -Depth 2}";
    let out = ps::run(script, &[("RM_LIST", &list.to_string_lossy())]);
    let _ = std::fs::remove_file(&list);
    let rows: Vec<Row> = serde_json::from_str(&out.ok()?).ok()?;
    // System.Management.Automation.SignatureStatus
    Some(
        rows.into_iter()
            .map(|r| {
                let s = match r.s {
                    0 => Signature::Valid,
                    3 => Signature::Tampered,
                    4 => Signature::Untrusted,
                    _ => Signature::Unsigned,
                };
                (r.p, (s, r.c.unwrap_or_default()))
            })
            .collect(),
    )
}

/// Embedded signature, checked offline.
fn authenticode(path: &str) -> (Signature, String) {
    // Revocation comes from the local cache; without one, check the rest only.
    match trust(path, WTD_REVOKE_WHOLECHAIN) {
        (0x8009_2012 | 0x8009_2013 | 0x800B_010E, _) => {
            let (code, who) = trust(path, WTD_REVOKE_NONE);
            (signature(code), who)
        }
        (code, who) => (signature(code), who),
    }
}

fn signature(code: u32) -> Signature {
    match code {
        0 => Signature::Valid,
        0x800B_0100 | 0x800B_0001 | 0x800B_0003 => Signature::Unsigned,
        0x8009_6010 => Signature::Tampered,
        0x800B_010C => Signature::Revoked,
        0x800B_0101 => Signature::Expired,
        0x800B_0109 | 0x800B_010A | 0x800B_0111 | 0x800B_0004 => Signature::Untrusted,
        0x8009_2003 | 0x8007_0005 | 0x8007_0020 => Signature::Unreadable,
        _ => Signature::Invalid,
    }
}

fn trust(path: &str, revocation: u32) -> (u32, String) {
    unsafe {
        let path = win::wide(path);
        let mut file: WINTRUST_FILE_INFO = std::mem::zeroed();
        file.cbStruct = size_of::<WINTRUST_FILE_INFO>() as u32;
        file.pcwszFilePath = path.as_ptr();
        let mut data: WINTRUST_DATA = std::mem::zeroed();
        data.cbStruct = size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = revocation;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous.pFile = &mut file;
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let code = WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) as u32;
        let mut who = String::new();
        let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
        if !provider.is_null() {
            let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
            if !signer.is_null() && !(*signer).pasCertChain.is_null() {
                let mut name = [0u16; 256];
                const SIMPLE_NAME: u32 = 4;
                let n = CertGetNameStringW((*(*signer).pasCertChain).pCert, SIMPLE_NAME, 0, std::ptr::null(), name.as_mut_ptr(), 256);
                who = String::from_utf16_lossy(&name[..(n as usize).saturating_sub(1)]);
            }
        }
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast());
        (code, who)
    }
}

pub fn sha256(path: &str) -> Result<String, String> {
    const SHARE_ALL: u32 = 7;
    let mut file = std::fs::OpenOptions::new().read(true).share_mode(SHARE_ALL).open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match file.read(&mut buf).map_err(|e| e.to_string())? {
            0 => break,
            n => hash.update(&buf[..n]),
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Newest Microsoft Defender command-line scanner.
fn defender() -> Option<PathBuf> {
    let root = win::expand_env(r"%ProgramData%\Microsoft\Windows Defender\Platform");
    let version = |p: &Path| -> Vec<u32> {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        name.split(['.', '-']).filter_map(|n| n.parse().ok()).collect()
    };
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root).ok().into_iter().flatten().filter_map(Result::ok).map(|e| e.path()).collect();
    dirs.sort_by_key(|d| version(d));
    dirs.push(PathBuf::from(win::expand_env(r"%ProgramFiles%\Windows Defender")));
    let newest = dirs.len().saturating_sub(2);
    dirs[newest..].iter().map(|d| d.join("MpCmdRun.exe")).find(|p| p.is_file())
}

/// Scans one file, or the usual places when `file` is `None`.
pub fn defender_scan(file: Option<&str>) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let exe = defender().ok_or(t("Microsoft Defender est introuvable.", "Microsoft Defender was not found."))?;
    let mut c = std::process::Command::new(exe);
    match file {
        Some(f) => c.args(["-Scan", "-ScanType", "3", "-File", f]),
        None => c.args(["-Scan", "-ScanType", "1"]),
    };
    let out = c.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW).output().map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(t("Defender : aucune menace trouvée.", "Defender: no threat found.").into()),
        Some(2) => Err(t(
            "Defender a trouvé une menace, ou n'a pas pu finir. Ouvre Sécurité Windows.",
            "Defender found a threat, or could not finish. Open Windows Security.",
        )
        .into()),
        code => Err(format!("Defender: {code:?}")),
    }
}

/// Text to paste in a forum or a ticket.
pub fn dossier(f: &Finding, hash: Option<&str>) -> String {
    let when = |t: Option<SystemTime>| t.map(fileinfo::date).unwrap_or_default();
    format!(
        "{}\r\nPath: {}\r\nScore: {}/100\r\nSignature: {} {}\r\nDescription: {}\r\nSize: {}\r\nCreated: {}\r\nModified: {}\r\nSHA-256: {}\r\nPID: {}\r\nParent: {}\r\nAutorun: {}\r\nCommand: {}\r\nRemote: {}\r\n{}\r\n",
        f.name, f.path, f.score, f.signature.label(), f.publisher, f.description, metrics::format_bytes(f.size),
        when(f.created), when(f.modified), hash.unwrap_or("-"),
        f.pids.iter().map(|p| p.0.to_string()).collect::<Vec<_>>().join(", "), f.parent,
        f.autorun.as_deref().unwrap_or("-"), f.command, f.remotes.join(", "), f.reasons.join("\r\n"),
    )
}

/// Whether a protected name may still be ended: only when it is an impostor.
pub fn may_end(p: &Process) -> bool {
    p.pid != std::process::id()
        && p.pid > 4
        && (!catalog::is_protected(&p.key) || metrics::exe_path(p.pid).is_some_and(|x| is_spoofed(&p.key, &x)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(name: &str, path: &str, s: Signature) -> Finding {
        let mut f = finding(name, path);
        f.signature = s;
        f.pids = vec![(1, 1)];
        f
    }

    fn total(mut f: Finding) -> (u32, Risk) {
        score(&mut f, SystemTime::now());
        (f.score, f.risk())
    }

    #[test]
    fn scores() {
        assert_eq!(total(case("Discord.exe", r"C:\Users\a\AppData\Local\Discord\Discord.exe", Signature::Valid)), (0, Risk::Clean));
        assert_eq!(total(case("svchost.exe", r"C:\windows\System32\svchost.exe", Signature::Valid)).1, Risk::Clean);
        assert_eq!(total(case("svchost.exe", r"C:\Users\a\AppData\Roaming\svchost.exe", Signature::Unsigned)).1, Risk::High);
        assert_eq!(total(case("tool.exe", r"D:\dev\tool.exe", Signature::Unsigned)), (18, Risk::Low));
        assert_eq!(total(case("facture.pdf.exe", r"C:\Users\a\Downloads\facture.pdf.exe", Signature::Unsigned)).1, Risk::High);
        assert_eq!(total(case("a.exe", r"C:\x\a.exe", Signature::Tampered)).1, Risk::High);
    }

    #[test]
    fn commands() {
        assert!(suspicious_command("powershell", "powershell.exe -NoP -enc SQBFAFgA").is_some());
        assert!(suspicious_command("powershell", "powershell -w hidden -File x.ps1").is_some());
        assert!(suspicious_command("powershell", r"powershell.exe -NoExit -ExecutionPolicy Bypass -File C:\p.ps1").is_none());
        assert!(suspicious_command("rundll32", r"rundll32 C:\Users\a\AppData\Local\Temp\x.dll,Run").is_some());
        assert!(suspicious_command("rundll32", r"rundll32 shell32.dll,Control_RunDLL").is_none());
        assert!(!double_extension("node.exe") && !double_extension("app-1.2.exe") && double_extension("cv.docx.scr"));
    }

    #[test]
    fn hash_and_signature() {
        let f = std::env::temp_dir().join("rm_hash.txt");
        std::fs::write(&f, "abc").unwrap();
        assert_eq!(sha256(&f.to_string_lossy()).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let exe = std::env::current_exe().unwrap();
        assert_eq!(authenticode(&exe.to_string_lossy()).0, Signature::Unsigned);
    }
}
