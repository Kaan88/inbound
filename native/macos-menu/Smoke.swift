// CI only. No Accessibility or Screen Recording permission required.
import AppKit
import CoreServices

let args = CommandLine.arguments
if args[1] == "--register" {
    let helper = URL(fileURLWithPath: args[2], isDirectory: true)
    guard LSRegisterURL(helper as CFURL, true) == noErr else {
        fatalError("Could not register the packaged menu helper")
    }
    for input in [URL(string: args[3])!, URL(fileURLWithPath: args[4])] {
        let candidates = NSWorkspace.shared.urlsForApplications(toOpen: input)
        guard candidates.contains(where: {
            $0.resolvingSymlinksInPath().path == helper.resolvingSymlinksInPath().path
        }) else {
            fatalError("Packaged helper missing from Open With for \(input)")
        }
    }
    exit(0)
}

if args[1] == "--open" {
    let helper = URL(fileURLWithPath: args[2], isDirectory: true)
    let input = args[3].hasPrefix("magnet:") ? URL(string: args[3])! : URL(fileURLWithPath: args[3])
    let configuration = NSWorkspace.OpenConfiguration()
    let keys = ["DOWNLOADMANAGER_INSTANCE", "DOWNLOADMANAGER_DATA", "INBOUND_TORRENT_REVIEW_SMOKE"]
    configuration.environment = ProcessInfo.processInfo.environment.filter { keys.contains($0.key) }
    NSWorkspace.shared.open([input], withApplicationAt: helper, configuration: configuration) { app, error in
        guard let app, error == nil else {
            fatalError("Launch Services delivery failed: \(String(describing: error))")
        }
        print(app.processIdentifier)
        exit(0)
    }
    RunLoop.main.run()
    exit(1)
}

let pid = Int(CommandLine.arguments[1])!
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
let visible = windows.contains { window in
    guard window[kCGWindowOwnerPID as String] as? Int == pid,
          window[kCGWindowLayer as String] as? Int == 0,
          let bounds = window[kCGWindowBounds as String] as? [String: NSNumber] else { return false }
    return (bounds["Width"]?.intValue ?? 0) >= 600 && (bounds["Height"]?.intValue ?? 0) >= 400
}
exit(visible ? 0 : 1)
