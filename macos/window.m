// Put into abp by window.sh. It keeps the app behind all windows while it believes to be in front, and sends it clicks and keys.
// The mouse, the keyboard and the clipboard of the person at the computer are not used.
#import <ApplicationServices/ApplicationServices.h>
#import <AppKit/AppKit.h>
#import <WebKit/WebKit.h>
#import <objc/runtime.h>

static BOOL (*set_policy)(id, SEL, NSInteger);

static BOOL yes(id self, SEL name) { return YES; }
static void nothing(id self, SEL name) {}
static BOOL stay_out(id self, SEL name, NSInteger policy) { return set_policy(self, name, NSApplicationActivationPolicyAccessory); }
static void behind(NSWindow *self, SEL name) { [self orderBack:nil]; }
static NSWindowOcclusionState shown(id self, SEL name) { return NSWindowOcclusionStateVisible; }
static NSInteger button(NSEvent *self, SEL name) { return self.type == NSEventTypeRightMouseDown || self.type == NSEventTypeRightMouseUp; }
static NSPasteboard *own_clipboard(id self, SEL name) { return [NSPasteboard pasteboardWithName:@"abplus-window-test"]; }

static void replace(Class class, NSString *name, void *with) {
    Method method = class_getInstanceMethod(class, NSSelectorFromString(name));
    if (method) class_replaceMethod(class, method_getName(method), (IMP)with, method_getTypeEncoding(method));
}

/// Web pages stop drawing in a window that is covered.
static void keep_drawing(NSView *view) {
    SEL detect = NSSelectorFromString(@"_setWindowOcclusionDetectionEnabled:");
    if ([view isKindOfClass:WKWebView.class] && [view respondsToSelector:detect]) {
        ((void (*)(id, SEL, BOOL))[view methodForSelector:detect])(view, detect, NO);
    }
    for (NSView *inner in view.subviews) keep_drawing(inner);
}

static NSWindow *window(void) {
    for (NSWindow *w in NSApp.windows) {
        if (w.visible && w.frame.size.width >= 300) return w;
    }
    return nil;
}

static void after(double seconds, void (^what)(void)) {
    dispatch_after(dispatch_time(0, (int64_t)(seconds * NSEC_PER_SEC)), dispatch_get_main_queue(), what);
}

/// The keys that are held during a click or a drag.
static NSEventModifierFlags holding;

static void mouse(NSEventType type, NSPoint at, NSInteger clicks) {
    NSWindow *w = window();
    [NSApp sendEvent:[NSEvent mouseEventWithType:type
                                    location:NSMakePoint(at.x, w.frame.size.height - at.y)
                               modifierFlags:holding
                                   timestamp:NSProcessInfo.processInfo.systemUptime
                                windowNumber:w.windowNumber
                                     context:nil
                                 eventNumber:1
                                  clickCount:clicks
                                    pressure:1]];
}

static void click(NSPoint at, NSEventType down, NSEventType up, NSInteger clicks) {
    mouse(NSEventTypeMouseMoved, at, 0);
    for (NSInteger i = 1; i <= clicks; i++) {
        mouse(down, at, i);
        mouse(up, at, i);
    }
}

/// Whether a drag of this tool is going on. The button of the real mouse is up all the time.
static BOOL dragging;

static NSUInteger buttons(id self, SEL name) { return dragging; }

/// Takes the place of macOS when the app hands over a drag. macOS would drop it where the real pointer is. This says what is in it, and ends it.
static NSDraggingSession *hand_over(NSView *view, SEL name, NSArray<NSDraggingItem *> *items, NSEvent *event, id<NSDraggingSource> source) {
    fprintf(stderr, "Handed over:\n");
    for (NSDraggingItem *one in items) {
        id item = one.item;
        NSString *url = [item isKindOfClass:NSPasteboardItem.class] ? [item stringForType:NSPasteboardTypeFileURL] : nil;
        fprintf(stderr, "  %s\n", [NSURL URLWithString:url ?: @""].path.UTF8String ?: "something else");
    }
    // As with a program that never answers. macOS refuses all drags after that.
    BOOL hangs = getenv("WINDOW_DRAG_HANGS") != NULL;
    static BOOL waiting;
    if (waiting) return fprintf(stderr, "  Refused\n"), nil;
    waiting = hangs;
    NSDraggingSession *session = [NSDraggingSession new];
    if (hangs) return session;
    after(0.3, ^{
        [source draggingSession:session sourceOperationMaskForDraggingContext:NSDraggingContextOutsideApplication];
        [source draggingSession:session endedAtPoint:NSZeroPoint operation:NSDragOperationCopy];
    });
    return session;
}

