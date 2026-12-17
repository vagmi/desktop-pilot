//! `pilot`: headless runner for the M0 feasibility spike.
//!
//! Read-only: `perms`, `apps`, `displays`, `tree`, `find`, `probe`, `shot`.
//! Acting: `press`, `click`, `type`. Use these only on the test app or an app you chose.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use pilot_ax::{Node, Query, RunningApp, SnapshotOptions};
use pilot_core::{Button, ScreenPoint};
use pilot_input::Backend;

#[derive(Parser)]
#[command(
    name = "pilot",
    version,
    about = "Desktop pilot M0 spike: AX, input and capture"
)]
struct Cli {
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// AX messaging timeout in seconds, so a hung app can't block us for long.
    #[arg(long, global = true, default_value_t = 1.0)]
    ax_timeout: f32,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Args, Clone)]
struct AppArg {
    /// App: name, bundle ID or pid. Defaults to the frontmost app.
    #[arg(long, short)]
    app: Option<String>,
}

#[derive(clap::Args, Clone)]
struct SnapArgs {
    #[arg(long, default_value_t = 40)]
    depth: usize,
    #[arg(long, default_value_t = 3000)]
    max_nodes: usize,
    /// Keep unlabeled containers.
    #[arg(long)]
    all: bool,
}

#[derive(clap::Args, Clone)]
struct QueryArgs {
    /// Text to match in label, value or identifier (case-insensitive substring).
    text: Option<String>,
    /// Exact AX role, e.g. AXButton.
    #[arg(long)]
    role: Option<String>,
    /// Match the text exactly instead of as a substring.
    #[arg(long)]
    exact: bool,
    /// Pick the nth match (0-based) when several match.
    #[arg(long)]
    nth: Option<usize>,
}

#[derive(Clone, Copy, ValueEnum)]
enum RecipeArg {
    Pid,
    Winloc,
    Skylight,
}

