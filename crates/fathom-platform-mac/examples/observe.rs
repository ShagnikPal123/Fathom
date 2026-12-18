//! Dump the frontmost app's accessibility outline. Run on a Mac:
//!   cargo run -p fathom-platform-mac --example observe [-- --screenshot]
//! Grant your terminal Accessibility (and Screen Recording for --screenshot) first.
use fathom_platform_mac::*;

fn dump(n: &UiNode, depth: usize) {
    println!(
        "{}[{}] {} {:?}{}{}",
        "  ".repeat(depth),
        n.ref_id,
        n.role,
        n.name,
        n.value
            .as_ref()
            .map(|v| format!(" = {v:?}"))
            .unwrap_or_default(),
        if n.secure { " (secure, hidden)" } else { "" }
    );
    for c in &n.children {
        dump(c, depth + 1);
    }
}

fn main() {
    let p = match MacPlatform::new() {
        Ok(p) => p,
        Err(e) => return eprintln!("{e}"),
    };
    println!("{:#?}", p.capabilities());
    let shot = std::env::args().any(|a| a == "--screenshot");
    match p.observe(ObserveRequest {
        screenshot: shot,
        ..Default::default()
    }) {
        Ok(o) => {
            println!("monitors: {:?}", o.monitors);
            for n in &o.tree {
                dump(n, 0);
            }
            if let Some(i) = o.screenshot {
                println!(
                    "screenshot {}x{} ({} bytes)",
                    i.width,
                    i.height,
                    i.bgra.len()
                );
            }
        }
        Err(e) => eprintln!("observe failed: {e}"),
    }
}
