#import <AppKit/AppKit.h>
#import <dispatch/dispatch.h>
#include <fcntl.h>
#include <stdbool.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <unistd.h>

// Same rules as native/macos-drag/DragFile.swift. O_NOFOLLOW_ANY rejects
// symlinks anywhere in the walk, including parents swapped after lstat.
static bool localFile(int fd, struct stat *info) {
    struct statfs volume;
    return fstat(fd, info) == 0 && S_ISREG(info->st_mode) && info->st_nlink == 1 &&
           fstatfs(fd, &volume) == 0 && (volume.f_flags & MNT_LOCAL);
}

static bool sameFile(struct stat a, struct stat b) {
    return a.st_dev == b.st_dev && a.st_ino == b.st_ino;
}

int inbound_drag_pin(const char *path) {
    if (!path || path[0] != '/') return -1;
    for (const char *p = path + 1; ; ) {
        size_t n = strcspn(p, "/");
        if (!n || (n == 1 && p[0] == '.') || (n == 2 && !memcmp(p, "..", 2))) return -1;
        if (!p[n]) break;
        p += n + 1;
    }

    struct stat original, pinned;
    if (lstat(path, &original) || !S_ISREG(original.st_mode) || original.st_nlink != 1) return -1;
    int fd = open(path, O_EVTONLY | O_NOFOLLOW_ANY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return -1;
    if (!localFile(fd, &pinned) || !sameFile(original, pinned)) {
        close(fd);
        return -1;
    }
    return fd;
}

bool inbound_drag_matches(int fd, const char *path) {
    int current = inbound_drag_pin(path);
    if (current < 0) return false;
    struct stat a, b;
    bool matches = localFile(fd, &a) && localFile(current, &b) && sameFile(a, b);
    close(current);
    return matches;
}

static NSURL *checkedURL(int fd, NSString *path) {
    NSURL *url = [NSURL fileURLWithPath:path isDirectory:NO];
    if (!inbound_drag_matches(fd, path.UTF8String)) return nil;
    NSNumber *alias = nil;
    if (![url getResourceValue:&alias forKey:NSURLIsAliasFileKey error:nil] ||
        !alias || alias.boolValue || !inbound_drag_matches(fd, url.fileSystemRepresentation)) {
        return nil;
    }
    return url;
}

@interface InboundFileDrag : NSObject <NSDraggingSource>
@property(nonatomic) int descriptor;
@end

// Main thread only. Own the source and its pin until AppKit reports the end,
// even if the window disappears or the user cancels outside the app.
static InboundFileDrag *activeDrag;

@implementation InboundFileDrag
- (void)dealloc {
    close(_descriptor);
}

- (NSDragOperation)draggingSession:(NSDraggingSession *)session
    sourceOperationMaskForDraggingContext:(NSDraggingContext)context {
    // Don't feed the exported download back into our own file-drop handler.
    return context == NSDraggingContextOutsideApplication ? NSDragOperationCopy : NSDragOperationNone;
}

- (BOOL)ignoreModifierKeysForDraggingSession:(NSDraggingSession *)session {
    return YES;
}

- (void)draggingSession:(NSDraggingSession *)session endedAtPoint:(NSPoint)point
              operation:(NSDragOperation)operation {
    if (activeDrag == self) activeDrag = nil;
}
@end

static bool validGesture(NSWindow *window, NSEvent *event) {
    return window && window.isVisible && event.type == NSEventTypeLeftMouseDragged &&
           event.window == window && (NSEvent.pressedMouseButtons & 1);
}

bool inbound_begin_drag(void *rawView, const char *bytes) {
    if (!NSThread.isMainThread || activeDrag) return false;
    @autoreleasepool {
        NSView *view = (__bridge NSView *)rawView;
        NSWindow *window = view.window;
        NSEvent *event = NSApp.currentEvent;
        if (!validGesture(window, event)) return false;

        NSString *path = [NSString stringWithUTF8String:bytes];
        if (!path) return false;
        int fd = inbound_drag_pin(bytes);
        if (fd < 0) return false;
        InboundFileDrag *source = [InboundFileDrag new];
        source.descriptor = fd;
        if (!checkedURL(fd, path)) return false;

        // A quick release followed by a second press can leave the global
        // button bit set. Never attach the old request to the new gesture.
        __block bool ended = false;
        id monitor = [NSEvent addLocalMonitorForEventsMatchingMask:
            (NSEventMaskLeftMouseUp | NSEventMaskLeftMouseDown)
            handler:^NSEvent *(NSEvent *next) {
                ended = true;
                return next;
            }];
        if (!monitor) return false;
        activeDrag = source;
        __weak NSView *weakView = view;
        __weak NSWindow *weakWindow = window;
        // Return from winit's pointer callback before starting AppKit tracking.
        dispatch_async(dispatch_get_main_queue(), ^{
            NSView *target = weakView;
            NSWindow *owner = weakWindow;
            bool started = false;
            @try {
                if (ended || target.window != owner || !validGesture(owner, event)) return;
                NSImage *icon = [NSImage imageNamed:NSImageNameMultipleDocuments];
                if (!icon) return;
                NSPoint p = [target convertPoint:event.locationInWindow fromView:nil];
                NSURL *url = checkedURL(source.descriptor, path);
                if (ended || !url || !validGesture(owner, event)) return;
                NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:url];
                [item setDraggingFrame:NSMakeRect(p.x - 16, p.y - 16, 32, 32) contents:icon];
                started = [target beginDraggingSessionWithItems:@[item]
                                                          event:event source:source] != nil;
            } @finally {
                [NSEvent removeMonitor:monitor];
                if (!started && activeDrag == source) activeDrag = nil;
            }
        });
        return true;
    }
}