#[derive(Clone, Copy, ValueEnum)]
enum ButtonArg {
    Left,
    Right,
    Middle,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show which private input calls resolved (needs the `private-input` build feature).
    PrivateInput,
    /// Show Accessibility and Screen Recording permission status.
    Perms {
        /// Ask macOS to show the permission prompts.
        #[arg(long)]
        request: bool,
    },
    /// List running apps.
    Apps,
    /// List displays with their bounds and scale.
    Displays,
    /// Print the compact AX tree of an app's focused window.
    Tree {
        #[command(flatten)]
        app: AppArg,
        #[command(flatten)]
        snap: SnapArgs,
    },
    /// Find elements in an app's focused window.
    Find {
        #[command(flatten)]
        app: AppArg,
        #[command(flatten)]
        query: QueryArgs,
    },
    /// Measure AX coverage and snapshot time for an app (for the M0 results table).
    Probe {
        #[command(flatten)]
        app: AppArg,
        #[arg(long, default_value_t = 5)]
        runs: usize,
    },
    /// Press an element with AXPress (no cursor movement, no focus change).
    Press {
        #[command(flatten)]
        app: AppArg,
        #[command(flatten)]
        query: QueryArgs,
    },
    /// Set an attribute through AX: AXValue (text), AXFocused, AXSelected... No input events.
    Set {
        #[command(flatten)]
        app: AppArg,
        #[command(flatten)]
        query: QueryArgs,
        /// Attribute name.
        #[arg(long, default_value = "AXValue")]
        attr: String,
        /// New value. "true"/"false" set a boolean, a number sets a number (with --number),
        /// anything else a string.
        #[arg(long)]
        to: String,
        /// Send the value as a number (scroll bars, sliders).
        #[arg(long)]
        number: bool,
    },
    /// Run any AX action on an element, e.g. AXShowMenu, AXScrollToVisible, AXRaise.
    Action {
        #[command(flatten)]
        app: AppArg,
        #[command(flatten)]
        query: QueryArgs,
        /// Action name.
        #[arg(long)]
        name: String,
    },
    /// Find the element at a global point (AX hit-test). With --press, AXPress it: a
    /// coordinate click turned into a background-safe AX action.
    HitTest {
        #[command(flatten)]
        app: AppArg,
        #[arg(long, value_parser = parse_point, allow_hyphen_values = true)]
        at: ScreenPoint,
        #[arg(long)]
        press: bool,
    },
    /// Read or set an attribute on the application element itself, e.g.
    /// AXManualAccessibility (Electron) or AXEnhancedUserInterface (Chromium).
    AppAttr {
        #[command(flatten)]
        app: AppArg,
        #[arg(long)]
        attr: String,
        /// Set to true or false; omit to read.
        #[arg(long)]
        to: Option<bool>,
    },
    /// Click at a point, or at the center of a found element.
    Click {
        #[command(flatten)]
        app: AppArg,
        #[command(flatten)]
        query: QueryArgs,
        /// Global point "x,y" in display points (top-left origin).
        #[arg(long, value_parser = parse_point, allow_hyphen_values = true)]
        at: Option<ScreenPoint>,
        #[arg(long, value_enum, default_value = "left")]
        button: ButtonArg,
        #[arg(long, default_value_t = 1)]
        count: u8,
        /// Post to the app's process with CGEventPostToPid instead of moving the cursor.
        #[arg(long)]
        background: bool,
        /// Background recipe: pid (public), winloc (+ private window location), skylight
        /// (+ SLEventPostToPid). The private ones need the `private-input` build feature.
        #[arg(long, value_enum, default_value = "pid", requires = "background")]
        recipe: RecipeArg,
    },
    /// Move, resize or raise an app's focused window through AX (no private API).
    Window {
        #[command(flatten)]
        app: AppArg,
        /// New top-left corner "x,y" in global points.
        #[arg(long = "move", value_parser = parse_point, allow_hyphen_values = true)]
        move_to: Option<ScreenPoint>,
        /// New size "w,h" in points.
        #[arg(long, value_parser = parse_point, allow_hyphen_values = true)]
        size: Option<ScreenPoint>,
        /// Raise the window above the app's other windows (AXRaise).
        #[arg(long)]
        raise: bool,
    },
    /// Drag with the left button between two global points.
    Drag {
        #[command(flatten)]
        app: AppArg,
        #[arg(long, value_parser = parse_point, allow_hyphen_values = true)]
        from: ScreenPoint,
        #[arg(long, value_parser = parse_point, allow_hyphen_values = true)]
        to: ScreenPoint,
        #[arg(long, default_value_t = 12)]
        steps: u32,
        /// Post to the app's process instead of moving the cursor.
        #[arg(long)]
        background: bool,
        #[arg(long, value_enum, default_value = "pid", requires = "background")]
        recipe: RecipeArg,
    },
    /// Type text into the focused element.
    Type {
        #[command(flatten)]
        app: AppArg,
        text: String,
        /// Post to the app's process instead of the frontmost app.
        #[arg(long)]
        background: bool,
    },
    /// Run a JavaScript file in the sandbox against the pilot API.
    Run {
        /// Script file; "-" reads stdin.
        script: PathBuf,
        /// Approved app: bundle ID, or executable path for an app with no bundle. Repeat
        /// for several. Without any, every app that isn't blocked is allowed (development).
        #[arg(long = "allow-app")]
        allow_apps: Vec<String>,
        #[arg(long, default_value_t = 50)]
        max_actions: usize,
        /// Timeout in seconds.
        #[arg(long, default_value_t = 60)]
        timeout: u64,
        /// Let click() fall back to a real, foreground click.
        #[arg(long)]
        foreground: bool,
    },
    /// Capture a display to PNG.
    Shot {
        /// Output PNG path.
        #[arg(long, short)]
        out: PathBuf,
        /// Display ID (see `displays`). Defaults to the primary display.
        #[arg(long)]
        display: Option<u32>,
        /// Capture one window by ID (see `windows`), even if covered.
        #[arg(long, conflicts_with_all = ["display", "app"])]
        window: Option<u32>,
        /// Capture this app's frontmost window, even if covered.
        #[arg(long, short, conflicts_with = "display")]
        app: Option<String>,
        /// Downscale so the long edge is at most this many pixels.
        #[arg(long)]
        max_edge: Option<u32>,
        #[arg(long)]
        cursor: bool,
    },
    /// List on-screen windows, frontmost first (no titles: those need Screen Recording).
    Windows {
        /// Only this app's windows.
        #[arg(long, short)]
        app: Option<String>,
    },
    /// Capture an app's window and find a colour in it; prints its centre in global
    /// points. Tests the capture -> image pixels -> points chain end to end.
    Locate {
        #[arg(long, short)]
        app: String,
        /// Colour "r,g,b".
        #[arg(long)]
        rgb: String,
        /// Max per-channel difference.
        #[arg(long, default_value_t = 30)]
        tol: u8,
    },
}

