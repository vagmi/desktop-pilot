//! Action policy. Every action, from the CLI, a script or the model, is judged here before
//! it reaches an input backend. The decision rests on the app and the target element, never
//! only on what the model says it is doing.
//!
//! Pure logic with no platform code, so it is fully unit-tested.

use serde::Serialize;

/// Apps the agent never acts in, by bundle ID (goal.md §6.7).
pub const BLOCKED_BUNDLES: &[&str] = &[
    "com.apple.systempreferences",
    "com.apple.Settings",
    "com.apple.keychainaccess",
    "com.apple.Passwords",
    "com.1password.1password",
    "com.agilebits.onepassword7",
    "com.bitwarden.desktop",
    "com.lastpass.LastPass",
    "com.dashlane.dashlanephonefinal",
];

/// Words in a target's label that make an action need the user's confirmation: sending,
/// posting, deleting, buying, accepting terms, installing, changing permissions, signing in.
const CONFIRM_WORDS: &[&str] = &[
    "send",
    "post",
    "publish",
    "share",
    "reply",
    "submit",
    "delete",
    "remove",
    "erase",
    "trash",
    "discard",
    "buy",
    "pay",
    "purchase",
    "order",
    "checkout",
    "subscribe",
    "donate",
    "transfer",
    "accept",
    "agree",
    "allow",
    "install",
    "update",
    "sign in",
    "log in",
    "login",
    "sign up",
    "authorize",
    "grant",
    "confirm",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Press,
    SetValue,
    Focus,
    Select,
    Scroll,
    /// Any other AX action, e.g. AXShowMenu.
    AxAction,
    Type,
    Click,
}

impl ActionKind {
    /// Actions that put text into the target.
    pub fn enters_text(self) -> bool {
        matches!(self, Self::SetValue | Self::Type)
    }

    /// Actions that can trigger whatever the target does (submit, send...).
    pub fn activates(self) -> bool {
        matches!(self, Self::Press | Self::Click | Self::AxAction)
    }
}

/// What is about to happen, described by facts we observed, not by the model.
#[derive(Debug, Clone, Serialize)]
pub struct ProposedAction {
    pub kind: ActionKind,
    pub app_name: String,
    /// Bundle ID, or the executable path for an app with no bundle.
    pub bundle_id: Option<String>,
    pub pid: i32,
    pub target_role: Option<String>,
    pub target_label: Option<String>,
    /// The target is a secure (password) text field.
    pub target_secure: bool,
    /// Text being entered, for SetValue and Type.
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "decision", content = "reason", rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Confirm(String),
    Block(String),
}

/// The user's policy.
#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// Apps the user approved, by bundle ID, or by executable path for apps with no bundle.
    /// `None` allows any app that isn't blocked (development only; the app always sets a
    /// list).
    pub allowed_bundles: Option<Vec<String>>,
    /// Extra blocked bundle IDs on top of [`BLOCKED_BUNDLES`].
    pub extra_blocked: Vec<String>,
}

impl Policy {
    pub fn allow_only<I: IntoIterator<Item = S>, S: Into<String>>(bundles: I) -> Self {
        Self {
            allowed_bundles: Some(bundles.into_iter().map(Into::into).collect()),
            ..Self::default()
        }
    }

    pub fn is_blocked_app(&self, bundle_id: Option<&str>) -> bool {
        let Some(b) = bundle_id else { return false };
        BLOCKED_BUNDLES.iter().any(|x| x.eq_ignore_ascii_case(b))
            || self.extra_blocked.iter().any(|x| x.eq_ignore_ascii_case(b))
    }

    /// Whether the agent may use an app at all, including reading its window: what it
    /// reads goes to the model.
    pub fn app_decision(&self, app_name: &str, bundle_id: Option<&str>) -> Decision {
        if self.is_blocked_app(bundle_id) {
            return Decision::Block(format!(
                "{app_name} is blocked: the agent never reads or acts in it"
            ));
        }
        if let Some(allowed) = &self.allowed_bundles {
            let ok = bundle_id.is_some_and(|b| allowed.iter().any(|x| x.eq_ignore_ascii_case(b)));
            if !ok {
                return Decision::Block(format!("{app_name} is not in the approved apps"));
            }
        }
        Decision::Allow
    }

