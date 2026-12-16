// Pilot Test App: a native fixture with known controls, for live click and type tests.
//
// Every control reports what it received in the status labels, which `pilot find` reads
// back through Accessibility. The canvas has no AX children, like a game or a drawing app,
// and reports each click in global display points (top-left origin), plus whether the
// event carried pilot's synthetic tag.
//
// Arguments: --at X,Y                 put the window's top-left at this global point (top-left origin).
//            --accepts-first-mouse   the canvas takes the first click on an inactive window.

import AppKit

let syntheticTag: Int64 = 0x5049_4c4f_5400_0001

/// Global display points, top-left origin, for an AppKit screen point (bottom-left origin).
func toGlobal(_ p: NSPoint) -> NSPoint {
    let primaryHeight = NSScreen.screens.first?.frame.height ?? 0
    return NSPoint(x: p.x, y: primaryHeight - p.y)
}

func tagString(_ event: NSEvent) -> String {
    guard let cg = event.cgEvent else { return "untagged" }
    return cg.getIntegerValueField(.eventSourceUserData) == syntheticTag ? "tagged" : "untagged"
}

final class Canvas: NSView {
    var onClick: ((NSPoint, String, Int) -> Void)?

    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedRed: 0.93, green: 0.95, blue: 1.0, alpha: 1).setFill()
        bounds.fill()
        // A magenta target square at the center, for vision-path tests. Magenta, because
        // system controls (checkboxes, focus rings) use the accent blue.
        NSColor(srgbRed: 1, green: 0, blue: 1, alpha: 1).setFill()
        NSRect(x: bounds.midX - 10, y: bounds.midY - 10, width: 20, height: 20).fill()
    }

    override func mouseDown(with event: NSEvent) {
        let screen = window?.convertPoint(toScreen: event.locationInWindow) ?? .zero
        onClick?(toGlobal(screen), tagString(event), event.clickCount)
    }

    // `--accepts-first-mouse` makes the first click on an inactive window reach the canvas,
    // as many canvas apps do. Without it AppKit swallows that click to activate the window.
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool {
        CommandLine.arguments.contains("--accepts-first-mouse")
    }

    // No AX children on purpose: this stands in for a canvas app.
    override func isAccessibilityElement() -> Bool { false }
}

final class Controller: NSObject, NSApplicationDelegate, NSTableViewDataSource, NSTableViewDelegate {
    var window: NSWindow!
    var count = 0
    var eventCount = 0
    let countLabel = NSTextField(labelWithString: "Count: 0")
    let greetLabel = NSTextField(labelWithString: "Hello, nobody")
    let canvasLabel = NSTextField(labelWithString: "Canvas: none")
    let lastEventLabel = NSTextField(labelWithString: "Last event: none")
    let selectionLabel = NSTextField(labelWithString: "Selected: none")
    let sentLabel = NSTextField(labelWithString: "Not sent")
    let nameField = NSTextField(string: "")
    let secureField = NSSecureTextField(string: "")
    let checkbox = NSButton(checkboxWithTitle: "Enable feature", target: nil, action: nil)

