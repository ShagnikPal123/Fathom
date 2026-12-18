//! Find an app by a fuzzy name and start it. New code.
//!
//! Order: Start-menu shortcut that matches well, then `<name>.exe` on PATH or in App Paths,
//! then weaker Start-menu matches, then Store/UWP apps (slow: one PowerShell call).

use fathom_core::fuzzy_score;
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    /// A file `cmd start` can open: .exe or .lnk.
    File(PathBuf),
    /// A Store app id for `shell:AppsFolder\<id>`.
    Uwp(String),
    /// A URL, file or folder the user named; opened with its default handler.
    Open(String),
}

#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    pub display: String,
    pub kind: Kind,
    pub via: &'static str,
}

fn collect_lnks(dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_lnks(&p, depth + 1, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
            && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            && !stem.to_lowercase().contains("uninstall")
        {
            out.push((stem.to_string(), p.clone()));
        }
    }
}

fn start_menu() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for var in ["ProgramData", "APPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            collect_lnks(
                &PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs"),
                0,
                &mut out,
            );
        }
    }
    out
}

fn on_path(exe: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

fn app_paths(exe: &str) -> Option<PathBuf> {
    for hive in ["HKCU", "HKLM"] {
        let key = format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
        let out = Command::new("reg")
            .args(["query", &key, "/ve"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        // "    (Default)    REG_SZ    C:\path\app.exe"
        if let Some(line) = text.lines().find(|l| l.contains("REG_SZ")) {
            let path = line.split("REG_SZ").nth(1)?.trim().trim_matches('"');
            let p = PathBuf::from(path);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn uwp_apps() -> Vec<(String, String)> {
    let Ok(out) = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-StartApps | ConvertTo-Json -Compress",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return vec![];
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
        return vec![];
    };
    let items = match v {
        serde_json::Value::Array(a) => a,
        o @ serde_json::Value::Object(_) => vec![o],
        _ => vec![],
    };
    items
        .iter()
        .filter_map(|i| {
            Some((
                i.get("Name")?.as_str()?.to_string(),
                i.get("AppID")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

fn best<'a, T>(name: &str, items: &'a [(String, T)]) -> Option<(u32, &'a (String, T))> {
    items
        .iter()
        .map(|i| (fuzzy_score(name, &i.0), i))
        .filter(|(s, _)| *s > 0)
        .max_by_key(|(s, _)| *s)
}

pub(crate) fn resolve(name: &str) -> Result<Resolved, String> {
    let named = name.trim().trim_matches('"');
    let lower = named.to_lowercase();
    if ["http://", "https://", "mailto:", "file://"]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        return Ok(Resolved {
            display: named.to_string(),
            kind: Kind::Open(named.to_string()),
            via: "URL",
        });
    }
    let path = Path::new(named);
    if (path.is_absolute() || named.contains('\\') || named.contains('/')) && path.exists() {
        let is_exe = path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("exe"));
        let display = path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or(named)
            .to_string();
        return Ok(Resolved {
            display,
            kind: if is_exe {
                Kind::File(path.to_path_buf())
            } else {
                Kind::Open(named.to_string())
            },
            via: if path.is_dir() {
                "folder path"
            } else {
                "file path"
            },
        });
    }
    let lnks = start_menu();
    let lnk_hit = best(name, &lnks);
    if let Some((score, (disp, path))) = lnk_hit
        && score >= 700
    {
        return Ok(Resolved {
            display: disp.clone(),
            kind: Kind::File(path.clone()),
            via: "Start menu shortcut",
        });
    }
    let exe = if name.to_lowercase().ends_with(".exe") {
        name.to_string()
    } else {
        format!("{name}.exe")
    };
    if let Some(p) = on_path(&exe) {
        return Ok(Resolved {
            display: exe,
            kind: Kind::File(p),
            via: "PATH",
        });
    }
    if let Some(p) = app_paths(&exe) {
        return Ok(Resolved {
            display: exe,
            kind: Kind::File(p),
            via: "App Paths",
        });
    }
    if let Some((_, (disp, path))) = lnk_hit {
        return Ok(Resolved {
            display: disp.clone(),
            kind: Kind::File(path.clone()),
            via: "Start menu shortcut (partial match)",
        });
    }
    let uwp = uwp_apps();
    if let Some((_, (disp, id))) = best(name, &uwp) {
        return Ok(Resolved {
            display: disp.clone(),
            kind: Kind::Uwp(id.clone()),
            via: "Store app list",
        });
    }
    Err(format!(
        "no app matches '{name}' (looked at Start menu, PATH, App Paths and Store apps)"
    ))
}

pub(crate) fn start(r: &Resolved) -> Result<(), String> {
    if let Kind::Open(target) = &r.kind {
        // explorer.exe hands URLs, files and folders to their default handler and, unlike
        // `cmd /C start`, does not re-parse characters like & in the target.
        return Command::new("explorer.exe")
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not open '{}': {e}", r.display));
    }
    let target = match &r.kind {
        Kind::File(p) => p.display().to_string(),
        Kind::Uwp(id) => format!(r"shell:AppsFolder\{id}"),
        Kind::Open(_) => unreachable!("handled above"),
    };
    // `start` hands the launch to the shell, so it works for .lnk, .exe and AppsFolder ids.
    // Null stdio so the launched app does not hold our pipes open.
    Command::new("cmd")
        .args(["/C", "start", "", &target])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start '{}': {e}", r.display))
}
