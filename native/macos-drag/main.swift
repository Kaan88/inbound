import AppKit
import Darwin
import UniformTypeIdentifiers

private final class DragPanel: NSPanel {
    override var canBecomeKey: Bool { true }

    override func cancelOperation(_ sender: Any?) {
        (contentView as? DragTile)?.dismissIfIdle()
    }
}

private final class DragTile: NSView, NSDraggingSource {
    static let size = NSSize(width: 300, height: 64)
    private let file: DragFile
    private let name: String
    private let icon: NSImage
    private var downAt: NSPoint?
    private var idleTimer: Timer?
    private var dragging = false

    init(file: DragFile) {
        self.file = file
        let url = URL(fileURLWithPath: file.path, isDirectory: false)
        name = url.lastPathComponent.components(separatedBy: .newlines).joined(separator: " ")
        icon = NSWorkspace.shared.icon(for: UTType(filenameExtension: url.pathExtension) ?? .data)
        super.init(frame: NSRect(origin: .zero, size: Self.size))
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel("Drag \(name) to a folder or app")
    }

    required init?(coder: NSCoder) { return nil }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.windowBackgroundColor.setFill()
        NSBezierPath(rect: bounds).fill()
        NSColor.separatorColor.setStroke()
        NSBezierPath(rect: bounds.insetBy(dx: 0.5, dy: 0.5)).stroke()
        icon.draw(in: NSRect(x: 14, y: 16, width: 32, height: 32))

        let paragraph = NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byTruncatingTail
        (name as NSString).draw(in: NSRect(x: 58, y: 32, width: bounds.width - 70, height: 19), withAttributes: [
            .font: NSFont.systemFont(ofSize: 14, weight: .medium),
            .foregroundColor: NSColor.labelColor,
            .paragraphStyle: paragraph,
        ])
        ("Drag to a folder or app" as NSString).draw(at: NSPoint(x: 58, y: 14), withAttributes: [
            .font: NSFont.systemFont(ofSize: 12),
            .foregroundColor: NSColor.secondaryLabelColor,
        ])
    }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: .openHand)
    }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func keyDown(with event: NSEvent) {
        if event.charactersIgnoringModifiers == "\u{1b}" {
            dismissIfIdle()
        } else {
            super.keyDown(with: event)
        }
    }

    override func mouseDown(with event: NSEvent) {
        downAt = event.locationInWindow
        restartIdleTimer()
    }

    override func mouseUp(with event: NSEvent) { downAt = nil }
    override func mouseMoved(with event: NSEvent) { restartIdleTimer() }

    override func mouseDragged(with event: NSEvent) {
        guard !dragging, let downAt else { return }
        let position = event.locationInWindow
        guard abs(position.x - downAt.x) >= 4 || abs(position.y - downAt.y) >= 4 else { return }
        self.downAt = nil

        // A file can disappear or be replaced while the tile is on screen.
        guard let url = file.urlForDrag() else {
            dismissIfIdle()
            return
        }
        let item = NSDraggingItem(pasteboardWriter: DragFile.pasteboardWriter(for: url))
        let point = convert(position, from: nil)
        item.setDraggingFrame(NSRect(x: point.x - 16, y: point.y - 16, width: 32, height: 32), contents: icon)
        dragging = true
        idleTimer?.invalidate()
        beginDraggingSession(with: [item], event: event, source: self)
    }

    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        .copy
    }

    func ignoreModifierKeys(for session: NSDraggingSession) -> Bool { true }

    func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation) {
        dragging = false
        dismissIfIdle()
    }

    func restartIdleTimer() {
        guard !dragging else { return }
        idleTimer?.invalidate()
        idleTimer = Timer.scheduledTimer(timeInterval: 30, target: self, selector: #selector(idleTimedOut(_:)),
                                         userInfo: nil, repeats: false)
    }

    @objc private func idleTimedOut(_ timer: Timer) { dismissIfIdle() }

    func dismissIfIdle() {
        guard !dragging else { return }
        NSApp.terminate(nil)
    }
}

private final class DragApplication: NSObject, NSApplicationDelegate {
    private let file: DragFile
    private var panel: DragPanel?
    private var outsideClicks: Any?
    private var shownAt: TimeInterval = 0

    init(file: DragFile) { self.file = file }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let pointer = NSEvent.mouseLocation
        guard let screen = NSScreen.screens.first(where: { $0.frame.contains(pointer) }) ?? NSScreen.main else {
            exit(EXIT_FAILURE)
        }
        let area = screen.visibleFrame
        let size = DragTile.size
        let x = max(area.minX, min(pointer.x - 32, area.maxX - size.width))
        let y = max(area.minY, min(pointer.y - size.height / 2, area.maxY - size.height))
        let panel = DragPanel(
            contentRect: NSRect(origin: NSPoint(x: x, y: y), size: size),
            styleMask: .borderless, backing: .buffered, defer: false
        )
        let tile = DragTile(file: file)
        panel.title = "Inbound Download Manager - drag file"
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.hidesOnDeactivate = false
        panel.hasShadow = true
        panel.acceptsMouseMovedEvents = true
        panel.contentView = tile
        self.panel = panel

        outsideClicks = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak tile] _ in
            tile?.dismissIfIdle()
        }
        shownAt = ProcessInfo.processInfo.systemUptime
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        panel.orderFrontRegardless()
        panel.makeFirstResponder(tile)
        panel.displayIfNeeded()
        guard panel.isVisible else { exit(EXIT_FAILURE) }
        tile.restartIdleTimer()
        print("READY")
        fflush(stdout)
    }

    func applicationDidResignActive(_ notification: Notification) {
        // Closing the browser popup can briefly give focus back to the browser.
        if ProcessInfo.processInfo.systemUptime - shownAt >= 1.5 {
            (panel?.contentView as? DragTile)?.dismissIfIdle()
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        if let outsideClicks { NSEvent.removeMonitor(outsideClicks) }
    }
}

guard let line = readLine(), let file = DragFile.fromInput(line) else { exit(EXIT_FAILURE) }
let app = NSApplication.shared
guard app.setActivationPolicy(.accessory) else { exit(EXIT_FAILURE) }
private let dragApplication = DragApplication(file: file)
app.delegate = dragApplication
withExtendedLifetime(dragApplication) { app.run() }
