// The dialogs of other apps for opening and saving files: finds them, and puts a path in one. It goes through macOS's Accessibility
// functions, which need the person's permission. Every question to another app can take until TIMEOUT, so none is asked on the main thread.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>

static const float TIMEOUT = 1.0;
// A window shows a few buttons and a view at most. More than this is not looked at for a dialog.
static const CFIndex MOST_PARTS = 40;

typedef void (*Found)(uint64_t dialog, bool saves, const char *app, const char *bundle, const double at[4]);
typedef void (*Told)(uint64_t dialog, bool folders);
typedef void (*Gone)(uint64_t dialog);
typedef void (*Changed)(void);

@interface ABDialog : NSObject
@property(readonly) uint64_t number;
@property(readonly) pid_t pid;
@property(readonly) id element;
@property id observer;
@property BOOL saves, told;
// The person has the dialog itself again, or the choice is made.
@property(atomic) BOOL left;
@end

@implementation ABDialog
- (instancetype)initWith:(id)element pid:(pid_t)pid {
    static uint64_t last;
    self = [super init];
    _number = ++last;
    _element = element;
    _pid = pid;
    return self;
}
@end

// These belong to the thread `watcher`, except `dialogs`, which has a lock.
static NSThread *watcher;
static NSMutableDictionary<NSNumber *, ABDialog *> *dialogs;
static id front_observer;
static pid_t front_pid;
static NSTimer *timer;
static BOOL watching;
static NSSet<NSString *> *skipped;
static NSString *only;
static Found on_found;
static Told on_told;
static Gone on_gone;

// Asking other apps.

static id ask(id element, NSString *name) {
    CFTypeRef value = NULL;
    if (!element || AXUIElementCopyAttributeValue((__bridge AXUIElementRef)element, (__bridge CFStringRef)name, &value) != kAXErrorSuccess) return nil;
    return CFBridgingRelease(value);
}

static NSString *text(id element, NSString *name) {
    id value = ask(element, name);
    return [value isKindOfClass:NSString.class] ? value : @"";
}

static BOOL is_on(id element, NSString *name) {
    id value = ask(element, name);
    return [value isKindOfClass:NSNumber.class] && [value boolValue];
}

static NSString *name_of(id element) {
    return text(element, @"AXIdentifier");
}

static NSArray *parts(id element) {
    CFArrayRef list = NULL;
    AXError e = AXUIElementCopyAttributeValues((__bridge AXUIElementRef)element, kAXChildrenAttribute, 0, MOST_PARTS, &list);
    return e == kAXErrorSuccess ? CFBridgingRelease(list) : @[];
}

static id find(id element, int deep, NSString *name) {
    for (id part in parts(element)) {
        if ([name_of(part) isEqualToString:name]) return part;
        id found = deep > 1 ? find(part, deep - 1, name) : nil;
        if (found) return found;
    }
    return nil;
}

static id app_of(pid_t pid) {
    return CFBridgingRelease(AXUIElementCreateApplication(pid));
}

static BOOL is_dialog(id element) {
    NSString *name = name_of(element);
    return [name isEqualToString:@"open-panel"] || [name isEqualToString:@"save-panel"];
}

static BOOL is_gone(id element) {
    CFTypeRef role = NULL;
    AXError e = AXUIElementCopyAttributeValue((__bridge AXUIElementRef)element, kAXRoleAttribute, &role);
    if (role) CFRelease(role);
    return e == kAXErrorInvalidUIElement;
}

static BOOL runs(pid_t pid) {
    return kill(pid, 0) == 0 || errno == EPERM;
}

static pid_t app_in_front(void) {
    return NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
}

// Watching.

static void look_at(id element, pid_t pid);

static void on_watcher(void (^what)(void)) {
    CFRunLoopRef loop = (__bridge CFRunLoopRef)watcher.threadDictionary[@"loop"];
    CFRunLoopPerformBlock(loop, kCFRunLoopCommonModes, what);
    CFRunLoopWakeUp(loop);
}

