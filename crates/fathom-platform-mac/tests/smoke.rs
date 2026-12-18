//! Runs on any host; on macOS it also exercises the real constructor without needing
//! permissions (CI runners have none), so it only asserts "does not panic / fails cleanly".
use fathom_platform_mac::*;

#[test]
fn constructs_or_fails_cleanly() {
    match MacPlatform::new() {
        Ok(p) => {
            let caps = p.capabilities();
            // On CI Accessibility is not granted: observe must return a clean error, not crash.
            if !caps.accessibility_trusted {
                assert!(matches!(
                    p.observe(ObserveRequest::default()),
                    Err(Error::AccessibilityNotTrusted)
                ));
            }
            p.release_all();
        }
        Err(e) => assert!(matches!(e, Error::NotMacos)),
    }
}
