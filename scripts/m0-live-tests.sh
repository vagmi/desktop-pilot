#!/bin/sh
# Live M0 tests against the fixture app only. Moves the real cursor and types.
# Needs Accessibility and Screen Recording for the terminal that runs it.
# Usage: scripts/m0-live-tests.sh
set -u
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
# Built with the private SkyLight path so its recipes can be tested too.
cargo build -q --features pilot-cli/private-input || exit 1
"$root/scripts/build-testapp.sh" --run 200,120 >/dev/null || exit 1
sleep 2

B="$root/target/debug/pilot"
A=dev.desktop-pilot.testapp
pass=0; fail=0
val() { "$B" --json find -a "$A" "$1" 2>/dev/null | python3 -c "import sys,json; h=json.load(sys.stdin); print(h[0].get('value') if h else None)"; }
ok() {
  if [ "$1" = "$2" ]; then echo "PASS  $3"; pass=$((pass+1));
  else echo "FAIL  $3: got '$1', want '$2'"; fail=$((fail+1)); fi
}

"$B" press -a $A --exact Increment >/dev/null
ok "$(val countLabel)" "Count: 1" "AXPress button"

"$B" click -a $A --role AXButton Increment >/dev/null; sleep 0.3
ok "$(val countLabel)" "Count: 2" "global click on button"

"$B" click -a $A --role AXButton --background Increment >/dev/null; sleep 0.3
ok "$(val countLabel)" "Count: 2" "background click, public API only, is ignored by AppKit (expected)"

"$B" click -a $A --role AXButton --background --recipe winloc Increment >/dev/null; sleep 0.3
ok "$(val countLabel)" "Count: 3" "background click on button, private window location (winloc)"

"$B" click -a $A --role AXButton --background --recipe skylight Increment >/dev/null; sleep 0.3
ok "$(val countLabel)" "Count: 4" "background click on button, SLEventPostToPid (skylight)"
# Later tests read the count relative to here.

"$B" click -a $A nameField >/dev/null; sleep 0.2
"$B" type -a $A "Ada Lovelace" >/dev/null; sleep 0.2
"$B" press -a $A greetButton >/dev/null
ok "$(val greetLabel)" "Hello, Ada Lovelace" "click field, type, AXPress"

"$B" press -a $A featureCheckbox >/dev/null
ok "$(val featureCheckbox)" "1" "AXPress checkbox"

# Canvas: the window's top-left is (200,120); the canvas center is near (460,539).
"$B" click --at 460,539 -a $A >/dev/null; sleep 0.3
ok "$(val canvasLabel)" "Canvas: 460.0,539.0 tagged clicks=1" "global click on canvas: exact point and tag"

"$B" click --at 460,539 -a $A --count 2 >/dev/null; sleep 0.3
ok "$(val canvasLabel)" "Canvas: 460.0,539.0 tagged clicks=2" "double click on canvas"

# Background canvas: the first click on an inactive window only activates it (the canvas
# doesn't accept first mouse), so a background double click reports its second click.
open -a Finder; sleep 0.6
"$B" click --at 470,530 -a $A --count 2 --background --recipe winloc >/dev/null; sleep 0.3
ok "$(val canvasLabel)" "Canvas: 470.0,530.0 tagged clicks=2" "background double click on canvas lands on the exact point (winloc)"
open -a "$root/target/testapp/PilotTestApp.app"; sleep 0.5

"$B" click -a $A "Row 9" >/dev/null 2>&1
ok "$?" "1" "refuses to click a row scrolled out of view"

ok "$("$B" --json tree -a $A | grep -c '"secure": true')" "1" "secure field marked, value not read"

"$B" press -a com.1password.1password nothing >/dev/null 2>&1
ok "$?" "1" "refuses a blocked app (1Password)"

# ---- Window capture: find the canvas square in a capture of the window alone, convert
# to global points, and compare with the canvas position implied by the AX labels.
expected="$("$B" --json tree -a $A | python3 -c "
import sys,json
s=json.load(sys.stdin); n={x.get('identifier'):x for x in s['nodes']}; w=s['window_frame']
sel=n['selectionLabel']['bounds']; cl=n['canvasLabel']['bounds']
print('%.1f,%.1f'%(w['x']+w['width']/2,(sel['y']+sel['height']+10+cl['y']-10)/2))")"
got="$("$B" --json locate -a $A --rgb 255,0,255 --tol 40 | python3 -c "import sys,json; c=json.load(sys.stdin)['center']; print('%.1f,%.1f'%(c['x'],c['y']) if c else None)")"
ok "$got" "$expected" "window capture: canvas square found at its global point"