static void after(double seconds, void (^what)(void)) {
    CFRunLoopTimerRef t = CFRunLoopTimerCreateWithHandler(NULL, CFAbsoluteTimeGetCurrent() + seconds, 0, 0, 0, ^(CFRunLoopTimerRef _) { what(); });
    CFRunLoopAddTimer(CFRunLoopGetCurrent(), t, kCFRunLoopCommonModes);
    CFRelease(t);
}

static ABDialog *dialog_with(id element) {
    @synchronized(dialogs) {
        for (ABDialog *d in dialogs.allValues) if (CFEqual((__bridge CFTypeRef)d.element, (__bridge CFTypeRef)element)) return d;
    }
    return nil;
}

static ABDialog *dialog_numbered(uint64_t number) {
    @synchronized(dialogs) { return dialogs[@(number)]; }
}

static void drop(id observer) {
    if (observer) CFRunLoopSourceInvalidate(AXObserverGetRunLoopSource((__bridge AXObserverRef)observer));
}

static void forget(ABDialog *d) {
    @synchronized(dialogs) {
        if (!dialogs[@(d.number)]) return;
        [dialogs removeObjectForKey:@(d.number)];
    }
    drop(d.observer);
    // Its picker closes with it, and the person was working in that app.
    if (!d.left && app_in_front() == getpid() && runs(d.pid)) {
        AXUIElementSetAttributeValue((__bridge AXUIElementRef)app_of(d.pid), kAXFrontmostAttribute, kCFBooleanTrue);
    }
    on_gone(d.number);
}

static void heard(AXObserverRef observer, AXUIElementRef e, CFStringRef what, void *context) {
    @autoreleasepool {
        id element = (__bridge id)e;
        if (CFEqual(what, kAXUIElementDestroyedNotification)) {
            ABDialog *d = dialog_with(element);
            if (d) forget(d);
            return;
        }
        pid_t pid = 0;
        if (!watching || AXUIElementGetPid(e, &pid) != kAXErrorSuccess) return;
        if (CFEqual(what, kAXFocusedWindowChangedNotification)) return look_at(element, pid);
        // The same window can show as a new dialog.
        ABDialog *old = dialog_with(element);
        if (old.left) forget(old);
        look_at(element, pid);
    }
}

static id observe(pid_t pid, id element, NSArray<NSString *> *names, BOOL *failed) {
    AXObserverRef made = NULL;
    if (AXObserverCreate(pid, heard, &made) != kAXErrorSuccess) return nil;
    id observer = CFBridgingRelease(made);
    for (NSString *name in names) {
        AXError e = AXObserverAddNotification(made, (__bridge AXUIElementRef)element, (__bridge CFStringRef)name, NULL);
        // An app that has just started can't answer yet, and one that hangs doesn't.
        if (e == kAXErrorCannotComplete && failed) {
            *failed = YES;
            return nil;
        }
    }
    CFRunLoopAddSource(CFRunLoopGetCurrent(), AXObserverGetRunLoopSource(made), kCFRunLoopCommonModes);
    return observer;
}

// While a picker is open. Not every app says that its dialog has gone.
static void check(void) {
    NSArray<ABDialog *> *all;
    @synchronized(dialogs) { all = dialogs.allValues; }
    BOOL open = NO;
    for (ABDialog *d in all) {
        if (!runs(d.pid) || is_gone(d.element)) {
            forget(d);
            continue;
        }
        if (d.left) continue;
        open = YES;
        // A dialog that can take a folder has its button on before anything is chosen.
        if (!d.told && !d.saves) {
            d.told = YES;
            on_told(d.number, is_on(find(d.element, 3, @"OKButton"), @"AXEnabled"));
        }
    }
    if (open || !timer) return;
    [timer invalidate];
    timer = nil;
}

static void read_place(id element, double at[4]) {
    CGPoint point = CGPointZero;
    CGSize size = CGSizeZero;
    id where = ask(element, @"AXPosition"), wide = ask(element, @"AXSize");
    if (where) AXValueGetValue((__bridge AXValueRef)where, kAXValueTypeCGPoint, &point);
    if (wide) AXValueGetValue((__bridge AXValueRef)wide, kAXValueTypeCGSize, &size);
    at[0] = point.x, at[1] = point.y, at[2] = size.width, at[3] = size.height;
}