/// `held` is how long the button is down before the mouse moves.
static void drag(NSPoint from, NSPoint to, double held) {
    mouse(NSEventTypeMouseMoved, from, 0);
    mouse(NSEventTypeLeftMouseDown, from, 1);
    dragging = YES;
    for (int i = 1; i <= 8; i++) {
        after(held + i * 0.03, ^{
            NSPoint at = NSMakePoint(from.x + (to.x - from.x) * i / 8, from.y + (to.y - from.y) * i / 8);
            mouse(NSEventTypeLeftMouseDragged, at, 1);
            if (i < 8) return;
            dragging = NO;
            mouse(NSEventTypeLeftMouseUp, at, 1);
        });
    }
}

/// The last part of `cmd+shift+a`, and the flags of those before it. `nil` when one of them is no such key.
static NSString *without_flags(NSString *what, NSEventModifierFlags *flags) {
    NSDictionary *held = @{
        @"cmd" : @(NSEventModifierFlagCommand), @"shift" : @(NSEventModifierFlagShift), @"alt" : @(NSEventModifierFlagOption),
        @"ctrl" : @(NSEventModifierFlagControl),
    };
    NSArray<NSString *> *parts = [what componentsSeparatedByString:@"+"];
    *flags = 0;
    for (NSString *part in [parts subarrayWithRange:NSMakeRange(0, parts.count - 1)]) {
        if (!held[part]) return nil;
        *flags |= [held[part] unsignedIntegerValue];
    }
    return parts.lastObject;
}

/// A letter, a digit or a name, after `cmd+`, `shift+`, `alt+` or `ctrl+`.
static BOOL key(NSString *what) {
    NSDictionary *names = @{
        @"return" : @[ @36, @"\r" ], @"tab" : @[ @48, @"\t" ], @"space" : @[ @49, @" " ], @"backspace" : @[ @51, @"\x7f" ],
        @"escape" : @[ @53, @"\x1b" ], @"left" : @[ @123, @"\uF702" ], @"right" : @[ @124, @"\uF703" ], @"down" : @[ @125, @"\uF701" ],
        @"up" : @[ @126, @"\uF700" ],
    };
    // By their places on the keyboard.
    NSString *letters = @"asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.";
    NSEventModifierFlags flags;
    NSString *text = without_flags(what, &flags);
    if (!text) return NO;
    NSArray *named = names[text];
    NSUInteger code = named ? [named[0] unsignedIntegerValue] : text.length == 1 ? [letters rangeOfString:text].location : NSNotFound;
    if (code == NSNotFound) return NO;
    if (named) text = named[1];
    NSWindow *w = window();
    for (NSNumber *type in @[ @(NSEventTypeKeyDown), @(NSEventTypeKeyUp) ]) {
        NSEvent *event = [NSEvent keyEventWithType:type.unsignedIntegerValue
                                          location:NSZeroPoint
                                     modifierFlags:flags
                                         timestamp:NSProcessInfo.processInfo.systemUptime
                                      windowNumber:w.windowNumber
                                           context:nil
                                        characters:flags & NSEventModifierFlagShift ? text.uppercaseString : text
                       charactersIgnoringModifiers:text
                                         isARepeat:NO
                                           keyCode:(unsigned short)code];
        // The app looks at shortcuts before its window does.
        if (flags & NSEventModifierFlagCommand) [NSApp sendEvent:event];
        else [w sendEvent:event];
    }
    return YES;
}

