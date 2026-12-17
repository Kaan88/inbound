import AppKit
import CoreGraphics
import Darwin

// Build this separately from the helper with DragFile.swift, then pass the packaged inbound-drag.
// Requires a logged-in WindowServer session. Uses only a fixture file and a unique pasteboard.
@main
@MainActor
struct Smoke {
    private enum Failure: String, Error {
        case usage, setup, acceptedInvalidInput, missingFileURL, notReady, notVisible, didNotDismiss
        case rejectedPinnedInput, rejectedPinnedURL, rejectedRestoredLinkCount, rejectedOriginal, acceptedNewHardLink, acceptedReplacement
    }

    static func main() {
        do {
            guard CommandLine.arguments.count == 2 else { throw Failure.usage }
            try check(helper: URL(fileURLWithPath: CommandLine.arguments[1]))
            print("Drag tile showed, wrote a real file URL to the fixture pasteboard, and dismissed on idle.")
            print("Drag validation rejected a new hard link and a replacement at the original path.")
        } catch {
            // Foundation errors can include paths; report only the stage.
            fputs("macOS drag smoke failed: \((error as? Failure ?? .setup).rawValue)\n", stderr)
            exit(EXIT_FAILURE)
        }
    }

    private static func check(helper: URL) throws {
        let files = FileManager.default
        // Foundation can shorten /private/var back to /var, a symlink.
        // Resolve only the test parent; the helper must reject linked inputs.
        let temporary = files.temporaryDirectory.resolvingSymlinksInPath()
        guard let resolved = realpath(temporary.path, nil) else { throw Failure.setup }
        defer { free(resolved) }
        let physical = String(cString: resolved)
        print("Fixture parent required physical path expansion: \(physical != temporary.path)")
        let directory = URL(fileURLWithPath: physical, isDirectory: true)
            .appendingPathComponent("inbound-drag-\(UUID())", isDirectory: true)
        try files.createDirectory(at: directory, withIntermediateDirectories: false)
        defer { try? files.removeItem(at: directory) }

        let file = directory.appendingPathComponent("Türkçe #100%.txt")
        try Data("fixture".utf8).write(to: file)
        let link = directory.appendingPathComponent("link.txt")
        try files.createSymbolicLink(at: link, withDestinationURL: file)
        let linkedDirectory = directory.appendingPathComponent("linked-folder")
        let subdirectory = directory.appendingPathComponent("real-folder", isDirectory: true)
        try files.createDirectory(at: subdirectory, withIntermediateDirectories: false)
        try files.copyItem(at: file, to: subdirectory.appendingPathComponent(file.lastPathComponent))
        try files.createSymbolicLink(at: linkedDirectory, withDestinationURL: subdirectory)
        let hardLinkedFile = directory.appendingPathComponent("hard-linked-file.txt")
        let hardLink = directory.appendingPathComponent("hard-link.txt")
        try files.copyItem(at: file, to: hardLinkedFile)
        try files.linkItem(at: hardLinkedFile, to: hardLink)

        let output = directory.appendingPathComponent("helper.stdout")
        for invalid in ["invalid base64!", encode("relative.txt"), encode(file.path + "\0"), encode("/"),
                        encode(directory.path), encode(file.path + "/"), encode(link.path),
                        encode(linkedDirectory.appendingPathComponent(file.lastPathComponent).path),
                        encode(hardLinkedFile.path),
                        encode(directory.appendingPathComponent("missing.txt").path)] {
            let process = try start(helper: helper, line: invalid, output: output)
            defer { if process.isRunning { process.terminate() } }
            guard wait(seconds: 10, until: { !process.isRunning }),
                  process.terminationStatus != 0, (try Data(contentsOf: output)).isEmpty else {
                throw Failure.acceptedInvalidInput
            }
        }

        try checkPinnedFile(in: directory)
        guard let checked = DragFile.fromInput(encode(file.path))?.urlForDrag() else { throw Failure.rejectedOriginal }
        let pasteboard = NSPasteboard.withUniqueName()
        defer { pasteboard.releaseGlobally() }
        let options: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
        guard pasteboard.writeObjects([DragFile.pasteboardWriter(for: checked)]),
              pasteboard.pasteboardItems?.first?.types.contains(.fileURL) == true,
              let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: options) as? [URL],
              urls.count == 1, urls[0].isFileURL, urls[0].path == file.path else {
            throw Failure.missingFileURL
        }