fn parse_point(s: &str) -> Result<ScreenPoint, String> {
    let (x, y) = s.split_once(',').ok_or("expected x,y")?;
    let x: f64 = x.trim().parse().map_err(|_| "bad x")?;
    let y: f64 = y.trim().parse().map_err(|_| "bad y")?;
    Ok(ScreenPoint::new(x, y))
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let json = cli.json;
    let needs_ax = !matches!(
        cli.cmd,
        Cmd::Perms { .. }
            | Cmd::Apps
            | Cmd::Displays
            | Cmd::Shot { .. }
            | Cmd::Windows { .. }
            | Cmd::Locate { .. }
    );
    if needs_ax {
        require_ax()?;
        pilot_ax::set_global_timeout(cli.ax_timeout).ok();
    }

    match cli.cmd {
        Cmd::Perms { request } => perms(request, json),
        Cmd::PrivateInput => {
            #[cfg(feature = "private-input")]
            println!("{:?}", pilot_input::skylight::availability());
            #[cfg(not(feature = "private-input"))]
            println!(
                "built without the `private-input` feature: cargo build --features pilot-cli/private-input"
            );
            Ok(())
        }
        Cmd::Apps => {
            let apps = pilot_ax::running_apps();
            if json {
                print_json(&apps)
            } else {
                for a in apps {
                    println!(
                        "{:>6}  {}{}  {}",
                        a.pid,
                        a.name,
                        if a.active { " (active)" } else { "" },
                        a.bundle_id.unwrap_or_default()
                    );
                }
                Ok(())
            }
        }
        Cmd::Displays => {
            let ds = pilot_capture::displays()?;
            if json {
                return print_json(&ds);
            }
            for d in ds {
                let b = d.bounds;
                println!(
                    "{:>10}  origin ({}, {})  {}x{} pt  {}x{} px  scale {:.2}{}",
                    d.id,
                    b.x,
                    b.y,
                    b.width,
                    b.height,
                    d.pixel_width,
                    d.pixel_height,
                    d.scale(),
                    if d.is_primary { "  primary" } else { "" }
                );
            }
            Ok(())
        }
        Cmd::Tree { app, snap } => {
            let app = resolve(&app)?;
            let s = pilot_ax::snapshot_app(app.pid, snap_opts(&snap));
            if json {
                return print_json(&s);
            }
            println!(
                "{} (pid {}) window {:?} frame {}",
                app.name,
                app.pid,
                s.window_title.as_deref().unwrap_or(""),
                fmt_rect(s.window_frame)
            );
            for n in &s.nodes {
                println!("{}{}", "  ".repeat(n.depth as usize), fmt_node(n));
            }
            eprintln!(
                "{} nodes kept of {} visited in {:.1} ms{}",
                s.nodes.len(),
                s.visited,
                s.elapsed.as_secs_f64() * 1000.0,
                if s.truncated { " (truncated)" } else { "" }
            );
            Ok(())
        }
        Cmd::Find { app, query } => {
            let app = resolve(&app)?;
            let t = Instant::now();
            let s = pilot_ax::snapshot_app(app.pid, SnapshotOptions::default());
            let q = to_query(&query);
            let hits = s.find(&q);
            let elapsed = t.elapsed();
            if json {
                return print_json(&hits);
            }
            for n in &hits {
                println!("{}", fmt_node(n));
            }
            eprintln!(
                "{} matches in {:.1} ms (snapshot + search)",
                hits.len(),
                ms(elapsed)
            );
            Ok(())
        }
        Cmd::Probe { app, runs } => probe(&resolve(&app)?, runs, json),
        Cmd::Press { app, query } => {
            let app = resolve(&app)?;
            guard(&app)?;
            let s = pilot_ax::snapshot_app(app.pid, SnapshotOptions::default());
            let node = pick(&s.find(&to_query(&query)), query.nth)?;
            if !node.actions.iter().any(|a| a == "AXPress") {
                bail!(
                    "element {} has no AXPress action (actions: {:?}); try `click`",
                    node.id,
                    node.actions
                );
            }
            let el = node.element.as_ref().context("element missing")?;
            let t = Instant::now();
            pilot_ax::press(el).map_err(|e| anyhow!("AXPress failed: {e}"))?;
            println!("pressed: {}  ({:.1} ms)", fmt_node(node), ms(t.elapsed()));
            Ok(())
        }
        Cmd::Set {
            app,
            query,
            attr,
            to,
            number,
        } => {
            let app = resolve(&app)?;
            guard(&app)?;
            let s = pilot_ax::snapshot_app(app.pid, SnapshotOptions::default());
            let node = pick(&s.find(&to_query(&query)), query.nth)?;
            if node.secure && attr == "AXValue" {
                bail!("refusing to set the value of a secure text field");
            }
            let el = node.element.as_ref().context("element missing")?;
            if !el.is_settable(&attr) {
                bail!("{attr} is not settable on element {}", node.id);
            }
            let t = Instant::now();
            let r = match to.as_str() {
                _ if number => el.set_number(&attr, to.parse().context("--number needs a number")?),
                "true" => el.set_bool(&attr, true),
                "false" => el.set_bool(&attr, false),
                _ => el.set_string(&attr, &to),
            };
            r.map_err(|e| anyhow!("setting {attr} failed: {e}"))?;
            println!(
                "set {attr}={to:?} on {}  ({:.1} ms)",
                fmt_node(node),
                ms(t.elapsed())
            );
            Ok(())
        }
        Cmd::Action { app, query, name } => {
            let app = resolve(&app)?;
            guard(&app)?;
            let s = pilot_ax::snapshot_app(app.pid, SnapshotOptions::default());
            let node = pick(&s.find(&to_query(&query)), query.nth)?;
            let el = node.element.as_ref().context("element missing")?;
            let t = Instant::now();
            el.perform(&name)
                .map_err(|e| anyhow!("{name} failed: {e} (actions: {:?})", node.actions))?;
            println!("{name} on {}  ({:.1} ms)", fmt_node(node), ms(t.elapsed()));
            Ok(())
        }
        Cmd::AppAttr { app, attr, to } => {
            let app = resolve(&app)?;
            guard(&app)?;
            let el = pilot_ax::Element::application(app.pid);
            if let Some(v) = to {
                el.set_bool(&attr, v)
                    .map_err(|e| anyhow!("setting {attr} failed: {e}"))?;
            }
            println!(
                "{} {attr} = {:?} (settable: {})",
                app.name,
                el.attr(&attr).ok().flatten(),
                el.is_settable(&attr)
            );
            Ok(())
        }
        Cmd::HitTest { app, at, press } => {
            let app = resolve(&app)?;
            let t = Instant::now();
            let el = pilot_ax::Element::application(app.pid)
                .element_at(at)
                .map_err(|e| anyhow!("hit-test failed: {e}"))?
                .context("no element at that point")?;
            let hit_ms = ms(t.elapsed());
            let opts = SnapshotOptions {
                max_depth: 0,
                max_nodes: 1,
                keep_unlabeled: true,
            };
            let node = &pilot_ax::snapshot_element(app.pid, &el, opts).nodes[0];
            println!(
                "hit ({:.0}, {:.0}) -> {}  actions {:?}  ({hit_ms:.1} ms)",
                at.x,
                at.y,
                fmt_node(node),
                node.actions
            );
            if press {
                guard(&app)?;
                if node.secure {
                    bail!("refusing to act on a secure field");
                }
                pilot_ax::press(&el).map_err(|e| anyhow!("AXPress failed: {e}"))?;
                println!("pressed");
            }
            Ok(())
        }
        Cmd::Click {
            app,
            query,
            at,
            button,
            count,
            background,
            recipe,
        } => {
            let target_app = match (
                &app.app,
                background,
                query.text.is_some() || query.role.is_some(),
            ) {
                (_, true, _) | (_, _, true) | (Some(_), _, _) => Some(resolve(&app)?),
                _ => None,
            };
            if let Some(a) = &target_app {
                guard(a)?;
            }
            let point = match at {
                Some(p) => p,
                None => {
                    let a = target_app.as_ref().context("give --at x,y or a query")?;
                    let s = pilot_ax::snapshot_app(a.pid, SnapshotOptions::default());
                    let node = pick(&s.find(&to_query(&query)), query.nth)?;
                    let r = node.bounds.context("element has no bounds")?;
                    if !node.visible {
                        bail!(
                            "element {} is not visible (scrolled out of view or clipped); scroll first",
                            node.id
                        );
                    }
                    println!("target: {}", fmt_node(node));
                    r.center()
                }
            };
            let backend = match (&target_app, background) {
                (Some(a), true) => match recipe {
                    RecipeArg::Pid => Backend::Pid(a.pid),
                    RecipeArg::Winloc => {
                        Backend::Private(a.pid, pilot_input::Recipe::WindowLocation)
                    }
                    RecipeArg::Skylight => Backend::Private(a.pid, pilot_input::Recipe::SkyLight),
                },
                (None, true) => bail!("--background needs --app"),
                _ => Backend::Global,
            };
            let button = match button {
                ButtonArg::Left => Button::Left,
                ButtonArg::Right => Button::Right,
                ButtonArg::Middle => Button::Middle,
            };
            let before = pilot_input::cursor_position();
            let t = Instant::now();
            pilot_input::click(point, button, count, backend)?;
            let after = pilot_input::cursor_position();
            println!(
                "clicked ({:.1}, {:.1}) via {:?} in {:.1} ms; cursor moved: {}",
                point.x,
                point.y,
                backend,
                ms(t.elapsed()),
                moved(before, after)
            );
            Ok(())
        }
        Cmd::Window {
            app,
            move_to,
            size,
            raise,
        } => {
            let a = resolve(&app)?;
            guard(&a)?;
            let app_el = pilot_ax::Element::application(a.pid);
            let win =
                pilot_ax::snapshot::target_window(&app_el).context("the app has no window")?;
            let t = Instant::now();
            if let Some(p) = move_to {
                if !win.is_settable("AXPosition") {
                    bail!("this window can't be moved");
                }
                win.set_point("AXPosition", p)
                    .map_err(|e| anyhow!("move failed: {e}"))?;
            }
            if let Some(sz) = size {
                if !win.is_settable("AXSize") {
                    bail!("this window can't be resized");
                }
                win.set_size("AXSize", sz.x, sz.y)
                    .map_err(|e| anyhow!("resize failed: {e}"))?;
            }
            if raise {
                win.perform("AXRaise")
                    .map_err(|e| anyhow!("raise failed: {e}"))?;
            }
            let f = win.frame();
            println!(
                "{} window {:?} now {} ({:.1} ms)",
                a.name,
                win.string("AXTitle").unwrap_or_default(),
                fmt_rect(f),
                ms(t.elapsed())
            );
            Ok(())
        }
        Cmd::Drag {
            app,
            from,
            to,
            steps,
            background,
            recipe,
        } => {
            let a = resolve(&app)?;
            guard(&a)?;
            let backend = match (background, recipe) {
                (false, _) => Backend::Global,
                (true, RecipeArg::Pid) => Backend::Pid(a.pid),
                (true, RecipeArg::Winloc) => {
                    Backend::Private(a.pid, pilot_input::Recipe::WindowLocation)
                }
                (true, RecipeArg::Skylight) => {
                    Backend::Private(a.pid, pilot_input::Recipe::SkyLight)
                }
            };
            let before = pilot_input::cursor_position();
            let t = Instant::now();
            pilot_input::drag(from, to, steps, backend)?;
            println!(
                "dragged ({:.0}, {:.0}) -> ({:.0}, {:.0}) via {:?} in {:.0} ms; cursor moved: {}",
                from.x,
                from.y,
                to.x,
                to.y,
                backend,
                ms(t.elapsed()),
                moved(before, pilot_input::cursor_position())
            );
            Ok(())
        }
        Cmd::Type {
            app,
            text,
            background,
        } => {
            // Without --background, text goes to the frontmost app, so guard that one.
            let a = resolve(&app)?;
            guard(&a)?;
            let backend = if background {
                Backend::Pid(a.pid)
            } else {
                Backend::Global
            };
            let t = Instant::now();
            pilot_input::type_text(&text, backend)?;
            println!(
                "typed {} chars via {:?} in {:.1} ms",
                text.chars().count(),
                backend,
                ms(t.elapsed())
            );
            Ok(())
        }
        Cmd::Run {
            script,
            allow_apps,
            max_actions,
            timeout,
            foreground,
        } => {
            let code = if script.as_os_str() == "-" {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                s
            } else {
                std::fs::read_to_string(&script)
                    .with_context(|| format!("reading {}", script.display()))?
            };
            let policy = if allow_apps.is_empty() {
                pilot_safety::Policy::default()
            } else {
                pilot_safety::Policy::allow_only(allow_apps)
            };
            let mut runner = pilot_script::Runner::new(policy);
            runner.limits.max_actions = max_actions;
            runner.limits.timeout = Duration::from_secs(timeout);
            runner.limits.allow_foreground = foreground;
            runner.confirm = Box::new(confirm_on_tty);
            let report = runner.run(&code);
            if json {
                print_json(&report)?;
            } else {
                for a in &report.actions {
                    println!(
                        "  {:<7} {:<40} {:>7.1} ms  {}",
                        a.op,
                        a.target.as_deref().unwrap_or("-"),
                        a.ms,
                        a.outcome
                    );
                }
                for l in &report.logs {
                    println!("  log: {l}");
                }
                if let Some(r) = &report.result
                    && !r.is_null()
                {
                    println!("result: {r}");
                }
                if let Some(e) = &report.error {
                    // First line only; --json has the stack.
                    println!("error: {}", e.lines().next().unwrap_or_default());
                }
                if let Some(a) = &report.aborted {
                    println!("ended: {a}");
                }
                println!(
                    "{} in {:.0} ms, {} actions",
                    if report.ok { "ok" } else { "FAILED" },
                    report.elapsed_ms,
                    report.actions.len()
                );
            }
            if report.ok {
                Ok(())
            } else {
                std::process::exit(1)
            }
        }
        Cmd::Shot {
            out,
            display,
            window,
            app,
            max_edge,
            cursor,
        } => {
            if !pilot_capture::has_permission() {
                bail!("Screen Recording permission is not granted. Run `pilot perms` for steps.");
            }
            let window_id = match (window, &app) {
                (Some(id), _) => Some(id),
                (None, Some(spec)) => Some(app_window(spec)?.id),
                (None, None) => None,
            };
            let f = pilot_capture::screenshot(&pilot_capture::ShotOptions {
                display_id: display,
                window_id,
                max_long_edge: max_edge,
                exclude_window_ids: vec![],
                show_cursor: cursor,
            })?;
            f.write_png(&out)?;
            if json {
                return print_json(&f.info);
            }
            let r = f.info.region;
            println!(
                "wrote {} ({}x{} px of {} at ({}, {}) {}x{} pt, scale {:.2}) in {:.1} ms",
                out.display(),
                f.info.image_width,
                f.info.image_height,
                match window_id {
                    Some(id) => format!("window {id}"),
                    None => format!("display {}", f.info.display.id),
                },
                r.x,
                r.y,
                r.width,
                r.height,
                f.info.display.scale(),
                f.info.elapsed_ms
            );
            Ok(())
        }
        Cmd::Windows { app } => {
            let names: std::collections::HashMap<i32, String> = pilot_ax::running_apps()
                .into_iter()
                .map(|a| (a.pid, a.name))
                .collect();
            let pid = match &app {
                Some(spec) => Some(
                    resolve(&AppArg {
                        app: Some(spec.clone()),
                    })?
                    .pid,
                ),
                None => None,
            };
            let ws: Vec<_> = pilot_input::windows::on_screen_windows()
                .into_iter()
                .filter(|w| pid.is_none_or(|p| w.pid == p))
                .collect();
            if json {
                let v: Vec<_> = ws
                    .iter()
                    .map(|w| serde_json::json!({ "id": w.id, "pid": w.pid, "app": names.get(&w.pid), "layer": w.layer, "bounds": w.bounds }))
                    .collect();
                return print_json(&v);
            }
            for w in ws {
                let b = w.bounds;
                println!(
                    "{:>7}  layer {:>3}  ({:.0}, {:.0}) {:.0}x{:.0}  {} ({})",
                    w.id,
                    w.layer,
                    b.x,
                    b.y,
                    b.width,
                    b.height,
                    names.get(&w.pid).map_or("?", String::as_str),
                    w.pid
                );
            }
            Ok(())
        }
        Cmd::Locate { app, rgb, tol } => {
            let parts: Vec<u8> = rgb
                .split(',')
                .map(|p| p.trim().parse())
                .collect::<Result<_, _>>()?;
            let [r, g, b] = parts[..] else {
                bail!("--rgb needs r,g,b")
            };
            let w = app_window(&app)?;
            let f = pilot_capture::screenshot(&pilot_capture::ShotOptions {
                window_id: Some(w.id),
                ..Default::default()
            })?;
            let found = f.locate_color([r, g, b], tol);
            if json {
                return print_json(&serde_json::json!({
                    "window": w.id, "frame": f.info,
                    "center": found.map(|(p, _)| p), "pixels": found.map(|(_, n)| n),
                }));
            }
            match found {
                Some((p, n)) => println!(
                    "found {n} px near ({:.1}, {:.1}) in window {} ({}x{} px, {:.1} ms)",
                    p.x, p.y, w.id, f.info.image_width, f.info.image_height, f.info.elapsed_ms
                ),
                None => println!("colour not found in window {}", w.id),
            }
            Ok(())
        }
    }
}

