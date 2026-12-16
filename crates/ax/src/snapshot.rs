//! Compact snapshots of an app's focused window, and search over them.

use std::time::{Duration, Instant};

use pilot_core::ScreenRect;
use serde::Serialize;

use crate::element::Element;

#[derive(Debug, Clone, Copy)]
pub struct SnapshotOptions {
    pub max_depth: usize,
    pub max_nodes: usize,
    /// Keep unlabeled containers (groups, scroll areas) that the compact list drops.
    pub keep_unlabeled: bool,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        Self {
            max_depth: 40,
            max_nodes: 3000,
            keep_unlabeled: false,
        }
    }
}

/// One node in the compact list given to the model.
#[derive(Debug, Clone, Serialize)]
pub struct Node {
    /// Short ID, unique within this snapshot.
    pub id: u32,
    pub parent: Option<u32>,
    /// Number of kept ancestors (dropped containers don't count).
    pub depth: u16,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subrole: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<ScreenRect>,
    /// On screen: has a non-empty area inside its window and every enclosing scroll area.
    /// Rows scrolled out of view are in the tree but not visible; never click those.
    pub visible: bool,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    /// Secure text field: the value is never read.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub secure: bool,
    #[serde(skip)]
    pub element: Option<Element>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub pid: i32,
    pub window_title: Option<String>,
    pub window_frame: Option<ScreenRect>,
    pub nodes: Vec<Node>,
    /// Elements visited, including dropped ones.
    pub visited: usize,
    pub truncated: bool,
    #[serde(serialize_with = "ser_ms")]
    pub elapsed: Duration,
}

fn ser_ms<S: serde::Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_f64(d.as_secs_f64() * 1000.0)
}

const SECURE_SUBROLE: &str = "AXSecureTextField";

/// Roles worth showing even with no label, because they can be acted on.
fn is_actionable_role(role: &str) -> bool {
    matches!(
        role,
        "AXButton"
            | "AXCheckBox"
            | "AXRadioButton"
            | "AXPopUpButton"
            | "AXMenuButton"
            | "AXTextField"
            | "AXTextArea"
            | "AXComboBox"
            | "AXSlider"
            | "AXMenuItem"
            | "AXMenuBarItem"
            | "AXLink"
            | "AXTab"
            | "AXCell"
            | "AXRow"
            | "AXIncrementor"
            | "AXDisclosureTriangle"
            | "AXSearchField"
    )
}

/// The window to snapshot: focused, else main, else the first window.
pub fn target_window(app: &Element) -> Option<Element> {
    app.element("AXFocusedWindow")
        .or_else(|| app.element("AXMainWindow"))
        .or_else(|| app.elements("AXWindows").into_iter().next())
}

/// Snapshot the focused window of `pid` (falls back to the whole app if it has none).
pub fn snapshot_app(pid: i32, opts: SnapshotOptions) -> Snapshot {
    let app = Element::application(pid);
    let root = target_window(&app).unwrap_or_else(|| app.clone());
    snapshot_element(pid, &root, opts)
}

/// Traversal state for one element still to visit (explicit stack, no recursion).
struct Pending {
    el: Element,
    depth: usize,
    kept_depth: usize,
    /// Nearest kept ancestor.
    parent: Option<u32>,
    /// Visible area inherited from the window and enclosing scroll areas.
    clip: Option<ScreenRect>,
}