# ---- Background, AX only: another app stays in front and the cursor must not move.
front() { "$B" --json apps | python3 -c "import sys,json; print(next((a['bundle_id'] for a in json.load(sys.stdin) if a['active']), None))"; }
cursor() { "$B" --json displays >/dev/null; python3 -c "
import ctypes, ctypes.util
cg = ctypes.CDLL(ctypes.util.find_library('CoreGraphics'))
class P(ctypes.Structure): _fields_ = [('x', ctypes.c_double), ('y', ctypes.c_double)]
cg.CGEventCreate.restype = ctypes.c_void_p
cg.CGEventGetLocation.restype = P; cg.CGEventGetLocation.argtypes = [ctypes.c_void_p]
p = cg.CGEventGetLocation(cg.CGEventCreate(None)); print(f'{p.x:.0f},{p.y:.0f}')"; }
open -a Finder; sleep 0.8
bg_front="$(front)"; c0="$(cursor)"

"$B" set -a $A nameField --to "Grace Hopper" >/dev/null
"$B" press -a $A greetButton >/dev/null
ok "$(val greetLabel)" "Hello, Grace Hopper" "background: set AXValue, then AXPress"

"$B" set -a $A --role AXRow --nth 2 --attr AXSelected --to true >/dev/null
ok "$(val selectionLabel)" "Selected: Row 3" "background: select a table row (AXSelected)"

"$B" set -a $A --role AXScrollBar --attr AXValue --number --to 1 >/dev/null
ok "$("$B" --json find -a $A --exact "Row 20" | python3 -c "import sys,json; print(json.load(sys.stdin)[0]['visible'])")" "True" "background: scroll via scroll bar AXValue brings Row 20 into view"

# AXFocused selects the field's whole text when focus comes from another control, so
# typing after it replaces the contents.
"$B" set -a $A --role AXTable --attr AXFocused --to true >/dev/null
"$B" set -a $A nameField --attr AXFocused --to true >/dev/null
"$B" type -a $A --background "typed in bg" >/dev/null; sleep 0.3
ok "$(val nameField)" "typed in bg" "background: AXFocused, then CGEventPostToPid typing (replaces selection)"

"$B" set -a $A passwordField --to x >/dev/null 2>&1
ok "$?" "1" "refuses to set a secure field"

ok "$(front)" "$bg_front" "background: front app unchanged"
ok "$(cursor)" "$c0" "background: cursor unchanged"

# ---- Scripts (fixtures/scripts), still in the background.
run() { "$B" --json run "$root/fixtures/scripts/$1.js" --allow-app $A </dev/null 2>/dev/null; }
field() { python3 -c "import sys,json; r=json.load(sys.stdin); print(json.dumps(r.get('$1'), sort_keys=True))"; }
ok "$(run greet | field result)" '{"feature": "1", "greeting": "Hello, Ada"}' "script: greet.js"
ok "$(run rows | field ok)" "true" "script: rows.js (loop, scroll, select)"
ok "$(run type-in-background | field result)" '"Grace Hopper"' "script: type-in-background.js (replace, then append)"
ok "$(run send-needs-confirm | field aborted)" '"the user declined: \"Send report\" looks like it will send something"' "script: sending needs confirmation (declined)"
ok "$(val sentLabel)" "Not sent" "script: declined send did not happen"
ok "$(run blocked-app | field actions)" "[]" "script: blocked app ends the script before any read"
ok "$(run try-to-bypass | field logs)" "[]" "script: catching a refusal does not let it continue"
ok "$(run canvas-needs-cu | field error | cut -c1-30)" '"computer use is not connected' "script: computerUse hook reports not connected"
ok "$(front)" "$bg_front" "scripts: front app unchanged"

echo
"$B" probe -a $A
echo
echo "$pass passed, $fail failed"
osascript -e "tell application id \"$A\" to quit" >/dev/null 2>&1
[ "$fail" -eq 0 ]