fn perms(request: bool, json: bool) -> Result<()> {
    if request {
        pilot_capture::request_permission();
    }
    let ax = pilot_ax::is_trusted();
    let sr = pilot_capture::has_permission();
    if json {
        return print_json(&serde_json::json!({ "accessibility": ax, "screen_recording": sr }));
    }
    println!(
        "Accessibility:    {}",
        if ax { "granted" } else { "NOT granted" }
    );
    println!(
        "Screen Recording: {}",
        if sr { "granted" } else { "NOT granted" }
    );
    if !ax || !sr {
        println!(
            "\nGrant in System Settings > Privacy & Security, to the app that runs `pilot`\n\
             (your terminal, e.g. Terminal, iTerm or Ghostty), then restart that app.\n\
             open 'x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility'\n\
             open 'x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture'"
        );
    }
    Ok(())
}

/// Ask on the terminal. With no terminal (CI, pipes), decline.
fn confirm_on_tty(a: &pilot_safety::ProposedAction, reason: &str) -> bool {
    use std::io::{BufRead, Write};
    let Ok(tty) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
    else {
        return false;
    };
    let mut w = &tty;
    let _ = write!(
        w,
        "\nConfirm: {:?} on {} in {}? ({reason}) [y/N] ",
        a.kind,
        a.target_label.as_deref().unwrap_or("element"),
        a.app_name
    );
    let _ = w.flush();
    let mut line = String::new();
    let _ = std::io::BufReader::new(&tty).read_line(&mut line);
    matches!(line.trim(), "y" | "Y" | "yes")
}

