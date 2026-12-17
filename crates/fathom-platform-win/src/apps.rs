//! The installed-app index: what the user can open by name.
//!
//! Sources: Start-menu shortcuts (all users + current user, with the shortcut's target and
//! the target exe's FileDescription), Store/UWP apps (`Get-StartApps`), App Paths, the
//! Uninstall keys (display name + install location), and executables in the usual install
//! folders (Program Files, `AppData\Local\Programs`, `AppData\Local\<app>`). It is cached
//! on disk as JSON; lookups read the cache (a few ms) and a rebuild runs only on request, when
//! the cache is missing or old, or when a lookup finds nothing.
//!
//! The PowerShell part is one process: it is the slow bit (~1 s) and only runs when the
//! index is rebuilt. New code.

use fathom_core::AppEntry;
use serde::{Deserialize, Serialize};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Rebuild in the background when the cache is older than this.
pub const MAX_AGE: Duration = Duration::from_secs(24 * 3600);

const SCRIPT: &str = r#"
$ErrorActionPreference='SilentlyContinue'
$o = New-Object System.Collections.ArrayList
Get-StartApps | % { [void]$o.Add(@{n=$_.Name;t=$_.AppID;k='startapp'}) }
$sh = New-Object -ComObject WScript.Shell
foreach ($d in @("$env:ProgramData\Microsoft\Windows\Start Menu\Programs","$env:APPDATA\Microsoft\Windows\Start Menu\Programs")) {
  Get-ChildItem $d -Recurse -Filter *.lnk | % {
    $l = $sh.CreateShortcut($_.FullName); $desc = '';
    if ($l.TargetPath -and $l.TargetPath.ToLower().EndsWith('.exe') -and (Test-Path $l.TargetPath)) { $desc = (Get-Item $l.TargetPath).VersionInfo.FileDescription }
    [void]$o.Add(@{n=$_.BaseName;t=$_.FullName;k='lnk';x=$l.TargetPath;d=("$desc " + $l.Description).Trim()})
  }
}
foreach ($h in 'HKLM:','HKCU:') {
  Get-ChildItem "$h\Software\Microsoft\Windows\CurrentVersion\App Paths" | % {
    $p = (Get-ItemProperty $_.PSPath).'(default)'
    if ($p) { [void]$o.Add(@{n=($_.PSChildName -replace '\.exe$','');t=$p.Trim('"');k='apppath'}) }
  }
}
foreach ($k in 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall','HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall') {
  Get-ChildItem $k | % { $p = Get-ItemProperty $_.PSPath
    if ($p.DisplayName -and -not $p.SystemComponent) { [void]$o.Add(@{n=$p.DisplayName;t=("$($p.InstallLocation)");k='uninstall';x=("$($p.DisplayIcon)");d=("$($p.Publisher)")}) } }
}
ConvertTo-Json -Compress -Depth 3 -InputObject @($o)
"#;

#[derive(Deserialize)]
struct Raw {
    n: Option<String>,
    t: Option<String>,
    k: Option<String>,
    x: Option<String>,
    d: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    built_unix: u64,
    build_ms: u64,
    entries: Vec<AppEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct IndexInfo {
    pub count: usize,
    pub rebuilt: bool,
    pub build_ms: u64,
    pub load_ms: f64,
    pub age_secs: u64,
}

fn cache_path() -> PathBuf {
    fathom_core::home_dir().join("apps.json")
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn clean_exe(s: &str) -> Option<PathBuf> {
    // DisplayIcon looks like `C:\x\app.exe,0`.
    let first = s
        .trim()
        .trim_matches('"')
        .split(',')
        .next()?
        .trim_matches('"');
    let p = PathBuf::from(first);
    (p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && p.is_file()).then_some(p)
}

fn stem_words(p: &Path) -> Vec<String> {
    p.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| vec![s.replace(['-', '_'], " ")])
        .unwrap_or_default()
}

/// Executables one or two levels below the install folders people actually use.
fn scan_install_dirs(out: &mut Vec<AppEntry>) {
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(v) = std::env::var_os(var) {
            roots.push(v.into());
        }
    }
    if let Some(v) = std::env::var_os("LOCALAPPDATA") {
        let v = PathBuf::from(v);
        roots.push(v.join("Programs"));
        roots.push(v);
    }
    const SKIP: &[&str] = &[
        "microsoft",
        "windowsapps",
        "temp",
        "packages",
        "common files",
        "windows defender",
        "windows nt",
        "internet explorer",
        "modifiableWindowsApps",
        "uninstall information",
        "installer",
        "cache",
        "crashdumps",
        "d3dscache",
        "history",
        "inetcache",
    ];
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for dir in rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
            let dname = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if SKIP.iter().any(|s| dname.eq_ignore_ascii_case(s)) {
                continue;
            }
            // exes directly in the folder, else one level deeper (e.g. app-1.2\x.exe skipped).
            let mut exes: Vec<PathBuf> = Vec::new();
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for f in rd.flatten().map(|e| e.path()) {
                    if f.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) {
                        exes.push(f);
                    }
                }
            }
            for exe in exes {
                let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let low = stem.to_lowercase();
                if low.contains("unins") || low.contains("update") || low.contains("setup") {
                    continue;
                }
                out.push(AppEntry {
                    name: dname.to_string(),
                    kind: "exe".into(),
                    target: exe.display().to_string(),
                    source: "install folder".into(),
                    keywords: stem_words(&exe),
                });
            }
        }
    }
}