static BOOL step(NSString *what) {
    NSRange colon = [what rangeOfString:@":"];
    NSString *name = without_flags(colon.length ? [what substringToIndex:colon.location] : what, &holding);
    NSString *rest = colon.length ? [what substringFromIndex:colon.location + 1] : @"";
    double n[4] = {0};
    int count = sscanf(rest.UTF8String, "%lf,%lf,%lf,%lf", &n[0], &n[1], &n[2], &n[3]);
    NSPoint a = NSMakePoint(n[0], n[1]), b = NSMakePoint(n[2], n[3]);
    if ([name isEqual:@"wait"]) return YES;
    if ([name isEqual:@"key"]) return key(rest);
    if ([name isEqual:@"click"] && count == 2) return click(a, NSEventTypeLeftMouseDown, NSEventTypeLeftMouseUp, 1), YES;
    // The keys are let go before the button.
    if ([name isEqual:@"early"] && count == 2) {
        mouse(NSEventTypeMouseMoved, a, 0);
        mouse(NSEventTypeLeftMouseDown, a, 1);
        holding = 0;
        return mouse(NSEventTypeLeftMouseUp, a, 1), YES;
    }
    if ([name isEqual:@"double"] && count == 2) return click(a, NSEventTypeLeftMouseDown, NSEventTypeLeftMouseUp, 2), YES;
    if ([name isEqual:@"right"] && count == 2) return click(a, NSEventTypeRightMouseDown, NSEventTypeRightMouseUp, 1), YES;
    if ([name isEqual:@"move"] && count == 2) return mouse(NSEventTypeMouseMoved, a, 0), YES;
    if ([name isEqual:@"drag"] && count == 4) return drag(a, b, 0), YES;
    if ([name isEqual:@"hold"] && count == 4) return drag(a, b, 0.35), YES;
    return NO;
}

__attribute__((constructor)) static void begin(void) {
    // Not for the programs that the app starts.
    unsetenv("DYLD_INSERT_LIBRARIES");
    Class app = NSApplication.class, frame = NSWindow.class;
    set_policy = (void *)class_getMethodImplementation(app, @selector(setActivationPolicy:));
    replace(app, @"setActivationPolicy:", stay_out);
    replace(app, @"activate", nothing);
    replace(app, @"activateIgnoringOtherApps:", nothing);
    replace(app, @"isActive", yes);
    replace(NSRunningApplication.class, @"activateWithOptions:", yes);
    for (NSString *name in @[ @"isKeyWindow", @"isMainWindow" ]) replace(frame, name, yes);
    for (NSString *name in @[ @"makeKeyAndOrderFront:", @"orderFront:", @"orderFrontRegardless" ]) replace(frame, name, behind);
    replace(frame, @"occlusionState", shown);
    replace(NSEvent.class, @"buttonNumber", button);
    for (NSString *name in @[ @"NSView", @"WKWebView", @"PDFView", @"PDFDocumentView" ]) replace(NSClassFromString(name), @"acceptsFirstMouse:", yes);
    replace(object_getClass(NSEvent.class), @"pressedMouseButtons", buttons);
    replace(NSView.class, @"beginDraggingSessionWithItems:event:source:", hand_over);
    replace(object_getClass(NSPasteboard.class), @"generalPasteboard", own_clipboard);
    [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationWillFinishLaunchingNotification object:nil queue:nil usingBlock:^(NSNotification *n) {
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    }];
    ProcessSerialNumber own = {0, kCurrentProcess};
    TransformProcessType(&own, kProcessTransformToUIElementApplication);

    static dispatch_source_t often;
    often = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
    dispatch_source_set_timer(often, 0, 300 * NSEC_PER_MSEC, 0);
    dispatch_source_set_event_handler(often, ^{ keep_drawing(window().contentView.superview); });
    dispatch_resume(often);

    NSArray<NSString *> *steps = [@(getenv("WINDOW_STEPS") ?: "") componentsSeparatedByString:@"\n"];
    [steps enumerateObjectsUsingBlock:^(NSString *what, NSUInteger i, BOOL *stop) {
        if (what.length) after(2 + i, ^{ if (!window() || !step(what)) fprintf(stderr, "window.sh: this step did not work: %s\n", what.UTF8String); });
    }];
    // The number that takes its picture.
    after(2 + steps.count, ^{ printf("window %ld\n", (long)window().windowNumber), fflush(stdout); });
}
