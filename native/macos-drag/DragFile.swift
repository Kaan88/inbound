import AppKit
import Darwin

final class DragFile {
    let path: String
    private let descriptor: CInt

    private init(path: String, descriptor: CInt) {
        self.path = path
        self.descriptor = descriptor
    }

    deinit { close(descriptor) }

    static func fromInput(_ line: String) -> DragFile? {
        guard let bytes = Data(base64Encoded: line),
              let path = String(data: bytes, encoding: .utf8),
              let original = checkedPathInfo(for: path) else { return nil }

        // Keep the vnode alive without opening its contents for reading. If the file is
        // unlinked while the tile is open, its inode cannot be reused for a replacement.
        let descriptor = open(path, O_EVTONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard descriptor >= 0 else { return nil }
        guard let pinned = localOrdinaryFileInfo(descriptor),
              sameIdentity(pinned, original),
              isNotAlias(URL(fileURLWithPath: path, isDirectory: false)) else {
            close(descriptor)
            return nil
        }
        return DragFile(path: path, descriptor: descriptor)
    }

    func urlForDrag() -> URL? {
        // Get fresh path metadata immediately before handing the URL to AppKit.
        let url = URL(fileURLWithPath: path, isDirectory: false)
        guard let pinned = Self.localOrdinaryFileInfo(descriptor),
              let current = Self.checkedPathInfo(for: path),
              Self.sameIdentity(pinned, current),
              Self.isNotAlias(url) else { return nil }
        return url
    }

    private static func checkedPathInfo(for path: String) -> stat? {
        guard path.hasPrefix("/"), path != "/", !path.utf8.contains(0) else { return nil }
        let components = path.dropFirst().split(separator: "/", omittingEmptySubsequences: false)
        var prefix = ""
        var info = stat()
        for (index, component) in components.enumerated() {
            guard !component.isEmpty, component != ".", component != ".." else { return nil }
            prefix += "/" + component
            let expectedType = index == components.count - 1 ? S_IFREG : S_IFDIR
            guard lstat(prefix, &info) == 0,
                  info.st_mode & mode_t(S_IFMT) == mode_t(expectedType) else { return nil }
        }
        return info.st_nlink == 1 ? info : nil
    }

    private static func localOrdinaryFileInfo(_ descriptor: CInt) -> stat? {
        var info = stat()
        var volume = statfs()
        guard fstat(descriptor, &info) == 0,
              info.st_mode & mode_t(S_IFMT) == mode_t(S_IFREG),
              info.st_nlink == 1,
              fstatfs(descriptor, &volume) == 0,
              volume.f_flags & UInt32(MNT_LOCAL) != 0 else { return nil }
        return info
    }

    private static func sameIdentity(_ left: stat, _ right: stat) -> Bool {
        left.st_dev == right.st_dev && left.st_ino == right.st_ino
    }

    private static func isNotAlias(_ url: URL) -> Bool {
        (try? url.resourceValues(forKeys: [.isAliasFileKey]))?.isAliasFile == false
    }

    static func pasteboardWriter(for url: URL) -> NSURL {
        // NSURL provides public.file-url; dragging a string would only deliver text to the receiver.
        url as NSURL
    }
}