fn build() -> Result<Vec<AppEntry>, String> {
    let dir = fathom_core::home_dir();
    let _ = std::fs::create_dir_all(&dir);
    let script_path = dir.join("apps-index.ps1");
    std::fs::write(
        &script_path,
        format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8\n{SCRIPT}"),
    )
    .map_err(|e| format!("could not write the index script: {e}"))?;
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("could not run PowerShell for the app index: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let raws: Vec<Raw> =
        serde_json::from_str(text.trim().trim_start_matches('\u{feff}')).map_err(|e| {
            format!(
                "app index: unreadable PowerShell output: {e}; stderr: {}",
                String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(300)
                    .collect::<String>()
            )
        })?;
    let mut entries = Vec::new();
    for r in raws {
        let (Some(n), Some(t)) = (r.n.filter(|n| !n.trim().is_empty()), r.t.clone()) else {
            continue;
        };
        let k = r.k.unwrap_or_default();
        let lower = n.to_lowercase();
        if lower.contains("uninstall") || lower.starts_with("remove ") {
            continue;
        }
        let mut kw = Vec::new();
        if let Some(d) = r.d.filter(|d| !d.trim().is_empty()) {
            kw.push(d);
        }
        match k.as_str() {
            "startapp" => {
                // Desktop shortcuts also show up here with an AppID that is a path or a
                // reverse-DNS id: start them through the shell either way.
                for part in t.split(['.', '!', '_']) {
                    if part.len() > 3 {
                        kw.push(part.to_string());
                    }
                }
                entries.push(AppEntry {
                    name: n,
                    kind: "uwp".into(),
                    target: t,
                    source: "Get-StartApps".into(),
                    keywords: kw,
                });
            }
            "lnk" => {
                if let Some(x) = r.x.as_deref().and_then(|x| clean_exe(x)) {
                    kw.extend(stem_words(&x));
                }
                entries.push(AppEntry {
                    name: n,
                    kind: "lnk".into(),
                    target: t,
                    source: "start menu".into(),
                    keywords: kw,
                });
            }
            "apppath" => {
                let p = PathBuf::from(&t);
                if p.is_file() {
                    kw.extend(stem_words(&p));
                    entries.push(AppEntry {
                        name: n,
                        kind: "exe".into(),
                        target: t,
                        source: "app paths".into(),
                        keywords: kw,
                    });
                }
            }
            "uninstall" => {
                // Needs a launchable exe: the DisplayIcon one, else nothing (not launchable).
                if let Some(x) = r.x.as_deref().and_then(clean_exe) {
                    kw.extend(stem_words(&x));
                    entries.push(AppEntry {
                        name: n,
                        kind: "exe".into(),
                        target: x.display().to_string(),
                        source: "installed programs".into(),
                        keywords: kw,
                    });
                }
            }
            _ => {}
        }
    }
    scan_install_dirs(&mut entries);
    Ok(entries)
}

/// Load the cached index, rebuilding when asked, missing or older than `MAX_AGE`.
pub fn load(refresh: bool) -> Result<(Vec<AppEntry>, IndexInfo), String> {
    let path = cache_path();
    let t0 = Instant::now();
    if !refresh && let Ok(bytes) = std::fs::read(&path) {
        if let Ok(c) = serde_json::from_slice::<CacheFile>(&bytes) {
            let age = now_unix().saturating_sub(c.built_unix);
            if age < MAX_AGE.as_secs() {
                let info = IndexInfo {
                    count: c.entries.len(),
                    rebuilt: false,
                    build_ms: c.build_ms,
                    load_ms: t0.elapsed().as_secs_f64() * 1000.0,
                    age_secs: age,
                };
                return Ok((c.entries, info));
            }
        }
    }
    let entries = build()?;
    let build_ms = t0.elapsed().as_millis() as u64;
    let file = CacheFile {
        built_unix: now_unix(),
        build_ms,
        entries: entries.clone(),
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec(&file) {
        let _ = std::fs::write(&path, json);
    }
    let info = IndexInfo {
        count: entries.len(),
        rebuilt: true,
        build_ms,
        load_ms: build_ms as f64,
        age_secs: 0,
    };
    Ok((entries, info))
}

/// Start an entry the matcher picked.
pub fn start(e: &AppEntry) -> Result<(), String> {
    let target = match e.kind.as_str() {
        "uwp" => format!(r"shell:AppsFolder\{}", e.target),
        _ => e.target.clone(),
    };
    Command::new("cmd")
        .args(["/C", "start", "", &target])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e2| format!("could not start '{}': {e2}", e.name))
}