pub fn snapshot_element(pid: i32, root: &Element, opts: SnapshotOptions) -> Snapshot {
    let start = Instant::now();
    let mut nodes = Vec::new();
    let mut visited = 0usize;
    let mut truncated = false;
    let mut stack = vec![Pending {
        el: root.clone(),
        depth: 0,
        kept_depth: 0,
        parent: None,
        clip: None,
    }];

    while let Some(Pending {
        el,
        depth,
        kept_depth,
        parent,
        clip,
    }) = stack.pop()
    {
        if nodes.len() >= opts.max_nodes {
            truncated = true;
            break;
        }
        visited += 1;

        let role = el.string("AXRole").unwrap_or_default();
        let subrole = el.string("AXSubrole");
        let secure = subrole.as_deref() == Some(SECURE_SUBROLE);
        let label = el
            .string("AXTitle")
            .or_else(|| el.string("AXDescription"))
            .or_else(|| el.string("AXLabel"))
            .or_else(|| el.string("AXHelp"))
            .or_else(|| el.string("AXPlaceholderValue"));
        // Never read the value of a secure text field.
        let value = if secure { None } else { value_string(&el) };
        let identifier = el.string("AXIdentifier");
        let bounds = el.frame();
        let visible_rect = match (bounds, clip) {
            (Some(b), Some(c)) => b.intersection(&c),
            (Some(b), None) => (!b.is_empty()).then_some(b),
            (None, _) => None,
        };
        // Children are clipped by the window and by every scroll area they sit in.
        let child_clip = if depth == 0 || role == "AXScrollArea" {
            visible_rect.or(clip)
        } else {
            clip
        };

        let keep = depth == 0
            || opts.keep_unlabeled
            || label.is_some()
            || value.is_some()
            || identifier.is_some()
            || is_actionable_role(&role);

        let (my_id, child_kept_depth) = if keep {
            let id = nodes.len() as u32;
            nodes.push(Node {
                id,
                parent,
                depth: kept_depth as u16,
                bounds,
                visible: visible_rect.is_some(),
                enabled: el.bool("AXEnabled").unwrap_or(true),
                actions: el.action_names(),
                role,
                subrole,
                label: label.map(|s| truncate(&s, 200)),
                value: value.map(|s| truncate(&s, 200)),
                identifier,
                secure,
                element: Some(el.clone()),
            });
            (Some(id), kept_depth + 1)
        } else {
            (parent, kept_depth)
        };

        if depth < opts.max_depth {
            let children = el.elements("AXChildren");
            // Reverse so the first child is popped first (document order).
            for child in children.into_iter().rev() {
                stack.push(Pending {
                    el: child,
                    depth: depth + 1,
                    kept_depth: child_kept_depth,
                    parent: my_id,
                    clip: child_clip,
                });
            }
        } else {
            truncated = true;
        }
    }

    Snapshot {
        pid,
        window_title: root.string("AXTitle"),
        window_frame: root.frame(),
        nodes,
        visited,
        truncated,
        elapsed: start.elapsed(),
    }
}

fn value_string(el: &Element) -> Option<String> {
    use crate::element::AttrValue;
    match el.attr("AXValue").ok().flatten()? {
        AttrValue::String(s) if !s.is_empty() => Some(s),
        AttrValue::Number(n) => Some(format!("{n}")),
        AttrValue::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(max_chars).collect();
        t.push('…');
        t
    }
}

/// Search query over a snapshot.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Case-insensitive substring of label, value or identifier.
    pub text: Option<String>,
    /// Exact role, e.g. "AXButton".
    pub role: Option<String>,
    /// Exact match on the text instead of substring.
    pub exact: bool,
    /// Exact AXIdentifier.
    pub identifier: Option<String>,
    /// Exact value.
    pub value: Option<String>,
    /// Only elements that are on screen.
    pub visible_only: bool,
}

impl Query {
    pub fn matches(&self, n: &Node) -> bool {
        if let Some(id) = &self.identifier
            && n.identifier.as_deref() != Some(id.as_str())
        {
            return false;
        }
        if let Some(v) = &self.value
            && n.value.as_deref() != Some(v.as_str())
        {
            return false;
        }
        if self.visible_only && !n.visible {
            return false;
        }
        if let Some(role) = &self.role
            && !n.role.eq_ignore_ascii_case(role)
        {
            return false;
        }
        let Some(text) = &self.text else {
            return true;
        };
        let t = text.to_lowercase();
        [&n.label, &n.value, &n.identifier]
            .into_iter()
            .flatten()
            .any(|f| {
                let f = f.to_lowercase();
                if self.exact { f == t } else { f.contains(&t) }
            })
    }
}

impl Snapshot {
    pub fn find(&self, q: &Query) -> Vec<&Node> {
        self.nodes.iter().filter(|n| q.matches(n)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(role: &str, label: Option<&str>, value: Option<&str>) -> Node {
        Node {
            id: 0,
            parent: None,
            depth: 0,
            role: role.into(),
            subrole: None,
            label: label.map(Into::into),
            value: value.map(Into::into),
            identifier: None,
            bounds: None,
            visible: false,
            enabled: true,
            actions: vec![],
            secure: false,
            element: None,
        }
    }

    #[test]
    fn query_matching() {
        let n = node("AXButton", Some("Save Document"), None);
        assert!(
            Query {
                text: Some("save".into()),
                ..Default::default()
            }
            .matches(&n)
        );
        assert!(
            !Query {
                text: Some("save".into()),
                exact: true,
                ..Default::default()
            }
            .matches(&n)
        );
        assert!(
            Query {
                role: Some("axbutton".into()),
                ..Default::default()
            }
            .matches(&n)
        );
        assert!(
            !Query {
                role: Some("AXTextField".into()),
                ..Default::default()
            }
            .matches(&n)
        );
        let f = node("AXTextField", None, Some("hello"));
        assert!(
            Query {
                text: Some("HELLO".into()),
                ..Default::default()
            }
            .matches(&f)
        );
    }

    #[test]
    fn truncation() {
        assert_eq!(truncate("abc", 5), "abc");
        assert_eq!(truncate("abcdef", 3), "abc…");
        assert_eq!(truncate("ééé", 2), "éé…");
    }
}
