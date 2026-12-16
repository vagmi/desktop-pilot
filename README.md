# desktop-pilot (working name)

An open-source macOS computer-use agent in Rust, using Gemini. MIT licensed. See `goal.md` for the design.

Status: **M0 feasibility spike**: a CLI for the AX tree, input and capture. No UI or model yet.

## Build

Rust 1.85+, Xcode command line tools (ScreenCaptureKit bindings compile Swift), macOS 14+.

```sh
cargo build
cargo test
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
| `click (--at x,y \| -a <app> <text>) [--background]` | CGEvent click; `--background` uses `CGEventPostToPid` |
| `type [-a <app>] <text> [--background]` | Unicode keyboard events |
| `set -a <app> <text> [--attr AXValue] --to <v> [--number]` | Set an AX attribute (text, `AXFocused`, `AXSelected`, scroll bar value) |
| `action -a <app> <text> --name <AXAction>` | Run any AX action |
| `hit-test -a <app> --at x,y [--press]` | Element at a point; `--press` turns a coordinate click into `AXPress` |
| `run script.js [--allow-app <bundle>]...` | Run a JavaScript file in the QuickJS sandbox against the `pilot` API (examples in `fixtures/scripts/`) |
| `shot -o out.png [--display id] [--max-edge px]` | ScreenCaptureKit screenshot |

`<app>` is a name, bundle ID or pid. Coordinates are global display points with a top-left origin. Add `--json` to any command.

When run from a terminal, macOS checks the **terminal app's** permissions. Grant Accessibility and Screen Recording to it.

`press`, `click` and `type` refuse to act in System Settings, Keychain Access and password managers.

## Test fixture

`scripts/build-testapp.sh [--debug] [--run X,Y]` builds `fixtures/testapp` (a small AppKit app with known controls) into `target/testapp/PilotTestApp.app`. `scripts/m0-live-tests.sh` runs the live tests against it. That moves the cursor and types, so leave the Mac alone while it runs. Results are in `results/m0.md`.
