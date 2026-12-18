//! `fathom://` links: `fathom://do?task=open%20notes` runs a task, `fathom://ask` opens the
//! input box. Parsing is pure so it is tested everywhere; the Windows registry hookup lives in
//! the app (`fathom register-url`).

/// What a `fathom://` link asks for, as a `fathom` command line (without the program name).
pub fn url_to_argv(url: &str) -> Result<Vec<String>, String> {
    let rest = url
        .trim()
        .strip_prefix("fathom://")
        .or_else(|| url.trim().strip_prefix("FATHOM://"))
        .ok_or_else(|| format!("not a fathom:// link: {url}"))?;
    let (verb, query) = rest.split_once('?').unwrap_or((rest, ""));
    let verb = verb.trim_matches('/').to_lowercase();
    let param = |name: &str| -> Option<String> {
        query.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (k == name).then(|| percent_decode(v))
        })
    };
    match verb.as_str() {
        "do" | "run" | "task" => {
            let t = param("task")
                .or_else(|| param("text"))
                .or_else(|| param("q"))
                .filter(|t| !t.trim().is_empty())
                .ok_or("fathom://do needs ?task=<what to do>")?;
            let mut v = vec!["do".to_string(), t];
            if let Some(e) = param("effort") {
                v.push("--effort".into());
                v.push(e);
            }
            Ok(v)
        }
        "stop" | "kill" => Ok(vec!["stop".into()]),
        "doctor" => Ok(vec!["doctor".into()]),
        "" | "ask" | "open" => Ok(vec!["tray".into()]),
        other => Err(format!(
            "unknown fathom:// action '{other}' (do | stop | doctor | ask)"
        )),
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn do_link_decodes_the_task() {
        assert_eq!(
            url_to_argv("fathom://do?task=open%20notes%20and+type%20hi").unwrap(),
            vec!["do", "open notes and type hi"]
        );
    }
    #[test]
    fn effort_is_passed_on() {
        let v = url_to_argv("fathom://do?task=x&effort=instant").unwrap();
        assert_eq!(v, vec!["do", "x", "--effort", "instant"]);
    }
    #[test]
    fn simple_verbs_and_errors() {
        assert_eq!(url_to_argv("fathom://stop").unwrap(), vec!["stop"]);
        assert_eq!(url_to_argv("fathom://ask/").unwrap(), vec!["tray"]);
        assert!(url_to_argv("fathom://do").is_err());
        assert!(url_to_argv("fathom://nope").is_err());
        assert!(url_to_argv("https://x").is_err());
    }
    #[test]
    fn bad_percent_escape_is_kept() {
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
        assert_eq!(percent_decode("%41"), "A");
    }
}
