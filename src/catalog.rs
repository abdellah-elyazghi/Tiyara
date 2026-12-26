//! Static knowledge about this PC: which services, apps and startup items matter.

use crate::i18n::t;
use std::sync::RwLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Database,
    Dev,
    Remote,
    Other,
}

#[derive(Debug)]
pub struct ServiceGroup {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// Lower-case prefixes of the service *name*.
    prefixes: &'static [&'static str],
}

const fn group(key: &'static str, label: &'static str, kind: Kind, prefixes: &'static [&'static str]) -> ServiceGroup {
    ServiceGroup { key, label, kind, prefixes }
}

pub static SERVICE_GROUPS: &[ServiceGroup] = &[
    group("oracle", "Oracle", Kind::Database, &["oracle"]),
    group(
        "sqlserver",
        "SQL Server",
        Kind::Database,
        &["mssql", "sqlagent", "sqlserveragent", "sqlbrowser", "sqlwriter", "sqltelemetry", "msolap", "reportserver"],
    ),
    group("postgres", "PostgreSQL", Kind::Database, &["postgres", "pgagent", "pgbouncer"]),
    group("mysql", "MySQL / MariaDB", Kind::Database, &["mysql", "mariadb", "wampmysql", "wampmariadb"]),
    group("mongodb", "MongoDB", Kind::Database, &["mongo"]),
    group("redis", "Redis", Kind::Database, &["redis", "memurai"]),
    group("neo4j", "Neo4j", Kind::Database, &["neo4j"]),
    group("docker", "Docker", Kind::Dev, &["com.docker", "docker"]),
    group("wsl", "WSL / Hyper-V", Kind::Dev, &["wslservice", "lxssmanager", "vmms", "vmcompute"]),
    group("virtualbox", "VirtualBox", Kind::Dev, &["vbox"]),
    group("web", "Apache / Nginx", Kind::Dev, &["apache", "wampapache", "httpd", "nginx"]),
    group("anydesk", "AnyDesk", Kind::Remote, &["anydesk"]),
    group("awesun", "AweSun", Kind::Remote, &["awesun"]),
    group("tailscale", "Tailscale", Kind::Remote, &["tailscale"]),
    group("protonvpn", "Proton VPN", Kind::Remote, &["protonvpn", "proton vpn"]),
    group("openvpn", "OpenVPN", Kind::Remote, &["openvpn", "ovpn", "agent_ovpn"]),
    group("steam", "Steam service", Kind::Other, &["steam client service"]),
    group("malwarebytes", "Malwarebytes", Kind::Other, &["mbamservice"]),
    group("apple", "Apple / iTunes / Bonjour", Kind::Other, &["apple mobile device", "bonjour", "ipod service"]),
];

pub fn service_group(name: &str) -> Option<&'static ServiceGroup> {
    let name = name.to_lowercase();
    SERVICE_GROUPS.iter().find(|g| g.prefixes.iter().any(|p| name.starts_with(p)))
}

/// Services a profile should *start* for a group. Helpers (VSS writers, agents,
/// telemetry, schedulers) are left alone: the engine does not need them.
pub fn is_core_service(group: &str, name: &str) -> bool {
    let n = name.to_lowercase();
    match group {
        "oracle" => n.starts_with("oracleservice") || n.ends_with("tnslistener"),
        "sqlserver" => n == "mssqlserver" || n.starts_with("mssql$"),
        _ => true,
    }
}

pub struct TrackedApp {
    pub key: &'static str,
    pub label: &'static str,
    /// Lower-case process names without `.exe`. The first one is the main program.
    pub names: &'static [&'static str],
    /// False for helper processes that another app starts by itself.
    pub launchable: bool,
    /// The app keeps no unsaved work, so background leftovers may be ended by
    /// "Free Max RAM" and profiles once the window has been closed.
    pub background_ok: bool,
    /// Usual install locations, tried when the app was never seen running.
    pub paths: &'static [&'static str],
}

