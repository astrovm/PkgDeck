// Exercise the AppKit bridge on the main thread in a separate process.
// No window is shown and the test does not register for notifications.
#import <AppKit/AppKit.h>
#include <stdio.h>
#include <stdlib.h>

#define CHECK(condition) do { \
    if (!(condition)) { \
        fprintf(stderr, "AppKit frame check at line %d failed: %s\n", __LINE__, #condition); \
        exit(EXIT_FAILURE); \
    } \
} while (0)

int pkgdeck_mac_unify_title_bar(void *view, int unified, int custom);

static void check(NSWindow *window, int unified, int custom) {
    NSView *view = window.contentView;
    CHECK(pkgdeck_mac_unify_title_bar(view, unified, custom));
    BOOL full = unified || custom;
    CHECK(((window.styleMask & NSWindowStyleMaskFullSizeContentView) != 0) == full);
    CHECK(window.titlebarAppearsTransparent == full);
    CHECK(window.titleVisibility == (full ? NSWindowTitleHidden : NSWindowTitleVisible));
    CHECK((window.toolbar != nil) == unified);
    CHECK(window.contentView == view);
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSWindow *window = [[NSWindow alloc]
            initWithContentRect:NSMakeRect(0, 0, 820, 520)
            styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskResizable |
                      NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable
            backing:NSBackingStoreBuffered defer:NO];
        CHECK(window != nil);
        check(window, 0, 0); // Modern
        check(window, 0, 1); // custom frame, no blank native title bar
        check(window, 1, 0); // macOS 27, traffic lights over the sidebar
        NSToolbar *toolbar = window.toolbar;
        check(window, 1, 0);
        CHECK(window.toolbar == toolbar);
        check(window, 0, 1);
        check(window, 0, 0);
        check(window, 1, 0);
        check(window, 0, 0);
        window.styleMask = NSWindowStyleMaskBorderless;
        CHECK(!pkgdeck_mac_unify_title_bar(window.contentView, 1, 0));
        CHECK(pkgdeck_mac_unify_title_bar(NULL, 0, 1));
        [window release];
    }
    return 0;
}
