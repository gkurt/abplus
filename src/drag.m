// What is under the pointer while a tab is dragged outside the app's windows, and windows that are dragged themselves.
#import <AppKit/AppKit.h>
#import <objc/runtime.h>

// Where the pointer is, in points from the top left of the main screen.
void ab_pointer(double *x, double *y) {
    CGEventRef event = CGEventCreate(NULL);
    CGPoint at = event ? CGEventGetLocation(event) : CGPointZero;
    if (event) CFRelease(event);
    *x = at.x;
    *y = at.y;
}

// Whether the window under the pointer is another app's. The desktop is not one.
bool ab_over_other_app(void) {
    @autoreleasepool {
        double x, y;
        ab_pointer(&x, &y);
        CGWindowListOption which = kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements;
        NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(which, kCGNullWindowID));
        // The list is in order, front to back. Windows on other layers are the menu bar, the Dock and drag pictures.
        for (NSDictionary *w in windows) {
            CGRect frame;
            if ([w[(id)kCGWindowLayer] intValue] != 0 || [w[(id)kCGWindowAlpha] doubleValue] == 0) continue;
            if (!CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)w[(id)kCGWindowBounds], &frame)) continue;
            if (CGRectContainsPoint(frame, CGPointMake(x, y))) return [w[(id)kCGWindowOwnerPID] intValue] != getpid();
        }
        return false;
    }
}

// macOS reports a drop that nothing took and Escape in the same way.
bool ab_escape_down(void) {
    return CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, 53);
}

// How long macOS gets to show that it moves a window. It reports the new place only about every 0.1 seconds.
static const NSTimeInterval PATIENCE = 0.5;
static void (*move_window)(id, SEL, NSEvent *);
static __weak NSWindow *moving;
static NSPoint moved_from;
static NSTimeInterval moving_since;

static void begin_move(NSWindow *window, SEL name, NSEvent *event) {
    moving = window;
    moved_from = window.frame.origin;
    moving_since = NSProcessInfo.processInfo.systemUptime;
    move_window(window, name, event);
}

// The keys that were held when the mouse button went down: 1 for Command and 2 for Shift.
static int pressed_with;

int ab_pressed_with(void) {
    return pressed_with;
}

static bool refused;

// Whether macOS has refused a drag since this was asked last.
bool ab_drag_refused(void) {
    bool was = refused;
    refused = false;
    return was;
}

static NSDraggingSession *(*begin_drag)(NSView *, SEL, NSArray *, NSEvent *, id);

// A drag is over when the program that got it has answered. One that hangs never does, and until then macOS begins no other drag. Rune
// takes that for impossible and ends the app. So a refused drag is one that was cancelled at once.
static NSDraggingSession *begin_or_cancel(NSView *view, SEL name, NSArray *items, NSEvent *event, id<NSDraggingSource> source) {
    static NSDraggingSession *last;
    static char owner;
    NSDraggingSession *session = begin_drag(view, name, items, event, source);
    if (session) {
        last = session;
        // Rune lets go of it when the next drag begins, and this one may still end after that.
        objc_setAssociatedObject(session, &owner, source, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        return session;
    }
    refused = true;
    dispatch_async(dispatch_get_main_queue(), ^{
        [source draggingSession:last endedAtPoint:NSEvent.mouseLocation operation:NSDragOperationNone];
    });
    return last;
}

// Rune moves a window itself when macOS seems not to, but it decides that after three mouse events. Then both move the window, and it
// flickers. Rune gets no drags here until macOS has moved the window or had its time.
void ab_watch_mouse(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        Method method = class_getInstanceMethod(NSWindow.class, @selector(performWindowDragWithEvent:));
        move_window = (void (*)(id, SEL, NSEvent *))method_setImplementation(method, (IMP)begin_move);
        Method drag = class_getInstanceMethod(NSView.class, @selector(beginDraggingSessionWithItems:event:source:));
        begin_drag = (void *)method_setImplementation(drag, (IMP)begin_or_cancel);
        NSEventMask which = NSEventMaskLeftMouseDown | NSEventMaskLeftMouseDragged | NSEventMaskLeftMouseUp;
        [NSEvent addLocalMonitorForEventsMatchingMask:which handler:^NSEvent *(NSEvent *event) {
            if (event.type == NSEventTypeLeftMouseDown) {
                NSEventModifierFlags held = event.modifierFlags;
                pressed_with = (held & NSEventModifierFlagCommand ? 1 : 0) | (held & NSEventModifierFlagShift ? 2 : 0);
            }
            NSWindow *window = moving;
            if (!window) return event;
            if (event.type != NSEventTypeLeftMouseDragged) {
                moving = nil;
                return event;
            }
            BOOL took = !NSEqualPoints(window.frame.origin, moved_from);
            BOOL late = NSProcessInfo.processInfo.systemUptime - moving_since > PATIENCE;
            if (!took && !late) return nil;
            moving = nil;
            return event;
        }];
    });
}
