//! The host side of `__host_call(op, json)`. Every effectful op is gated here.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pilot_ax::{Element, Node, Query, RunningApp, SnapshotOptions};
use pilot_core::Button;
use pilot_safety::{ActionKind, Decision, Policy, ProposedAction};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{ActionRecord, ComputerUseFn, ConfirmFn, Limits, StopHandle};

pub(crate) struct State {
    policy: Policy,
    limits: Limits,
    confirm: ConfirmFn,
    computer_use: Option<ComputerUseFn>,
    stop: StopHandle,
    deadline: Instant,
    abort: Arc<AtomicBool>,
    abort_reason: Option<String>,
    pub(crate) actions: Vec<ActionRecord>,
    pub(crate) logs: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct JsQuery {
    text: Option<String>,
    role: Option<String>,
    id: Option<String>,
    value: Option<String>,
    exact: bool,
    visible: bool,
    nth: Option<usize>,
}

impl JsQuery {
    fn to_query(&self) -> Query {
        Query {
            text: self.text.clone(),
            role: self.role.clone(),
            exact: self.exact,
            identifier: self.id.clone(),
            value: self.value.clone(),
            visible_only: self.visible,
        }
    }
}

#[derive(Deserialize)]
struct ActArgs {
    app: String,
    query: JsQuery,
    op: String,
    attr: Option<String>,
    value: Option<Value>,
    name: Option<String>,
}

type HostResult = Result<String, String>;

impl State {
    pub(crate) fn new(
        policy: Policy,
        limits: Limits,
        confirm: ConfirmFn,
        computer_use: Option<ComputerUseFn>,
        stop: StopHandle,
        deadline: Instant,
    ) -> Self {
        Self {
            policy,
            limits,
            confirm,
            computer_use,
            stop,
            deadline,
            abort: Arc::new(AtomicBool::new(false)),
            abort_reason: None,
            actions: Vec::new(),
            logs: Vec::new(),
        }
    }

    pub(crate) fn abort_flag(&self) -> Arc<AtomicBool> {
        self.abort.clone()
    }

    pub(crate) fn abort_reason(&self) -> Option<String> {
        self.abort_reason.clone()
    }

    /// End the script. The interrupt handler fires at the next check, and every later host
    /// call is refused, so a `catch` block can't keep acting.
    fn abort(&mut self, reason: String) -> String {
        if self.abort_reason.is_none() {
            self.abort_reason = Some(reason.clone());
        }
        self.abort.store(true, Ordering::SeqCst);
        reason
    }

    fn check_running(&mut self) -> Result<(), String> {
        if let Some(r) = &self.abort_reason {
            return Err(format!("script ended: {r}"));
        }
        if self.stop.is_stopped() {
            return Err(self.abort("stopped by the user".into()));
        }
        if Instant::now() > self.deadline {
            return Err(self.abort(format!("timed out after {:?}", self.limits.timeout)));
        }
        Ok(())
    }

    pub(crate) fn call(&mut self, op: &str, args: &str) -> HostResult {
        self.check_running()?;
        let args: Value =
            serde_json::from_str(args).map_err(|e| format!("bad arguments to {op}: {e}"))?;
        match op {
            "log" => {
                let msg = args["message"].as_str().unwrap_or_default();
                self.logs.push(msg.chars().take(2000).collect());
                Ok("null".into())
            }
            "sleep" => {
                let ms = args["ms"].as_u64().unwrap_or(0).min(5000);
                self.sleep(Duration::from_millis(ms))?;
                Ok("null".into())
            }
            "apps" => {
                // Only apps the script may use.
                let apps: Vec<_> = pilot_ax::running_apps()
                    .into_iter()
                    .filter(|a| {
                        self.policy.app_decision(&a.name, a.bundle_id.as_deref()) == Decision::Allow
                    })
                    .collect();
                Ok(json!(apps).to_string())
            }
            "app" => {
                let spec = args["spec"].as_str().unwrap_or_default();
                let app = self.resolve(spec)?;
                Ok(json!(app).to_string())
            }
            "find" => {
                let app = self.resolve(args["app"].as_str().unwrap_or_default())?;
                let q: JsQuery =
                    serde_json::from_value(args["query"].clone()).map_err(|e| e.to_string())?;
                let snap = pilot_ax::snapshot_app(app.pid, SnapshotOptions::default());
                let hits: Vec<&Node> = snap.find(&q.to_query());
                Ok(serde_json::to_string(&hits).map_err(|e| e.to_string())?)
            }
            "wait" => self.wait(&args),
            "act" => {
                let a: ActArgs =
                    serde_json::from_value(args).map_err(|e| format!("bad act arguments: {e}"))?;
                self.act(a)
            }
            "type" => self.type_text(&args),
            "computer_use" => {
                let goal = args["goal"].as_str().unwrap_or_default().to_owned();
                let Some(cu) = self.computer_use.as_mut() else {
                    return Err("computer use is not connected yet (arrives with the Gemini provider in M1)".into());
                };
                let summary = cu(&goal)?;
                Ok(json!(summary).to_string())
            }
            other => Err(format!("unknown host op {other:?}")),
        }
    }

