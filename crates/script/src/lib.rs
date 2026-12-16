//! Runs model-written JavaScript in a QuickJS sandbox against the `pilot` API.
//!
//! The sandbox has no file, network, process or module access: QuickJS ships none of that
//! unless a host adds it, and we add only `__host_call`. Every action the script asks for is
//! judged by [`pilot_safety::Policy`] first.
//!
//! A blocked action, a declined confirmation, or a hit limit **ends the script**: the host
//! sets an abort flag, which makes QuickJS's interrupt handler fire. QuickJS interrupts are
//! uncatchable, so a script can't `try` its way around a refusal.
//!
//! QuickJS is a pure interpreter (no JIT), so it needs no hardened-runtime exceptions.
//!
//! Threading: a runner is single-threaded and blocks while the script runs. Run it on the
//! agent's worker thread; [`StopHandle`] can stop it from any thread.

mod host;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pilot_safety::{Decision, Policy, ProposedAction};
use rquickjs::{Context, Exception, Function, Runtime};
use serde::Serialize;

const PRELUDE: &str = include_str!("prelude.js");

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_actions: usize,
    pub timeout: Duration,
    pub memory_bytes: usize,
    pub stack_bytes: usize,
    /// Let `click()` fall back to a real (foreground) click when there is no AX action.
    pub allow_foreground: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_actions: 50,
            timeout: Duration::from_secs(60),
            memory_bytes: 64 << 20,
            stack_bytes: 1 << 20,
            allow_foreground: false,
        }
    }
}

/// Stops a running script from another thread (Stop button, hotkey, double Escape).
#[derive(Clone, Default)]
pub struct StopHandle(Arc<AtomicBool>);

impl StopHandle {
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Asks the user to approve an action. Returns true if approved.
pub type ConfirmFn = Box<dyn FnMut(&ProposedAction, &str) -> bool>;
/// Runs one computer-use step for a sub-goal and returns a summary.
pub type ComputerUseFn = Box<dyn FnMut(&str) -> Result<String, String>>;

/// One action the script attempted.
#[derive(Debug, Clone, Serialize)]
pub struct ActionRecord {
    pub op: String,
    pub app: String,
    pub target: Option<String>,
    pub decision: Decision,
    pub outcome: String,
    pub ms: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub ok: bool,
    /// The script's return value, as JSON.
    pub result: Option<serde_json::Value>,
    pub error: Option<String>,
    /// Why the script was ended by the host, if it was.
    pub aborted: Option<String>,
    pub actions: Vec<ActionRecord>,
    pub logs: Vec<String>,
    pub elapsed_ms: f64,
}

pub struct Runner {
    pub policy: Policy,
    pub limits: Limits,
    pub confirm: ConfirmFn,
    pub computer_use: Option<ComputerUseFn>,
    pub stop: StopHandle,
}

impl Runner {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            limits: Limits::default(),
            // Default: decline anything that needs confirmation.
            confirm: Box::new(|_, _| false),
            computer_use: None,
            stop: StopHandle::default(),
        }
    }

    /// Run `code` as the body of a function: `return` gives the result.
    pub fn run(self, code: &str) -> Report {
        let start = Instant::now();
        let deadline = start + self.limits.timeout;
        let state = host::State::new(
            self.policy,
            self.limits.clone(),
            self.confirm,
            self.computer_use,
            self.stop.clone(),
            deadline,
        );
        let shared = std::rc::Rc::new(std::cell::RefCell::new(state));

        let outcome = (|| -> Result<Option<serde_json::Value>, String> {
            let rt = Runtime::new().map_err(|e| e.to_string())?;
            rt.set_memory_limit(self.limits.memory_bytes);
            rt.set_max_stack_size(self.limits.stack_bytes);
            {
                let stop = self.stop.clone();
                let abort = shared.borrow().abort_flag();
                rt.set_interrupt_handler(Some(Box::new(move || {
                    stop.is_stopped() || abort.load(Ordering::SeqCst) || Instant::now() > deadline
                })));
            }
            let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
            ctx.with(|ctx| {
                let st = shared.clone();
                let f = Function::new(ctx.clone(), move |ctx: rquickjs::Ctx<'_>, op: String, args: String| {
                    // A RefCell borrow is safe: host calls never re-enter JavaScript.
                    let r = st.borrow_mut().call(&op, &args);
                    r.map_err(|msg| Exception::throw_message(&ctx, &msg))
                })
                .map_err(|e| e.to_string())?;
                ctx.globals().set("__host_call", f).map_err(|e| e.to_string())?;
                ctx.eval::<(), _>(PRELUDE).map_err(|e| js_error(&ctx, e))?;

                let wrapped = format!(
                    "(() => {{ const __r = (function() {{\n\"use strict\";\n{code}\n}})(); return JSON.stringify(__r === undefined ? null : __r); }})()"
                );
                let json: String = ctx.eval(wrapped).map_err(|e| js_error(&ctx, e))?;
                Ok(serde_json::from_str(&json).ok())
            })
        })();

        let state = shared.borrow();
        let aborted = state.abort_reason().or_else(|| {
            if self.stop.is_stopped() {
                Some("stopped by the user".into())
            } else if Instant::now() > deadline {
                Some(format!("timed out after {:?}", self.limits.timeout))
            } else {
                None
            }
        });
        let (result, error) = match outcome {
            Ok(v) if aborted.is_none() => (v, None),
            Ok(v) => (v, None),
            Err(e) => (None, Some(e)),
        };
        Report {
            ok: error.is_none() && aborted.is_none(),
            result,
            error,
            aborted,
            actions: state.actions.clone(),
            logs: state.logs.clone(),
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        }
    }
}