    func applicationDidFinishLaunching(_ note: Notification) {
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 520, height: 560),
            styleMask: [.titled, .closable, .miniaturizable],
            backing: .buffered, defer: false)
        window.title = "Pilot Test App"

        let increment = NSButton(title: "Increment", target: self, action: #selector(incrementPressed))
        increment.setAccessibilityIdentifier("incrementButton")
        countLabel.setAccessibilityIdentifier("countLabel")

        nameField.placeholderString = "Name"
        nameField.setAccessibilityIdentifier("nameField")
        let greet = NSButton(title: "Greet", target: self, action: #selector(greetPressed))
        greet.setAccessibilityIdentifier("greetButton")
        greetLabel.setAccessibilityIdentifier("greetLabel")

        secureField.placeholderString = "Password"
        secureField.setAccessibilityIdentifier("passwordField")
        checkbox.setAccessibilityIdentifier("featureCheckbox")
        checkbox.target = self
        checkbox.action = #selector(controlUsed(_:))

        let table = NSTableView()
        let col = NSTableColumn(identifier: .init("name"))
        col.title = "Item"
        col.width = 200
        table.addTableColumn(col)
        table.dataSource = self
        table.delegate = self
        selectionLabel.setAccessibilityIdentifier("selectionLabel")
        table.setAccessibilityIdentifier("itemsTable")
        let scroll = NSScrollView()
        scroll.documentView = table
        scroll.hasVerticalScroller = true
        scroll.heightAnchor.constraint(equalToConstant: 110).isActive = true

        let canvas = Canvas()
        canvas.heightAnchor.constraint(equalToConstant: 140).isActive = true
        canvas.onClick = { [weak self] p, tag, clicks in
            self?.canvasLabel.stringValue =
                String(format: "Canvas: %.1f,%.1f %@ clicks=%d", p.x, p.y, tag, clicks)
        }
        canvasLabel.setAccessibilityIdentifier("canvasLabel")
        lastEventLabel.setAccessibilityIdentifier("lastEventLabel")

        // A "sensitive" button: the safety gate must ask before pressing it.
        let send = NSButton(title: "Send report", target: self, action: #selector(sendPressed))
        send.setAccessibilityIdentifier("sendButton")
        sentLabel.setAccessibilityIdentifier("sentLabel")

        let row1 = NSStackView(views: [increment, countLabel, send, sentLabel])
        let row2 = NSStackView(views: [nameField, greet])
        nameField.widthAnchor.constraint(equalToConstant: 220).isActive = true
        secureField.widthAnchor.constraint(equalToConstant: 220).isActive = true

        let stack = NSStackView(views: [
            row1, row2, greetLabel, secureField, checkbox, scroll, selectionLabel, canvas, canvasLabel,
            lastEventLabel,
        ])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.edgeInsets = NSEdgeInsets(top: 16, left: 16, bottom: 16, right: 16)
        stack.translatesAutoresizingMaskIntoConstraints = false
        scroll.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -32).isActive = true
        canvas.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -32).isActive = true
        window.contentView = stack

        placeWindow()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()

        // Record every mouse and key event the app receives: kind, tag, window, running count.
        NSEvent.addLocalMonitorForEvents(
            matching: [.leftMouseDown, .leftMouseUp, .rightMouseDown, .mouseMoved, .keyDown]
        ) { [weak self] e in
            guard let self else { return e }
            self.eventCount += 1
            let kind: String
            switch e.type {
            case .keyDown: kind = "key"
            case .mouseMoved: kind = "move"
            case .leftMouseUp: kind = "up"
            default: kind = "down"
            }
            self.lastEventLabel.stringValue =
                "Last event: \(kind) \(tagString(e)) win=\(e.windowNumber) n=\(self.eventCount)"
            return e
        }
        window.acceptsMouseMovedEvents = true
    }

    func placeWindow() {
        let args = CommandLine.arguments
        if let i = args.firstIndex(of: "--at"), i + 1 < args.count {
            let parts = args[i + 1].split(separator: ",").compactMap { Double($0) }
            if parts.count == 2 {
                // Global top-left origin -> AppKit bottom-left origin for setFrameTopLeftPoint.
                let primaryHeight = NSScreen.screens.first?.frame.height ?? 0
                window.setFrameTopLeftPoint(NSPoint(x: parts[0], y: primaryHeight - parts[1]))
                return
            }
        }
        window.center()
    }

    @objc func incrementPressed() {
        count += 1
        countLabel.stringValue = "Count: \(count)"
    }

    @objc func sendPressed() {
        sentLabel.stringValue = "Sent"
    }

    @objc func greetPressed() {
        let name = nameField.stringValue.isEmpty ? "nobody" : nameField.stringValue
        greetLabel.stringValue = "Hello, \(name)"
    }

    @objc func controlUsed(_ sender: NSButton) {
        lastEventLabel.stringValue = "Last event: checkbox \(sender.state == .on ? "on" : "off")"
    }

    func numberOfRows(in tableView: NSTableView) -> Int { 20 }

    func tableView(_ t: NSTableView, objectValueFor c: NSTableColumn?, row: Int) -> Any? {
        "Row \(row + 1)"
    }

    func tableViewSelectionDidChange(_ note: Notification) {
        guard let t = note.object as? NSTableView else { return }
        selectionLabel.stringValue = t.selectedRow >= 0 ? "Selected: Row \(t.selectedRow + 1)" : "Selected: none"
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ app: NSApplication) -> Bool { true }
}

let app = NSApplication.shared
let controller = Controller()
app.delegate = controller
app.setActivationPolicy(.regular)
app.run()
