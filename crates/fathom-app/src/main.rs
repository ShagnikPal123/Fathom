use anyhow::Result;
#[cfg(not(windows))]
use anyhow::bail;
use clap::{Parser, Subcommand};
use fathom_core::{ObserveRequest, Platform, format_monitors, format_outline, format_windows};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "fathom",
    about = "Fathom: see what is on screen (read-only in M1)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List monitors and their layout relative to the primary.
    Monitors {
        #[arg(long)]
        json: bool,
    },
    /// List visible top-level windows.
    Windows {
        #[arg(long)]
        json: bool,
    },
    /// Print the UI Automation tree of a window, optionally with a screenshot.
    Observe {
        /// Window title substring (default: the foreground window).
        #[arg(long)]
        window: Option<String>,
        #[arg(long, default_value_t = 12)]
        depth: usize,
        #[arg(long, default_value_t = 2000)]
        max_nodes: usize,
        /// Time budget for the tree walk, in milliseconds.
        #[arg(long, default_value_t = 3000)]
        budget_ms: u64,
        #[arg(long)]
        json: bool,
        /// Write a PNG screenshot here.
        #[arg(long)]
        screenshot: Option<PathBuf>,
        /// Screenshot this monitor id instead of the target window.
        #[arg(long)]
        monitor: Option<String>,
        /// Skip the UI tree (monitors, windows, screenshot only).
        #[arg(long)]
        no_tree: bool,
    },
}

#[cfg(windows)]
fn platform() -> impl Platform + PlatformExt {
    fathom_platform_win::WinPlatform::new()
}

/// Cheap listings that do not need a full observation.
trait PlatformExt {
    fn monitors(&self) -> Result<Vec<fathom_core::MonitorInfo>>;
    fn windows(&self) -> Result<Vec<fathom_core::WindowInfo>>;
}

#[cfg(windows)]
impl PlatformExt for fathom_platform_win::WinPlatform {
    fn monitors(&self) -> Result<Vec<fathom_core::MonitorInfo>> {
        Ok(fathom_platform_win::WinPlatform::monitors(self)?)
    }
    fn windows(&self) -> Result<Vec<fathom_core::WindowInfo>> {
        Ok(fathom_platform_win::WinPlatform::windows(self)?)
    }
}

#[cfg(not(windows))]
fn platform() -> impl Platform + PlatformExt {
    struct Unsupported;
    impl Platform for Unsupported {
        fn observe(
            &self,
            _: &ObserveRequest,
        ) -> Result<fathom_core::Observation, fathom_core::PlatformError> {
            Err(fathom_core::PlatformError::Unavailable(
                "only Windows is implemented in M1".into(),
            ))
        }
    }
    impl PlatformExt for Unsupported {
        fn monitors(&self) -> Result<Vec<fathom_core::MonitorInfo>> {
            bail!("only Windows is implemented in M1")
        }
        fn windows(&self) -> Result<Vec<fathom_core::WindowInfo>> {
            bail!("only Windows is implemented in M1")
        }
    }
    Unsupported
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let p = platform();
    match cli.cmd {
        Cmd::Monitors { json } => {
            let m = p.monitors()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&m)?);
            } else {
                print!("{}", format_monitors(&m));
            }
        }
        Cmd::Windows { json } => {
            let w = p.windows()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&w)?);
            } else {
                print!("{}", format_windows(&w));
            }
        }
        Cmd::Observe {
            window,
            depth,
            max_nodes,
            budget_ms,
            json,
            screenshot,
            monitor,
            no_tree,
        } => {
            let started = std::time::Instant::now();
            let req = ObserveRequest {
                window_title: window,
                depth,
                max_nodes,
                time_budget_ms: budget_ms,
                include_tree: !no_tree,
                screenshot,
                monitor,
            };
            let obs = p.observe(&req)?;
            let total = started.elapsed().as_secs_f64() * 1000.0;
            if json {
                println!("{}", serde_json::to_string_pretty(&obs)?);
                eprintln!("total {total:.1} ms");
                return Ok(());
            }
            print!("{}", format_monitors(&obs.monitors));
            if let Some(e) = &obs.ui_error {
                println!("ui: {e}");
            }
            if let Some(t) = &obs.ui_tree {
                println!(
                    "window 0x{:x} '{}' nodes {}{}",
                    t.window_id,
                    t.window_title,
                    t.node_count,
                    t.note
                        .as_deref()
                        .map(|n| format!(" ({n})"))
                        .unwrap_or_default()
                );
                print!("{}", format_outline(&t.root));
            }
            if let Some(s) = &obs.screenshot {
                println!("screenshot: {}", s.display());
            }
            println!("timings:");
            print!("{}", obs.format_timings());
            println!("  {:<12} {:>8.1} ms", "total", total);
        }
    }
    Ok(())
}