/// Message and stack of a thrown JS value.
fn js_error(ctx: &rquickjs::Ctx<'_>, e: rquickjs::Error) -> String {
    if !e.is_exception() {
        return e.to_string();
    }
    let v = ctx.catch();
    if let Some(ex) = v.as_object().cloned().and_then(Exception::from_object) {
        let msg = ex.message().unwrap_or_default();
        match ex.stack() {
            Some(stack) if !stack.trim().is_empty() => format!("{msg}\n{}", stack.trim_end()),
            _ => msg,
        }
    } else if let Some(s) = v.as_string().and_then(|s| s.to_string().ok()) {
        s
    } else {
        format!("uncaught {}", v.type_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(code: &str) -> Report {
        Runner::new(Policy::default()).run(code)
    }

    #[test]
    fn returns_value() {
        let r = run("return { a: 1 + 2, s: 'x'.repeat(3) };");
        assert!(r.ok, "{r:?}");
        assert_eq!(r.result, Some(serde_json::json!({ "a": 3, "s": "xxx" })));
    }

    #[test]
    fn logs() {
        let r = run("pilot.log('hello', { n: 1 }); console.log('two');");
        assert_eq!(r.logs, vec!["hello {\"n\":1}".to_string(), "two".into()]);
    }

    #[test]
    fn errors_are_reported() {
        let r = run("throw new Error('boom');");
        assert!(!r.ok);
        assert!(r.error.unwrap().starts_with("boom"));
    }

    #[test]
    fn no_host_escape_hatches() {
        // Nothing beyond the pilot API: no require, no std/os modules, no raw host call.
        let r = run(
            "return [typeof require, typeof process, typeof std, typeof os, typeof __host_call, typeof fetch];",
        );
        assert_eq!(
            r.result,
            Some(serde_json::json!([
                "undefined",
                "undefined",
                "undefined",
                "undefined",
                "undefined",
                "undefined"
            ]))
        );
    }

    #[test]
    fn pilot_is_frozen() {
        let r = run("try { pilot.app = null; } catch (e) { return 'frozen'; } return 'mutable';");
        assert_eq!(r.result, Some(serde_json::json!("frozen")));
    }

    #[test]
    fn infinite_loop_times_out() {
        let mut runner = Runner::new(Policy::default());
        runner.limits.timeout = Duration::from_millis(200);
        let r = runner.run("while (true) {}");
        assert!(!r.ok);
        assert!(r.aborted.unwrap().contains("timed out"));
    }

    #[test]
    fn stop_handle_stops() {
        let runner = Runner::new(Policy::default());
        let stop = runner.stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            stop.stop();
        });
        let r = runner.run("while (true) {}");
        assert_eq!(r.aborted.as_deref(), Some("stopped by the user"));
    }

    #[test]
    fn interrupt_is_uncatchable() {
        let mut runner = Runner::new(Policy::default());
        runner.limits.timeout = Duration::from_millis(200);
        let r =
            runner.run("for (;;) { try { while (true) {} } catch (e) { pilot.log('caught'); } }");
        assert!(r.aborted.is_some());
        assert!(
            r.logs.is_empty(),
            "the interrupt must not be catchable: {:?}",
            r.logs
        );
    }

    #[test]
    fn memory_limit() {
        let mut runner = Runner::new(Policy::default());
        runner.limits.memory_bytes = 8 << 20;
        let r = runner.run("let a = []; for (;;) a.push('x'.repeat(1 << 16));");
        assert!(!r.ok);
    }

    #[test]
    fn computer_use_not_connected() {
        let r = run("return pilot.computerUse('click the square');");
        assert!(r.error.unwrap().contains("not connected"));
    }

    #[test]
    fn computer_use_hook() {
        let mut runner = Runner::new(Policy::default());
        runner.computer_use = Some(Box::new(|goal| Ok(format!("did: {goal}"))));
        let r = runner.run("return pilot.computerUse('click the square');");
        assert_eq!(r.result, Some(serde_json::json!("did: click the square")));
    }
}
