# desktop-pilot (working name)

An open-source macOS computer-use agent in Rust, using Gemini. MIT licensed. See `goal.md` for the design.

Status: **M0 feasibility spike**: a CLI for the AX tree, input and capture. No UI or model yet.

## Build

Rust 1.88+, Xcode command line tools (ScreenCaptureKit bindings compile Swift), macOS 14+.

```sh
cargo build
cargo test
cargo build --features pilot-cli/private-input   # private background pointer input
```

## CLI (`target/debug/pilot`)

| Command | Does |
|---|---|
| `perms [--request]` | Accessibility and Screen Recording status |
| `apps`, `displays` | Running apps; display bounds, pixels and scale |
| `tree -a <app>` | Compact AX tree of the app's focused window |
| `find -a <app> <text> [--role AXButton]` | Search the tree |
| `probe -a <app>` | AX coverage and snapshot timing, for the M0 results table |
| `press -a <app> <text>` | `AXPress`: no cursor move, no focus change |
| `click (--at x,y \| -a <app> <text>) [--background [--recipe pid\|winloc\|skylight]]` | CGEvent click. `--background` posts to the app's process; `winloc` and `skylight` add private calls and need `--features pilot-cli/private-input` |
| `private-input` | Which private input calls resolved |
| `type [-a <app>] <text> [--background]` | Unicode keyboard events |
| `drag -a <app> --from x,y --to x,y [--background [--recipe ...]]` | Left-button drag |
| `set -a <app> <text> [--attr AXValue] --to <v> [--number]` | Set an AX attribute (text, `AXFocused`, `AXSelected`, scroll bar value) |
| `action -a <app> <text> --name <AXAction>` | Run any AX action |
| `app-attr -a <app> --attr <name> [--to true\|false]` | Read or set an attribute on the app itself, e.g. `AXManualAccessibility` |
| `hit-test -a <app> --at x,y [--press]` | Element at a point; `--press` turns a coordinate click into `AXPress` |
| `run script.js [--allow-app <bundle>]...` | Run a JavaScript file in the QuickJS sandbox against the `pilot` API (examples in `fixtures/scripts/`) |
| `shot -o out.png [--display id \| --window id \| -a <app>] [--max-edge px]` | ScreenCaptureKit screenshot of a display or one window (even if covered) |
| `windows [-a <app>]` | On-screen windows, frontmost first |
| `locate -a <app> --rgb r,g,b` | Find a colour in the app's window capture; prints its centre in global points |

`<app>` is a name, bundle ID, executable path or pid. Apps don't need a bundle: `--allow-app` also takes an executable path. Coordinates are global display points with a top-left origin. Add `--json` to any command.

When run from a terminal, macOS checks the **terminal app's** permissions. Grant Accessibility and Screen Recording to it.

`press`, `click` and `type` refuse to act in System Settings, Keychain Access and password managers.

## Test fixture

`scripts/build-testapp.sh [--debug] [--run X,Y]` builds `fixtures/testapp` (a small AppKit app with known controls) into `target/testapp/PilotTestApp.app`. `scripts/m0-live-tests.sh` runs the live tests against it. That moves the cursor and types, so leave the Mac alone while it runs. Results are in `results/m0.md`.