    /// Resolve an app the script may use. A blocked or unapproved app ends the script,
    /// before anything is read from it.
    fn resolve(&mut self, spec: &str) -> Result<RunningApp, String> {
        let app = resolve_any(spec)?;
        match self
            .policy
            .app_decision(&app.name, app.bundle_id.as_deref())
        {
            Decision::Block(reason) => Err(self.abort(format!("blocked: {reason}"))),
            _ => Ok(app),
        }
    }

    fn sleep(&mut self, d: Duration) -> Result<(), String> {
        let end = Instant::now() + d;
        while Instant::now() < end {
            self.check_running()?;
            std::thread::sleep(Duration::from_millis(20).min(end - Instant::now()));
        }
        Ok(())
    }

    fn wait(&mut self, args: &Value) -> HostResult {
        let app = self.resolve(args["app"].as_str().unwrap_or_default())?;
        let q: JsQuery =
            serde_json::from_value(args["query"].clone()).map_err(|e| e.to_string())?;
        let timeout =
            Duration::from_millis(args["timeout_ms"].as_u64().unwrap_or(3000).min(60_000));
        let end = Instant::now() + timeout;
        let query = q.to_query();
        loop {
            let snap = pilot_ax::snapshot_app(app.pid, SnapshotOptions::default());
            if let Some(n) = snap.find(&query).first() {
                return serde_json::to_string(n).map_err(|e| e.to_string());
            }
            if Instant::now() >= end {
                return Err(format!("waited {timeout:?}: nothing matched"));
            }
            self.sleep(Duration::from_millis(50))?;
        }
    }

    /// Gate an action. Ok(decision) to go ahead; Err to end the script.
    fn gate(
        &mut self,
        op: &str,
        app: &RunningApp,
        pa: &ProposedAction,
    ) -> Result<Decision, String> {
        if self.actions.len() >= self.limits.max_actions {
            return Err(self.abort(format!(
                "action limit reached ({})",
                self.limits.max_actions
            )));
        }
        let decision = self.policy.evaluate(pa);
        let refusal = match &decision {
            Decision::Allow => None,
            Decision::Confirm(reason) => {
                if (self.confirm)(pa, reason) {
                    None
                } else {
                    Some(format!("the user declined: {reason}"))
                }
            }
            Decision::Block(reason) => Some(format!("blocked: {reason}")),
        };
        if let Some(why) = refusal {
            self.record(op, app, pa, decision, why.clone(), 0.0);
            return Err(self.abort(why));
        }
        Ok(decision)
    }

    fn record(
        &mut self,
        op: &str,
        app: &RunningApp,
        pa: &ProposedAction,
        decision: Decision,
        outcome: String,
        ms: f64,
    ) {
        let target = match (&pa.target_role, &pa.target_label) {
            (Some(r), Some(l)) => Some(format!("{r} {l:?}")),
            (Some(r), None) => Some(r.clone()),
            (None, l) => l.clone(),
        };
        self.actions.push(ActionRecord {
            op: op.into(),
            app: app.name.clone(),
            target,
            decision,
            outcome,
            ms,
        });
    }