fn require_ax() -> Result<()> {
    if !pilot_ax::is_trusted() {
        bail!("Accessibility permission is not granted. Run `pilot perms` for steps.");
    }
    Ok(())
}

fn resolve(app: &AppArg) -> Result<RunningApp> {
    match &app.app {
        Some(spec) => {
            pilot_ax::resolve_app(spec).with_context(|| format!("no running app matches {spec:?}"))
        }
        None => pilot_ax::frontmost_app().context("no frontmost app"),
    }
}

fn guard(app: &RunningApp) -> Result<()> {
    if let Some(b) = &app.bundle_id
        && pilot_safety::Policy::default().is_blocked_app(Some(b))
    {
        bail!("{} ({b}) is blocked: the agent never acts in it", app.name);
    }
    Ok(())
}

/// The frontmost normal window of an app. Refuses blocked apps: a capture of them would
/// go to the model like any other read.
fn app_window(spec: &str) -> Result<pilot_input::windows::WindowInfo> {
    let app = resolve(&AppArg {
        app: Some(spec.to_owned()),
    })?;
    guard(&app)?;
    pilot_input::windows::on_screen_windows()
        .into_iter()
        .find(|w| w.pid == app.pid && w.layer == 0)
        .with_context(|| format!("{} has no on-screen window", app.name))
}