static void report(id element, pid_t pid) {
    if (dialog_with(element)) return;
    ABDialog *d = [[ABDialog alloc] initWith:element pid:pid];
    d.saves = [name_of(element) isEqualToString:@"save-panel"];
    @synchronized(dialogs) { dialogs[@(d.number)] = d; }
    d.observer = observe(pid, element, @[(__bridge NSString *)kAXUIElementDestroyedNotification], NULL);
    double at[4];
    read_place(element, at);
    NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    NSString *path = app.executableURL.path ?: @"";
    NSString *name = app.localizedName ?: path.lastPathComponent;
    on_found(d.number, d.saves, name.UTF8String, (app.bundleIdentifier ?: path).UTF8String, at);
    if (timer) return;
    timer = [NSTimer timerWithTimeInterval:0.7 repeats:YES block:^(NSTimer *_) { check(); }];
    timer.tolerance = 0.2;
    [NSRunLoop.currentRunLoop addTimer:timer forMode:NSRunLoopCommonModes];
}

// Finds a dialog in a window, or in a sheet of it.
static void look_at(id element, pid_t pid) {
    if (is_dialog(element)) return report(element, pid);
    for (id part in parts(element)) {
        if ([text(part, @"AXRole") isEqualToString:@"AXSheet"] && is_dialog(part)) return report(part, pid);
    }
}

// AB+ itself, also other copies of it, and what the person has left out.
static BOOL is_left_alone(NSRunningApplication *app) {
    NSString *path = app.executableURL.path ?: @"", *bundle = app.bundleIdentifier ?: path;
    if (app.processIdentifier == getpid() || [bundle hasPrefix:@"local.lab.abplus"] || [path.lastPathComponent isEqualToString:@"abp"]) return YES;
    if (only && ![path.lastPathComponent isEqualToString:only]) return YES;
    return [skipped containsObject:bundle];
}

static void follow(pid_t pid, int tries) {
    if (!watching) return;
    NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    // The app that asked stays watched while its picker is in front.
    if (pid == getpid()) return;
    drop(front_observer);
    front_observer = nil;
    front_pid = pid;
    if (!app || is_left_alone(app)) return;
    id element = app_of(pid);
    NSArray *names = @[
        (__bridge NSString *)kAXWindowCreatedNotification, (__bridge NSString *)kAXSheetCreatedNotification,
        (__bridge NSString *)kAXFocusedWindowChangedNotification
    ];
    BOOL failed = NO;
    front_observer = observe(pid, element, names, &failed);
    if (failed) {
        if (tries < 4) after(0.3 * (1 << tries), ^{ if (front_pid == pid) follow(pid, tries + 1); });
        return;
    }
    id window = ask(element, @"AXFocusedWindow");
    if (window) look_at(window, pid);
}

@interface ABWatch : NSObject
@end

@implementation ABWatch
+ (void)run {
    @autoreleasepool {
        NSThread.currentThread.threadDictionary[@"loop"] = (__bridge id)CFRunLoopGetCurrent();
        // Without something to wait for, a run loop ends.
        [NSRunLoop.currentRunLoop addPort:NSMachPort.port forMode:NSRunLoopCommonModes];
        dispatch_semaphore_signal(NSThread.currentThread.threadDictionary[@"ready"]);
    }
    while (YES) @autoreleasepool { [NSRunLoop.currentRunLoop runMode:NSDefaultRunLoopMode beforeDate:NSDate.distantFuture]; }
}
+ (void)activated:(NSNotification *)n {
    pid_t pid = [n.userInfo[NSWorkspaceApplicationKey] processIdentifier];
    on_watcher(^{ follow(pid, 0); });
}
+ (void)ended:(NSNotification *)n {
    on_watcher(^{ check(); });
}
@end

bool ab_dialogs_allowed(void) {
    return AXIsProcessTrusted();
}

