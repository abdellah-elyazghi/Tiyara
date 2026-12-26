<p align="center"><img src="assets/logo.svg" width="96" alt=""></p>
<h1 align="center">Tiyara</h1>
<p align="center">Watch and free up memory on Windows 10 and 11.<br>
<a href="README.md">Français</a> · <b>English</b></p>

![The Tiyara dashboard, in French](docs/tableau-de-bord.png)

Tiyara ("plane" in Moroccan Arabic) is a native Windows app written in Rust. It shows which programs fill up
memory, and lets you trim them, close them or stop them from starting with Windows. The interface is in French and English.

## Features

- **Memory:** live RAM, commit and CPU; trim programs, purge the cache, or free everything in one click.
- **Apps and databases:** start and stop Oracle, SQL Server, PostgreSQL, VS Code, Discord and others, with profiles (coding, databases, gaming, meeting).
- **Processes, services and startup:** sort, pause, close, disable, restore.
- **7-day history:** when RAM fills up, and which program causes it.
- **Cleaning:** `node_modules`, temporary files older than 24 h, unused Docker images.
- **PC health:** battery, temperatures and disks, when the PC reports them.
- **Automation:** automatic trimming and memory leak detection.
- **Dev tools:** open ports, crashes, WSL2 memory limit.
- **Security:** program signatures, risk score, Defender scan.
- **Near the clock:** an icon showing RAM, CPU or commit, and a small panel on click.

## Install

1. Download `Tiyara.exe` from [Releases](../../releases).
2. Open it. The exe is not signed: if Windows says "Windows protected your PC", click "More info", then "Run anyway". Use `SHA256SUMS.txt` to check the file.
3. Accept the administrator prompt. Tiyara also runs without it, with fewer features.

If you turn on "Start with Windows", Tiyara copies itself to `C:\Program Files\Tiyara` and creates a scheduled task, so that it starts without asking again.

Shortcuts: `Ctrl+Alt+R` trims RAM, `Ctrl+Alt+T` opens Tiyara, `Ctrl+Alt+P` opens the small panel.

To uninstall, turn off "Start with Windows" in the settings and quit Tiyara. Then delete `C:\Program Files\Tiyara` and `%APPDATA%\Tiyara`.
Before that, re-enable the startup programs you disabled: their backup is in `%APPDATA%\Tiyara`.

## Good to know

- Cleaning deletes **permanently**, without the Recycle Bin, and only what you tick and confirm.
- Force-closing a program can lose unsaved work.
- Tiyara sends no data. The VirusTotal button opens your browser with the hash of the chosen file.
- The report and log saved to the Desktop describe your PC: read them before sharing.

## Build

You need [Rust](https://rustup.rs) 1.90 or later and the Visual Studio C++ tools.

    cargo build --release --locked

The exe is `target\release\tiyara.exe`. `build.ps1` also installs it and adds a Desktop shortcut.
The [French README](README.md#code) describes the source files and the release steps.

## Licence

[MIT](LICENSE). The Phosphor icons and the fonts keep their own licences: see [assets/licenses](assets/licenses).