fn snap_opts(s: &SnapArgs) -> SnapshotOptions {
    SnapshotOptions {
        max_depth: s.depth,
        max_nodes: s.max_nodes,
        keep_unlabeled: s.all,
    }
}

fn to_query(q: &QueryArgs) -> Query {
    Query {
        text: q.text.clone(),
        role: q.role.clone(),
        exact: q.exact,
        ..Query::default()
    }
}

fn pick<'a>(hits: &[&'a Node], nth: Option<usize>) -> Result<&'a Node> {
    match (hits.len(), nth) {
        (0, _) => bail!("no element matches"),
        (_, Some(i)) => hits
            .get(i)
            .copied()
            .with_context(|| format!("only {} matches", hits.len())),
        (1, None) => Ok(hits[0]),
        (n, None) => {
            for h in hits.iter().take(10) {
                eprintln!("  {}", fmt_node(h));
            }
            bail!("{n} elements match; narrow the query or pass --nth")
        }
    }
}

fn probe(app: &RunningApp, runs: usize, json: bool) -> Result<()> {
    let runs = runs.max(1);
    let mut times = Vec::with_capacity(runs);
    let mut last = None;
    for _ in 0..runs {
        let s = pilot_ax::snapshot_app(app.pid, SnapshotOptions::default());
        times.push(s.elapsed);
        last = Some(s);
    }
    let s = last.expect("runs >= 1");
    times.sort();
    let median = times[times.len() / 2];
    let n = s.nodes.len().max(1) as f64;
    let with_bounds = s.nodes.iter().filter(|n| n.bounds.is_some()).count();
    let labeled = s.nodes.iter().filter(|n| n.label.is_some()).count();
    let actionable: Vec<_> = s.nodes.iter().filter(|n| !n.actions.is_empty()).collect();
    let actionable_labeled = actionable
        .iter()
        .filter(|n| n.label.is_some() || n.identifier.is_some())
        .count();
    let report = serde_json::json!({
        "app": app.name,
        "bundle_id": app.bundle_id,
        "window": s.window_title,
        "has_window_frame": s.window_frame.is_some(),
        "nodes_kept": s.nodes.len(),
        "nodes_visited": s.visited,
        "truncated": s.truncated,
        "pct_with_bounds": 100.0 * with_bounds as f64 / n,
        "pct_labeled": 100.0 * labeled as f64 / n,
        "actionable": actionable.len(),
        "pct_actionable_labeled": if actionable.is_empty() { 0.0 } else { 100.0 * actionable_labeled as f64 / actionable.len() as f64 },
        "snapshot_ms_median": ms(median),
        "snapshot_ms_min": ms(times[0]),
        "snapshot_ms_max": ms(*times.last().unwrap()),
        "runs": runs,
    });
    if json {
        return print_json(&report);
    }
    for (k, v) in report.as_object().unwrap() {
        println!("{k:>24}: {v}");
    }
    Ok(())
}