// Puts this app in the list of System Settings, where the person can turn it on.
void ab_dialogs_ask(void) {
    AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)@{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES});
}

// Calls `changed` on the main thread when the person has allowed or forbidden something in that list.
void ab_dialogs_on_change(Changed changed) {
    NSDistributedNotificationCenter *center = NSDistributedNotificationCenter.defaultCenter;
    [center addObserverForName:@"com.apple.accessibility.api" object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *_) {
        // The answer changes a moment after this.
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 2), dispatch_get_main_queue(), ^{ changed(); });
    }];
}

// Starts or stops watching the app in front. `skip` has the bundle IDs of apps to leave out, one on each line. Runs on the main thread.
void ab_dialogs_watch(bool on, const char *skip, const char *only_name, Found found, Told told, Gone gone) {
    if (!on && !watcher) return;
    if (!watcher) {
        dialogs = [NSMutableDictionary new];
        on_found = found, on_told = told, on_gone = gone;
        AXUIElementRef all = AXUIElementCreateSystemWide();
        AXUIElementSetMessagingTimeout(all, TIMEOUT);
        CFRelease(all);
        watcher = [[NSThread alloc] initWithTarget:ABWatch.class selector:@selector(run) object:nil];
        watcher.name = @"dialogs";
        watcher.qualityOfService = NSQualityOfServiceUserInitiated;
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        watcher.threadDictionary[@"ready"] = ready;
        [watcher start];
        dispatch_semaphore_wait(ready, DISPATCH_TIME_FOREVER);
    }
    NSNotificationCenter *center = NSWorkspace.sharedWorkspace.notificationCenter;
    [center removeObserver:ABWatch.class];
    if (on) {
        [center addObserver:ABWatch.class selector:@selector(activated:) name:NSWorkspaceDidActivateApplicationNotification object:nil];
        [center addObserver:ABWatch.class selector:@selector(ended:) name:NSWorkspaceDidTerminateApplicationNotification object:nil];
    }
    NSSet *leave = [NSSet setWithArray:[@(skip) componentsSeparatedByString:@"\n"]];
    NSString *one = only_name ? @(only_name) : nil;
    pid_t pid = app_in_front();
    on_watcher(^{
        watching = on, skipped = leave, only = one;
        if (on) return follow(pid, 0);
        drop(front_observer);
        front_observer = nil;
        front_pid = 0;
        NSArray<ABDialog *> *all;
        @synchronized(dialogs) { all = dialogs.allValues; }
        for (ABDialog *d in all) forget(d);
    });
}

// Where a window of this size goes to be over a dialog: in the middle of it, on the same screen. In points from the top left.
void ab_dialog_place(const double at[4], double width, double height, double out[4]) {
    double top = NSMaxY(NSScreen.screens.firstObject.frame);
    NSPoint middle = NSMakePoint(at[0] + at[2] / 2, top - at[1] - at[3] / 2);
    NSScreen *screen = NSScreen.mainScreen;
    for (NSScreen *s in NSScreen.screens) if (NSPointInRect(middle, s.frame)) screen = s;
    NSRect room = screen.visibleFrame;
    width = MIN(width, room.size.width), height = MIN(height, room.size.height);
    double x = MAX(NSMinX(room), MIN(middle.x - width / 2, NSMaxX(room) - width));
    double y = MAX(NSMinY(room), MIN(middle.y - height / 2, NSMaxY(room) - height));
    out[0] = x, out[1] = top - y - height, out[2] = width, out[3] = height;
}

// Putting a path in a dialog. This goes through the sheet that Shift-Cmd-G opens in every dialog of macOS. Every step waits for what it
// should lead to, and none for a time.

enum { DONE, CLOSED, FORBIDDEN, NOT_IN_FRONT, FRONT_LOST, NO_SHEET, NOT_THERE, REFUSED, STILL_OPEN, KEY_HELD, NO_ANSWER };
enum { KEY_G = 5, KEY_RETURN = 36, KEY_COMMAND = 55, KEY_SHIFT = 56 };

