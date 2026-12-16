//! Running applications, via `NSWorkspace`.
//!
//! Threading: `NSWorkspace.runningApplications` is documented as thread-safe to read, but
//! it only refreshes when the main run loop turns. The CLI has no run loop, so it sees the
//! list as of launch, which is fine for one-shot commands.

use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct RunningApp {
    pub pid: i32,
    pub name: String,
    pub bundle_id: Option<String>,
    pub active: bool,
}

/// Apps that appear in the Dock (activation policy "regular").
pub fn running_apps() -> Vec<RunningApp> {
    let ws = NSWorkspace::sharedWorkspace();
    let apps = ws.runningApplications();
    apps.iter()
        .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular)
        .filter(|a| !a.isTerminated())
        .map(|a| RunningApp {
            pid: a.processIdentifier(),
            name: a.localizedName().map(|s| s.to_string()).unwrap_or_default(),
            bundle_id: a.bundleIdentifier().map(|s| s.to_string()),
            active: a.isActive(),
        })
        .collect()
}

pub fn frontmost_app() -> Option<RunningApp> {
    let ws = NSWorkspace::sharedWorkspace();
    let a = ws.frontmostApplication()?;
    Some(RunningApp {
        pid: a.processIdentifier(),
        name: a.localizedName().map(|s| s.to_string()).unwrap_or_default(),
        bundle_id: a.bundleIdentifier().map(|s| s.to_string()),
        active: true,
    })
}

/// Resolve "pid", a bundle ID or an app name (case-insensitive) to a running app.
pub fn resolve_app(spec: &str) -> Option<RunningApp> {
    let apps = running_apps();
    if let Ok(pid) = spec.parse::<i32>() {
        return apps.into_iter().find(|a| a.pid == pid);
    }
    let lower = spec.to_lowercase();
    let by_bundle = apps
        .iter()
        .find(|a| a.bundle_id.as_deref().map(str::to_lowercase) == Some(lower.clone()));
    if let Some(a) = by_bundle {
        return Some(a.clone());
    }
    apps.into_iter().find(|a| a.name.to_lowercase() == lower)
}