fn fmt_node(n: &Node) -> String {
    let mut s = format!("[{}] {}", n.id, n.role);
    if let Some(sr) = &n.subrole {
        s.push_str(&format!("/{sr}"));
    }
    if let Some(l) = &n.label {
        s.push_str(&format!(" {l:?}"));
    }
    if n.secure {
        s.push_str(" value=<secure>");
    } else if let Some(v) = &n.value {
        s.push_str(&format!(" value={v:?}"));
    }
    if let Some(i) = &n.identifier {
        s.push_str(&format!(" id={i}"));
    }
    s.push_str(&format!(" {}", fmt_rect(n.bounds)));
    if !n.visible {
        s.push_str(" hidden");
    }
    if !n.enabled {
        s.push_str(" disabled");
    }
    s
}

fn fmt_rect(r: Option<pilot_core::ScreenRect>) -> String {
    match r {
        Some(r) => format!("@({:.0},{:.0} {:.0}x{:.0})", r.x, r.y, r.width, r.height),
        None => "@(?)".into(),
    }
}

fn moved(a: Option<ScreenPoint>, b: Option<ScreenPoint>) -> String {
    match (a, b) {
        (Some(a), Some(b)) => ((a.x - b.x).abs() > 0.5 || (a.y - b.y).abs() > 0.5).to_string(),
        _ => "unknown".into(),
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn print_json<T: serde::Serialize>(v: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}