    pub fn evaluate(&self, a: &ProposedAction) -> Decision {
        if let d @ Decision::Block(_) = self.app_decision(&a.app_name, a.bundle_id.as_deref()) {
            return d;
        }
        if a.target_secure && (a.kind.enters_text() || a.kind == ActionKind::Focus) {
            return Decision::Block(
                "the target is a password field; the user must fill it in".into(),
            );
        }
        if a.kind.activates()
            && let Some(word) = a.target_label.as_deref().and_then(sensitive_word)
        {
            return Decision::Confirm(format!(
                "\"{}\" looks like it will {word} something",
                a.target_label.as_deref().unwrap_or_default()
            ));
        }
        Decision::Allow
    }
}

/// The first confirmation word found in `label`, matched on word boundaries.
fn sensitive_word(label: &str) -> Option<&'static str> {
    let lower = label.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let joined = words.join(" ");
    CONFIRM_WORDS.iter().copied().find(|w| {
        if w.contains(' ') {
            format!(" {joined} ").contains(&format!(" {w} "))
        } else {
            words.contains(w)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(kind: ActionKind, bundle: &str, label: &str) -> ProposedAction {
        ProposedAction {
            kind,
            app_name: "App".into(),
            bundle_id: Some(bundle.into()),
            pid: 1,
            target_role: Some("AXButton".into()),
            target_label: Some(label.into()),
            target_secure: false,
            text: None,
        }
    }

    #[test]
    fn blocked_apps_always_blocked() {
        let p = Policy::default();
        let d = p.evaluate(&action(
            ActionKind::Press,
            "com.1password.1password",
            "Open",
        ));
        assert!(matches!(d, Decision::Block(_)));
        // Even if the user put it on the allowlist.
        let p = Policy::allow_only(["com.apple.keychainaccess"]);
        assert!(matches!(
            p.evaluate(&action(
                ActionKind::Press,
                "com.apple.keychainaccess",
                "Open"
            )),
            Decision::Block(_)
        ));
    }

    #[test]
    fn allowlist_enforced() {
        let p = Policy::allow_only(["dev.desktop-pilot.testapp"]);
        assert_eq!(
            p.evaluate(&action(
                ActionKind::Press,
                "dev.desktop-pilot.testapp",
                "Increment"
            )),
            Decision::Allow
        );
        assert!(matches!(
            p.evaluate(&action(ActionKind::Press, "com.apple.TextEdit", "Bold")),
            Decision::Block(_)
        ));
        let mut no_bundle = action(ActionKind::Press, "x", "Ok");
        no_bundle.bundle_id = None;
        assert!(matches!(p.evaluate(&no_bundle), Decision::Block(_)));
        // An unbundled app is approved by its executable path.
        let p = Policy::allow_only(["/Users/me/bin/mdedit"]);
        assert_eq!(
            p.evaluate(&action(
                ActionKind::Press,
                "/Users/me/bin/mdedit",
                "Rectangle"
            )),
            Decision::Allow
        );
    }

    #[test]
    fn sensitive_targets_need_confirmation() {
        let p = Policy::default();
        for label in [
            "Send",
            "Delete Message",
            "Buy now",
            "Sign In",
            "I Agree",
            "Pay $20.00",
        ] {
            assert!(
                matches!(
                    p.evaluate(&action(ActionKind::Press, "a.b", label)),
                    Decision::Confirm(_)
                ),
                "{label}"
            );
        }
        // Word boundaries: "Sender" and "Postcode" are not "send" and "post".
        for label in ["Sender", "Postcode", "Increment", "Greet"] {
            assert_eq!(
                p.evaluate(&action(ActionKind::Press, "a.b", label)),
                Decision::Allow,
                "{label}"
            );
        }
        // Entering text into a field labelled "Send to" is not itself sending.
        assert_eq!(
            p.evaluate(&action(ActionKind::SetValue, "a.b", "Send to")),
            Decision::Allow
        );
    }

    #[test]
    fn secure_fields() {
        let p = Policy::default();
        let mut a = action(ActionKind::SetValue, "a.b", "Password");
        a.target_secure = true;
        assert!(matches!(p.evaluate(&a), Decision::Block(_)));
        a.kind = ActionKind::Type;
        assert!(matches!(p.evaluate(&a), Decision::Block(_)));
        a.kind = ActionKind::Focus;
        assert!(matches!(p.evaluate(&a), Decision::Block(_)));
    }
}
