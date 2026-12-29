// What is under the pointer while a tab is dragged outside the app's windows.
#import <AppKit/AppKit.h>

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