const fn app(
    key: &'static str,
    label: &'static str,
    names: &'static [&'static str],
    launchable: bool,
    background_ok: bool,
    paths: &'static [&'static str],
) -> TrackedApp {
    TrackedApp { key, label, names, launchable, background_ok, paths }
}

pub static APPS: &[TrackedApp] = &[
    app(
        "code",
        "VS Code",
        &["code"],
        true,
        false,
        &[r"%LOCALAPPDATA%\Programs\Microsoft VS Code\Code.exe", r"%ProgramFiles%\Microsoft VS Code\Code.exe"],
    ),
    app("sourcery", "Sourcery", &["sourcery"], false, true, &[]),
    app(
        "firefox",
        "Firefox",
        &["firefox"],
        true,
        false,
        &[r"%ProgramFiles%\Mozilla Firefox\firefox.exe", r"%LOCALAPPDATA%\Mozilla Firefox\firefox.exe"],
    ),
    app("gemini", "Gemini", &["gemini"], true, true, &[]),
    app("whatsapp", "WhatsApp", &["whatsapp.root", "whatsapp"], true, true, &[]),
    app(
        "chrome",
        "Google Chrome",
        &["chrome"],
        true,
        false,
        &[r"%ProgramFiles%\Google\Chrome\Application\chrome.exe", r"%LOCALAPPDATA%\Google\Chrome\Application\chrome.exe"],
    ),
    app("edge", "Microsoft Edge", &["msedge"], true, false, &[r"%ProgramFiles(x86)%\Microsoft\Edge\Application\msedge.exe"]),
    app("idea", "IntelliJ IDEA", &["idea64"], true, false, &[]),
    app("neo4jdesktop", "Neo4j Desktop", &["neo4j desktop", "neo4j desktop 2"], true, false, &[]),
    app("webview2", "Edge WebView2", &["msedgewebview2"], false, false, &[]),
    app("steam", "Steam", &["steam"], true, true, &[r"%ProgramFiles(x86)%\Steam\steam.exe"]),
    app("steamwebhelper", "Steam Web Helper", &["steamwebhelper"], false, true, &[]),
    app(
        "malwarebytes",
        "Malwarebytes",
        &["malwarebytes", "mbamtray"],
        true,
        false,
        &[r"%ProgramFiles%\Malwarebytes\Anti-Malware\Malwarebytes.exe"],
    ),
    app("discord", "Discord", &["discord"], true, true, &[r"%LOCALAPPDATA%\Discord\Update.exe"]),
    app("docker", "Docker Desktop", &["docker desktop"], true, false, &[r"%ProgramFiles%\Docker\Docker\Docker Desktop.exe"]),
    app("php", "PHP", &["php", "php-cgi"], false, true, &[]),
    app(
        "powershell",
        "PowerShell",
        &["powershell", "pwsh"],
        true,
        false,
        &[r"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"],
    ),
    app("radeon", "AMD Radeon Software", &["radeonsoftware"], true, false, &[r"%ProgramFiles%\AMD\CNext\CNext\RadeonSoftware.exe"]),
    app("amdrssrcext", "AMD AMDRSSrcExt", &["amdrssrcext"], false, false, &[]),
    app("amdrsserv", "AMD AMDRSServ", &["amdrsserv"], false, false, &[]),
    app("anydesk", "AnyDesk", &["anydesk"], true, false, &[r"%ProgramFiles(x86)%\AnyDesk\AnyDesk.exe"]),
    app("tailscale", "Tailscale (tray)", &["tailscale-ipn"], true, false, &[r"%ProgramFiles%\Tailscale\tailscale-ipn.exe"]),
    app(
        "utorrent",
        "uTorrent",
        &["utorrent", "ut"],
        true,
        false,
        &[r"%APPDATA%\uTorrent\uTorrent.exe", r"%APPDATA%\uTorrent Web\utweb.exe"],
    ),
];

static CUSTOM: RwLock<Vec<&'static TrackedApp>> = RwLock::new(Vec::new());

/// Built-in apps, then the ones added by the user.
pub fn apps() -> Vec<&'static TrackedApp> {
    let custom = CUSTOM.read().unwrap_or_else(|e| e.into_inner());
    APPS.iter().chain(custom.iter().copied()).collect()
}