    fn act(&mut self, a: ActArgs) -> HostResult {
        let app = self.resolve(&a.app)?;
        let snap = pilot_ax::snapshot_app(app.pid, SnapshotOptions::default());
        let hits = snap.find(&a.query.to_query());
        let node = match a.query.nth {
            Some(i) => hits
                .get(i)
                .copied()
                .ok_or_else(|| format!("no match #{i} any more"))?,
            None if hits.len() == 1 => hits[0],
            None => return Err(format!("{} elements match; pass nth", hits.len())),
        };
        let el = node.element.clone().ok_or("element missing")?;

        let kind = match (a.op.as_str(), a.attr.as_deref(), &a.value) {
            ("press", ..) => ActionKind::Press,
            ("click", ..) => ActionKind::Click,
            ("action", ..) => ActionKind::AxAction,
            ("select_text", ..) => ActionKind::Focus,
            ("set", Some("AXValue"), Some(Value::Number(_))) => ActionKind::Scroll,
            ("set", Some("AXValue"), _) => ActionKind::SetValue,
            ("set", Some("AXFocused"), _) => ActionKind::Focus,
            ("set", Some("AXSelected"), _) => ActionKind::Select,
            ("set", other, _) => return Err(format!("setting {other:?} is not supported")),
            (other, ..) => return Err(format!("unknown action {other:?}")),
        };
        let pa = ProposedAction {
            kind,
            app_name: app.name.clone(),
            bundle_id: app.bundle_id.clone(),
            pid: app.pid,
            target_role: Some(node.role.clone()),
            target_label: node.label.clone().or_else(|| node.identifier.clone()),
            target_secure: node.secure,
            text: match (&kind, &a.value) {
                (ActionKind::SetValue, Some(Value::String(s))) => Some(s.clone()),
                _ => None,
            },
        };
        let decision = self.gate(&a.op, &app, &pa)?;

        let t = Instant::now();
        let result: Result<&str, String> = match kind {
            ActionKind::Press => press(&el, node),
            ActionKind::AxAction => {
                let name = a.name.as_deref().ok_or("action needs a name")?;
                el.perform(name)
                    .map(|_| "AX action")
                    .map_err(|e| format!("{name} failed: {e}"))
            }
            ActionKind::Click => {
                if node.actions.iter().any(|x| x == "AXPress") {
                    press(&el, node)
                } else if !self.limits.allow_foreground {
                    Err("this element has no AX action and needs a pointer click; use pilot.computerUse(...)".into())
                } else if !node.visible {
                    Err("element is not visible; scroll it into view first".into())
                } else {
                    let p = node.bounds.ok_or("element has no bounds")?.center();
                    pilot_input::click(p, Button::Left, 1, pilot_input::Backend::Global)
                        .map(|_| "foreground click")
                        .map_err(|e| e.to_string())
                }
            }
            ActionKind::Focus if a.op == "select_text" => {
                // AX text ranges count UTF-16 units.
                let len = el.string("AXValue").map_or(0, |v| v.encode_utf16().count());
                let append = a.value.as_ref().and_then(Value::as_str) == Some("end");
                let (loc, n) = if append { (len, 0) } else { (0, len) };
                el.set_text_range(loc, n)
                    .map(|_| {
                        if append {
                            "insertion point at end"
                        } else {
                            "selected all text"
                        }
                    })
                    .map_err(|e| format!("setting the text selection failed: {e}"))
            }
            ActionKind::SetValue | ActionKind::Focus | ActionKind::Select | ActionKind::Scroll => {
                let attr = a.attr.as_deref().unwrap_or("AXValue");
                if !el.is_settable(attr) {
                    Err(format!("{attr} is not settable on this {}", node.role))
                } else {
                    match &a.value {
                        Some(Value::Bool(b)) => el.set_bool(attr, *b),
                        Some(Value::Number(n)) => el.set_number(attr, n.as_f64().unwrap_or(0.0)),
                        Some(Value::String(s)) => el.set_string(attr, s),
                        _ => return Err("set needs a value".into()),
                    }
                    .map(|_| "AX set")
                    .map_err(|e| format!("setting {attr} failed: {e}"))
                }
            }
            ActionKind::Type => unreachable!("typing goes through the type op"),
        };
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        match result {
            Ok(via) => {
                self.record(&a.op, &app, &pa, decision, format!("done via {via}"), ms);
                Ok(json!({ "ok": true, "via": via }).to_string())
            }
            Err(e) => {
                self.record(&a.op, &app, &pa, decision, format!("failed: {e}"), ms);
                Err(e)
            }
        }
    }

    fn type_text(&mut self, args: &Value) -> HostResult {
        let app = self.resolve(args["app"].as_str().unwrap_or_default())?;
        let text = args["text"].as_str().unwrap_or_default().to_owned();
        // Gate on the element that will receive the keys.
        let focused = Element::application(app.pid).element("AXFocusedUIElement");
        let (role, label, secure) = match &focused {
            Some(f) => (
                f.string("AXRole"),
                f.string("AXTitle")
                    .or_else(|| f.string("AXDescription"))
                    .or_else(|| f.string("AXPlaceholderValue")),
                f.string("AXSubrole").as_deref() == Some("AXSecureTextField"),
            ),
            None => (None, None, false),
        };
        let pa = ProposedAction {
            kind: ActionKind::Type,
            app_name: app.name.clone(),
            bundle_id: app.bundle_id.clone(),
            pid: app.pid,
            target_role: role,
            target_label: label,
            target_secure: secure,
            text: Some(text.clone()),
        };
        let decision = self.gate("type", &app, &pa)?;
        let t = Instant::now();
        let r = pilot_input::type_text(&text, pilot_input::Backend::Pid(app.pid))
            .map_err(|e| e.to_string());
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let outcome = match &r {
            Ok(()) => format!("typed {} chars in the background", text.chars().count()),
            Err(e) => format!("failed: {e}"),
        };
        self.record("type", &app, &pa, decision, outcome, ms);
        r.map(|_| json!({ "ok": true }).to_string())
    }
}

fn press(el: &Element, node: &Node) -> Result<&'static str, String> {
    if !node.actions.iter().any(|x| x == "AXPress") {
        return Err(format!(
            "this {} can't be pressed (actions: {:?})",
            node.role, node.actions
        ));
    }
    pilot_ax::press(el)
        .map(|_| "AXPress")
        .map_err(|e| format!("AXPress failed: {e}"))
}

fn resolve_any(spec: &str) -> Result<RunningApp, String> {
    pilot_ax::resolve_app(spec).ok_or_else(|| format!("no running app matches {spec:?}"))
}