static BOOL wait_for(double seconds, BOOL (^is)(void)) {
    double end = CFAbsoluteTimeGetCurrent() + seconds;
    while (!is()) {
        if (CFAbsoluteTimeGetCurrent() > end) return NO;
        usleep(15000);
    }
    return YES;
}

// Return and Escape work in AB+ and in the dialog. One that is still held down would repeat there, and could save a file or close the dialog.
static BOOL keys_are_up(void) {
    static const CGKeyCode keys[] = {KEY_RETURN, 76, 53, 54, 55, 56, 58, 59, 60, 61, 62};
    return wait_for(3, ^BOOL {
        for (size_t i = 0; i < sizeof keys / sizeof *keys; i++) if (CGEventSourceKeyState(kCGEventSourceStateHIDSystemState, keys[i])) return NO;
        return YES;
    });
}

static BOOL is_in_front(ABDialog *d) {
    return app_in_front() == d.pid && is_on(app_of(d.pid), @"AXFrontmost");
}

static BOOL has_closed(ABDialog *d) {
    return !dialog_numbered(d.number) || !runs(d.pid) || is_gone(d.element);
}

// Why a step has failed, or `why` when the dialog is there and its app answers.
static int reason(ABDialog *d, int why) {
    if (has_closed(d)) return CLOSED;
    // It can be busy for a moment, as while a sheet closes.
    return wait_for(1.5, ^BOOL { return text(d.element, @"AXRole").length > 0; }) ? why : NO_ANSWER;
}

static BOOL has_keyboard(ABDialog *d) {
    return is_in_front(d) && [ask(app_of(d.pid), @"AXFocusedWindow") isEqual:d.element];
}

static BOOL bring_to_front(ABDialog *d) {
    id app = app_of(d.pid);
    AXUIElementSetAttributeValue((__bridge AXUIElementRef)app, kAXFrontmostAttribute, kCFBooleanTrue);
    AXUIElementPerformAction((__bridge AXUIElementRef)d.element, kAXRaiseAction);
    return wait_for(2, ^BOOL { return has_keyboard(d); });
}

static void post_key(CGKeyCode key, BOOL down, CGEventFlags flags) {
    CGEventRef event = CGEventCreateKeyboardEvent(NULL, key, down);
    CGEventSetFlags(event, flags);
    CGEventPost(kCGHIDEventTap, event);
    CFRelease(event);
    usleep(5000);
}

// Keys go to whatever is in front, so this looks right before whether it is `window` of the dialog's app.
static BOOL press_key(ABDialog *d, id window, CGKeyCode key, CGEventFlags flags) {
    if (!is_in_front(d) || ![ask(app_of(d.pid), @"AXFocusedWindow") isEqual:window]) return NO;
    post_key(key, YES, flags);
    post_key(key, NO, flags);
    // Without this macOS goes on as if they were held down.
    if (flags & kCGEventFlagMaskShift) post_key(KEY_SHIFT, NO, flags & ~kCGEventFlagMaskShift);
    if (flags & kCGEventFlagMaskCommand) post_key(KEY_COMMAND, NO, 0);
    return YES;
}

static id sheet_of(ABDialog *d) {
    return find(d.element, 1, @"GoToWindow");
}

static void close_sheet(ABDialog *d) {
    id button = find(sheet_of(d), 1, @"CloseButton");
    if (button) AXUIElementPerformAction((__bridge AXUIElementRef)button, kAXPressAction);
}

static BOOL same(NSString *a, NSString *b) {
    return [a.precomposedStringWithCanonicalMapping isEqualToString:b.precomposedStringWithCanonicalMapping];
}

static BOOL is_same_path(NSString *a, NSString *b) {
    return same(a, b) || (a.length && same(a.stringByResolvingSymlinksInPath, b.stringByResolvingSymlinksInPath));
}