/// Starts tracking another program. The entry lives as long as Tiyara,
/// so the few bytes it takes are leaked on purpose.
pub fn track(process_key: &str, label: &str) {
    if apps().iter().any(|a| a.names.contains(&process_key)) {
        return;
    }
    let text = |s: &str| -> &'static str { Box::leak(s.to_owned().into_boxed_str()) };
    let key = text(process_key);
    let app = app(key, text(label), Box::leak(Box::new([key])), true, false, &[]);
    CUSTOM.write().unwrap_or_else(|e| e.into_inner()).push(Box::leak(Box::new(app)));
}

pub fn untrack(key: &str) {
    CUSTOM.write().unwrap_or_else(|e| e.into_inner()).retain(|a| a.key != key);
}

pub fn is_custom(key: &str) -> bool {
    CUSTOM.read().unwrap_or_else(|e| e.into_inner()).iter().any(|a| a.key == key)
}

pub fn app_by_key(key: &str) -> Option<&'static TrackedApp> {
    apps().into_iter().find(|a| a.key == key)
}

/// Apps offered in the "Free Max RAM" dialog, with their default tick.
pub static FREE_MAX_APPS: &[(&str, bool)] = &[
    ("code", true),
    ("firefox", true),
    ("gemini", true),
    ("steam", true),
    ("steamwebhelper", true),
    ("whatsapp", true),
    ("php", true),
    ("sourcery", true),
    ("discord", true),
    ("chrome", false),
    ("edge", false),
    ("idea", false),
    ("neo4jdesktop", false),
];

/// "Close idle bloat": background apps, nothing you work in.
pub static BLOAT: &[&str] = &["gemini", "steam", "steamwebhelper", "whatsapp", "discord", "utorrent"];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, PartialOrd, Ord)]
pub enum Category {
    Database,
    Dev,
    Browser,
    Apps,
    System,
    #[default]
    Other,
}

impl Category {
    pub const ALL: [Category; 6] =
        [Category::Database, Category::Dev, Category::Browser, Category::Apps, Category::System, Category::Other];

    /// For filters and badges.
    pub fn short(self) -> &'static str {
        match self {
            Category::Database => t("Bases", "DB"),
            Category::Dev => "Dev",
            Category::Browser => t("Navigateur", "Browser"),
            Category::Apps => t("Applis", "Apps"),
            Category::System => t("Système", "System"),
            Category::Other => t("Autre", "Other"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::Database => t("Bases de données", "Databases"),
            Category::Dev => t("Développement", "Dev / IDE"),
            Category::Browser => t("Navigateurs", "Browsers"),
            Category::Apps => t("Applis et chat", "Apps / Chat"),
            Category::System => t("Système et pilotes", "System / Drivers"),
            Category::Other => t("Autres", "Other"),
        }
    }
}

static DEV: &[&str] = &[
    "code",
    "sourcery",
    "php",
    "php-cgi",
    "node",
    "python",
    "pythonw",
    "java",
    "javaw",
    "idea64",
    "rider64",
    "pycharm64",
    "webstorm64",
    "datagrip64",
    "phpstorm64",
    "studio64",
    "devenv",
    "servicehub.host.dotnet.x64",
    "dotnet",
    "msbuild",
    "vbcscompiler",
    "docker desktop",
    "com.docker.backend",
    "com.docker.build",
    "docker",
    "dockerd",
    "vmmem",
    "vmmemwsl",
    "wsl",
    "wslservice",
    "wslhost",
    "wslrelay",
    "vmms",
    "vmcompute",
    "vmwp",
    "virtualbox",
    "virtualboxvm",
    "vboxsvc",
    "git",
    "powershell",
    "pwsh",
    "cmd",
    "conhost",
    "openconsole",
    "windowsterminal",
    "cargo",
    "rustc",
    "rust-analyzer",
    "httpd",
    "nginx",
    "gopls",
    "pet",
    "ruby",
    "esbuild",
    "adb",
    "gradle",
    "copilot",
    "claude",
];
static BROWSERS: &[&str] = &["firefox", "chrome", "msedge", "brave", "opera", "vivaldi", "msedgewebview2", "chromium"];
static CHAT: &[&str] = &[
    "discord",
    "whatsapp",
    "whatsapp.root",
    "telegram",
    "ms-teams",
    "teams",
    "slack",
    "zoom",
    "gemini",
    "steam",
    "steamwebhelper",
    "steamservice",
    "spotify",
    "utorrent",
    "ut",
    "anydesk",
    "awesun",
    "tailscale",
    "tailscaled",
    "tailscale-ipn",
    "protonvpn",
    "protonvpn.client",
    "protonvpnservice",
    "openvpn",
    "openvpn-gui",
    "epicgameslauncher",
    "robloxplayerbeta",
    "winword",
    "excel",
    "powerpnt",
    "outlook",
    "onedrive",
    "notion",
    "obs64",
    "vlc",
    "itunes",
];
static SECURITY: &[&str] = &["malwarebytes", "mbamservice", "mbamtray", "mbam", "securityhealthsystray"];