        let process = try start(helper: helper, line: encode(file.path), output: output)
        defer { if process.isRunning { process.terminate() } }
        let ready = Data("READY\n".utf8)
        guard wait(seconds: 10, until: { !process.isRunning || (try? Data(contentsOf: output)) == ready }),
              process.isRunning, (try Data(contentsOf: output)) == ready else {
            throw Failure.notReady
        }
        guard wait(seconds: 5, until: { hasTile(pid: process.processIdentifier) }) else {
            throw Failure.notVisible
        }
        guard wait(seconds: 40, until: { !process.isRunning }),
              process.terminationReason == .exit, process.terminationStatus == 0,
              (try Data(contentsOf: output)) == ready else {
            throw Failure.didNotDismiss
        }
    }

    private static func checkPinnedFile(in directory: URL) throws {
        let files = FileManager.default
        let file = directory.appendingPathComponent("pinned.txt")
        let link = directory.appendingPathComponent("new-hard-link.txt")
        let fixture = Data("fixture".utf8)
        try fixture.write(to: file)
        guard let pinned = DragFile.fromInput(encode(file.path)) else { throw Failure.rejectedPinnedInput }
        guard pinned.urlForDrag()?.path == file.path else { throw Failure.rejectedPinnedURL }

        try files.linkItem(at: file, to: link)
        guard pinned.urlForDrag() == nil else { throw Failure.acceptedNewHardLink }
        try files.removeItem(at: link)
        guard pinned.urlForDrag()?.path == file.path else { throw Failure.rejectedRestoredLinkCount }

        try files.removeItem(at: file)
        try fixture.write(to: file)
        // The replacement has the same name and contents and would pass a fresh launch.
        guard DragFile.fromInput(encode(file.path))?.urlForDrag() != nil else { throw Failure.setup }
        guard pinned.urlForDrag() == nil else { throw Failure.acceptedReplacement }
    }

    private static func encode(_ path: String) -> String {
        Data(path.utf8).base64EncodedString()
    }

    private static func start(helper: URL, line: String, output: URL) throws -> Process {
        try Data().write(to: output)
        let stdout = try FileHandle(forWritingTo: output)
        defer { try? stdout.close() }
        let input = Pipe()
        let process = Process()
        process.executableURL = helper
        process.standardInput = input
        process.standardOutput = stdout
        process.standardError = FileHandle.nullDevice
        try process.run()
        do {
            try input.fileHandleForWriting.write(contentsOf: Data((line + "\n").utf8))
            try input.fileHandleForWriting.close()
            return process
        } catch {
            if process.isRunning { process.terminate() }
            throw error
        }
    }

    private static func wait(seconds: TimeInterval, until condition: () -> Bool) -> Bool {
        let deadline = ProcessInfo.processInfo.systemUptime + seconds
        while !condition() {
            if ProcessInfo.processInfo.systemUptime >= deadline { return false }
            Thread.sleep(forTimeInterval: 0.05)
        }
        return true
    }

    private static func hasTile(pid: pid_t) -> Bool {
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
            as? [[String: Any]] ?? []
        return windows.contains { window in
            guard window[kCGWindowOwnerPID as String] as? pid_t == pid,
                  let bounds = window[kCGWindowBounds as String] as? [String: NSNumber],
                  let width = bounds["Width"]?.intValue, let height = bounds["Height"]?.intValue else { return false }
            return (290...320).contains(width) && (55...85).contains(height)
        }
    }
}