// The list in the sheet has the path that Return goes to. Right after typing that is still an old one.
static BOOL leads_to(id part, int deep, NSString *path) {
    for (id p in parts(part)) {
        NSString *role = text(p, @"AXRole");
        if ([role isEqualToString:@"AXColumn"] || ([role isEqualToString:@"AXRow"] && !is_on(p, @"AXSelected"))) continue;
        if ([role isEqualToString:@"AXList"]) {
            if (is_same_path(name_of(p), path)) return YES;
        } else if (deep > 1 && leads_to(p, deep - 1, path)) return YES;
    }
    return NO;
}

static id identity(NSURL *file) {
    id out = nil;
    [file getResourceValue:&out forKey:NSURLFileResourceIdentifierKey error:NULL];
    return out;
}

// Whether a row or an icon of the dialog stands for a file. Most have its address. A name can lack the ending.
static BOOL stands_for(id part, int deep, NSURL *file) {
    id url = ask(part, @"AXURL"), one = [url isKindOfClass:NSURL.class] ? identity(url) : nil, other = one ? identity(file) : nil;
    if (one && other) return [one isEqual:other];
    NSString *value = text(part, @"AXValue"), *name = file.lastPathComponent;
    if (value.length && (same(value, name) || same(value, name.stringByDeletingPathExtension))) return YES;
    if (deep > 0) for (id p in parts(part)) if (stands_for(p, deep - 1, file)) return YES;
    return NO;
}

static id first_with(id element, int deep, NSArray<NSString *> *roles) {
    for (id part in parts(element)) {
        if ([roles containsObject:text(part, @"AXRole")]) return part;
        id found = deep > 1 ? first_with(part, deep - 1, roles) : nil;
        if (found) return found;
    }
    return nil;
}

// Whether the dialog has a file selected: as columns, as a list or as icons.
static BOOL has_selected(ABDialog *d, NSURL *file) {
    // The files are in a part inside the one that also has the side bar.
    id both = first_with(d.element, 1, @[@"AXSplitGroup"]), files = first_with(both, 1, @[@"AXSplitGroup"]);
    id view = first_with(files, 3, @[@"AXBrowser", @"AXOutline", @"AXTable", @"AXList", @"AXGrid"]);
    if (!view) return NO;
    NSArray *lists = @[view];
    if ([text(view, @"AXRole") isEqualToString:@"AXBrowser"]) {
        NSMutableArray *last = [NSMutableArray new];
        for (id column in [ask(view, @"AXColumns") reverseObjectEnumerator]) {
            id list = first_with(column, 2, @[@"AXList", @"AXTable"]);
            if (list) [last addObject:list];
            if (last.count == 3) break;
        }
        lists = last;
    }
    for (id list in lists) {
        NSArray *selected = ask(list, @"AXSelectedRows") ?: ask(list, @"AXSelectedChildren");
        if (!selected.count) continue;
        for (id one in selected) if (stands_for(one, 3, file)) return YES;
        return NO;
    }
    return NO;
}

static NSString *where(ABDialog *d) {
    return text(find(d.element, 3, @"where popup"), @"AXValue");
}

static BOOL is_ready(ABDialog *d) {
    return is_on(find(d.element, 3, @"OKButton"), @"AXEnabled");
}

// Opens the sheet, types the path and goes there. The dialog has the keyboard.
static int go_to(ABDialog *d, NSString *path) {
    // A dialog that saves takes the last name for that of the new file, unless a slash follows.
    NSString *typed = d.saves ? [path stringByAppendingString:@"/"] : path;
    __block id sheet = sheet_of(d);
    for (int i = 0; i < 2 && !sheet; i++) {
        if (!press_key(d, d.element, KEY_G, kCGEventFlagMaskCommand | kCGEventFlagMaskShift)) return reason(d, FRONT_LOST);
        wait_for(1.5, ^BOOL { return (sheet = sheet_of(d)) != nil; });
    }
    if (!sheet) return reason(d, NO_SHEET);
    id field = find(sheet, 2, @"PathTextField");
    if (!field) return reason(d, NO_SHEET);
    int why = NOT_THERE;
    for (int i = 0; i < 3; i++) {
        AXUIElementSetAttributeValue((__bridge AXUIElementRef)field, kAXValueAttribute, (__bridge CFStringRef)typed);
        BOOL found = wait_for(1.5, ^BOOL { return same(text(field, @"AXValue"), typed) && leads_to(sheet, 5, path); });
        if (!found) continue;
        if (!press_key(d, sheet, KEY_RETURN, 0)) {
            why = FRONT_LOST;
            break;
        }
        if (wait_for(1.5, ^BOOL { return sheet_of(d) == nil; })) return reason(d, DONE);
    }
    close_sheet(d);
    return reason(d, why);
}