pub fn category(process_key: &str, path: Option<&str>) -> Category {
    let is = |l: &[&str]| l.contains(&process_key);
    if is_db_engine(process_key) || process_key.starts_with("neo4j") || process_key.starts_with("sql") {
        return Category::Database;
    }
    if is(DEV) {
        return Category::Dev;
    }
    if is(BROWSERS) {
        return Category::Browser;
    }
    if is(CHAT) {
        return Category::Apps;
    }
    // Without admin rights the path of system processes is hidden.
    let windows = path.is_none_or(|p| p.to_lowercase().contains(r":\windows\"));
    if is_protected(process_key)
        || is(SECURITY)
        || windows
        || process_key.starts_with("amd")
        || process_key.starts_with("nv")
        || process_key.starts_with("radeon")
    {
        return Category::System;
    }
    Category::Other
}

/// Real-time antivirus engines. Two at once slow everything down.
static ANTIVIRUS: &[(&str, &str)] = &[
    ("msmpeng", "Microsoft Defender"),
    ("mbamservice", "Malwarebytes"),
    ("avastsvc", "Avast"),
    ("avgsvc", "AVG"),
    ("ekrn", "ESET"),
    ("avp", "Kaspersky"),
    ("bdservicehost", "Bitdefender"),
    ("mcshield", "McAfee"),
    ("nortonsecurity", "Norton"),
];

pub fn antivirus(process_key: &str) -> Option<&'static str> {
    ANTIVIRUS.iter().find(|a| a.0 == process_key).map(|a| a.1)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Impact {
    High,
    Medium,
    Low,
    Keep,
}

/// How much a startup item weighs. `commit` is what the program uses right now.
pub fn impact(name: &str, program: &str, commit: u64) -> Impact {
    let n = format!("{name} {program}").to_lowercase();
    let has = |l: &[&str]| l.iter().any(|x| n.contains(x));
    if has(&["securityhealth", "defender", "mbam", "malwarebytes", "realtek", "rtkaud", "synaptics", "touchpad", "ctfmon"]) {
        Impact::Keep
    } else if commit > 300 << 20
        || has(&["docker", "steam", "discord", "teams", "autolaunch", "chrome", "firefox", "gemini", "epicgames", "roblox"])
    {
        Impact::High
    } else if commit > 60 << 20
        || has(&[
            "torrent",
            "proton",
            "openvpn",
            "anydesk",
            "awesun",
            "tailscale",
            "onedrive",
            "itunes",
            "googleupdate",
            "spotify",
            "noisesuppression",
            "snipping",
            "screensketch",
        ])
    {
        Impact::Medium
    } else {
        Impact::Low
    }
}

static CLUTTER: &[&str] = &[
    "snippingtool",
    "screensketch",
    "firefox",
    "steam",
    "discord",
    "utorrent",
    "openvpn",
    "ovpn",
    "amdnoisesuppression",
    "roblox",
    "gemini",
    "docker",
    "proton",
    "googleupdate",
    "microsoftedgeautolaunch",
    "anydesk",
    "tailscale",
    "securityhealth",
    "ituneshelper",
    "awesun",
];

pub fn is_clutter(name: &str) -> bool {
    let compact: String = name.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    CLUTTER.iter().any(|c| compact.contains(c)) || compact == "ut"
}

/// Windows processes that must never be terminated.
static PROTECTED: &[&str] = &[
    "system idle process",
    "system",
    "secure system",
    "registry",
    "memory compression",
    "smss",
    "csrss",
    "wininit",
    "services",
    "lsass",
    "lsaiso",
    "winlogon",
    "svchost",
    "dwm",
    "explorer",
    "fontdrvhost",
    "sihost",
    "ctfmon",
    "msmpeng",
    "mpdefendercoreservice",
    "nissrv",
    "securityhealthservice",
    "ram_manager",
    "tiyara",
];

/// Database engines: only the Service Control Manager may stop them.
static DB_ENGINES: &[&str] =
    &["oracle", "tnslsnr", "sqlservr", "postgres", "pg_ctl", "mysqld", "mysqld-nt", "mariadbd", "mongod", "redis-server", "memurai"];

pub fn is_protected(process_key: &str) -> bool {
    PROTECTED.contains(&process_key)
}

pub fn is_db_engine(process_key: &str) -> bool {
    DB_ENGINES.contains(&process_key)
}

/// Windows services whose stop / disable would break or expose the system.
static PROTECTED_SERVICES: &[&str] = &[
    "rpcss",
    "dcomlaunch",
    "rpceptmapper",
    "lsm",
    "plugplay",
    "power",
    "profsvc",
    "samss",
    "eventlog",
    "windefend",
    "wdnissvc",
    "mdcoresvc",
    "securityhealthservice",
    "wscsvc",
    "mpssvc",
    "bfe",
    "gpsvc",
    "schedule",
    "brokerinfrastructure",
    "systemeventsbroker",
    "coremessagingregistrar",
    "cryptsvc",
    "winmgmt",
    "nsi",
    "dhcp",
    "dnscache",
    "usermanager",
    "statrepository",
    "staterepository",
    "keyiso",
    "vaultsvc",
    "trustedinstaller",
    "eventsystem",
    "appinfo",
];

pub fn is_protected_service(name: &str) -> bool {
    PROTECTED_SERVICES.contains(&name.to_lowercase().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_are_classified() {
        for (name, key) in [
            ("OracleServiceXE", "oracle"),
            ("MSSQL$SQLEXPRESS", "sqlserver"),
            ("postgresql-x64-16", "postgres"),
            ("vmms", "wsl"),
            ("MBAMService", "malwarebytes"),
            ("ProtonVPN Service", "protonvpn"),
        ] {
            assert_eq!(service_group(name).map(|g| g.key), Some(key), "{name}");
        }
        assert!(service_group("Spooler").is_none());
        assert!(is_core_service("oracle", "OracleOraDB21Home1TNSListener"));
        assert!(!is_core_service("oracle", "OracleVssWriterXE"));
    }

    #[test]
    fn guards() {
        for p in ["system", "lsass", "explorer", "tiyara", "msmpeng"] {
            assert!(is_protected(p));
        }
        assert_eq!(category("oracle", None), Category::Database);
        assert_eq!(category("spoolsv", Some(r"C:\Windows\System32\spoolsv.exe")), Category::System);
        assert_eq!(category("blender", Some(r"D:\blender.exe")), Category::Other);
        assert_eq!(impact("SecurityHealth", "securityhealthsystray", 0), Impact::Keep);
        assert_eq!(impact("Thing", "thing", 400 << 20), Impact::High);
        track("blender", "Blender");
        assert!(is_custom("blender") && app_by_key("blender").is_some());
        untrack("blender");
        assert!(app_by_key("blender").is_none());
        assert!(is_db_engine("oracle") && !is_db_engine("code"));
        assert!(is_clutter("MicrosoftEdgeAutoLaunch_123") && is_clutter("Proton VPN"));
    }
}