static int give(ABDialog *d, NSString *path, BOOL folder) {
    // What the button says from here on is about the path.
    d.told = YES;
    if (!AXIsProcessTrusted()) return FORBIDDEN;
    if (has_closed(d)) return CLOSED;
    if (!keys_are_up()) return reason(d, KEY_HELD);
    if (!bring_to_front(d)) return reason(d, NOT_IN_FRONT);
    NSURL *file = [NSURL fileURLWithPath:path isDirectory:folder];
    // What the dialog shows before. Its button can be on for that, and then says nothing about the new path.
    NSString *place = where(d), *typed = text(find(d.element, 3, @"saveAsNameTextField"), @"AXValue");
    BOOL was_ready = is_ready(d), was_selected = !folder && was_ready && has_selected(d, file);
    int why = go_to(d, path);
    if (why != DONE) return why;
    if (d.saves) {
        // The person gives the name and presses the button, so that nothing is written over.
        id name = find(d.element, 3, @"saveAsNameTextField");
        if (name && typed.length && !same(text(name, @"AXValue"), typed)) {
            AXUIElementSetAttributeValue((__bridge AXUIElementRef)name, kAXValueAttribute, (__bridge CFStringRef)typed);
        }
        return DONE;
    }
    NSString *aim = folder ? path.lastPathComponent : path.stringByDeletingLastPathComponent.lastPathComponent;
    double start = CFAbsoluteTimeGetCurrent();
    BOOL ready = wait_for(2.5, ^BOOL {
        if (has_closed(d)) return YES;
        if (!is_ready(d)) return NO;
        NSString *now = where(d);
        BOOL moved = !same(now, place) || (same(now, aim) && !same(place, aim)) || CFAbsoluteTimeGetCurrent() - start > 1.2;
        if (folder) return moved;
        return (!was_ready || has_selected(d, file)) && (!was_selected || moved);
    });
    if (has_closed(d)) return CLOSED;
    if (!ready) return reason(d, is_ready(d) ? STILL_OPEN : REFUSED);
    id button = find(d.element, 3, @"OKButton");
    AXUIElementPerformAction((__bridge AXUIElementRef)button, kAXPressAction);
    return wait_for(4, ^BOOL { return has_closed(d); }) ? DONE : STILL_OPEN;
}

// Blocks for a second or two, so not for the main thread. Takes a dialog to a path. One for opening gets its button pressed, too.
int ab_dialog_give(uint64_t number, const char *path, bool folder) {
    @autoreleasepool {
        ABDialog *d = dialog_numbered(number);
        if (!d) return CLOSED;
        int why;
        // Two would take the front from each other.
        @synchronized(ABDialog.class) { why = give(d, @(path), folder); }
        if (why == DONE || why == CLOSED) d.left = YES;
        return why;
    }
}

// Brings this app to the front. macOS doesn't let one that isn't there do that by itself, but it does with the permission. Blocks until the
// main thread has answered, so it can't run there.
void ab_come_to_front(void) {
    @autoreleasepool {
        AXUIElementSetAttributeValue((__bridge AXUIElementRef)app_of(getpid()), kAXFrontmostAttribute, kCFBooleanTrue);
    }
}

// Brings a dialog to the front for the person, without a key. Blocks, too.
void ab_dialog_leave(uint64_t number) {
    @autoreleasepool {
        ABDialog *d = dialog_numbered(number);
        if (!d) return;
        d.left = YES;
        if (keys_are_up()) bring_to_front(d);
    }
}
