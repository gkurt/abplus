// A web view for pages from files, which are not to be trusted: they get no data store that lasts, no access
// outside their folder, no downloads, no windows of their own, no camera and no microphone. Scripts and content from
// other sites load only when asked for. Everything here runs on the main thread.
#import <AppKit/AppKit.h>
#import <Network/Network.h>
#import <PDFKit/PDFKit.h>
#import <WebKit/WebKit.h>

/// A file inside a mail or a web archive. `url` is where the page looks for it, in our own scheme.
typedef struct {
    const char *url, *mime;
    const uint8_t *bytes;
    size_t length;
} Part;

typedef struct {
    double zoom;
    bool loading, can_go_back;
    /// 0 before a search has ended, 1 when it found something, 2 when it did not.
    int found;
    char title[512], error[512];
    /// What the helper of `web_help` last told: the slide in view, the match in view and how many there are.
    int told[3];
} WebState;

typedef void (*Wake)(void *);

static NSString *const SCHEME = @"abplus-part";

/// The rules for what a page may load: what is in its folder or its archive, and other sites only with `remote`.
/// WebKit's own limit to a folder does not hold for pictures.
static NSString *rules(NSURL *folder, BOOL remote) {
    NSMutableArray *all = [NSMutableArray new];
    void (^add)(NSString *, NSString *) = ^(NSString *filter, NSString *action) {
        [all addObject:@{ @"trigger" : @{ @"url-filter" : filter, @"url-filter-is-case-sensitive" : @YES }, @"action" : @{ @"type" : action } }];
    };
    add(remote ? @"^file:" : @".*", @"block");
    for (NSString *scheme in @[ @"data", @"blob", @"about", SCHEME ]) add([NSString stringWithFormat:@"^%@:", scheme], @"ignore-previous-rules");
    if (folder) {
        NSString *inside = [NSRegularExpression escapedPatternForString:folder.absoluteString];
        add([@"^" stringByAppendingString:[inside stringByReplacingOccurrencesOfString:@"\\/" withString:@"/"]], @"ignore-previous-rules");
        // An encoded slash could lead back out of the folder.
        add(@"^file:.*%2[fF]", @"block");
    }
    return [[NSString alloc] initWithData:[NSJSONSerialization dataWithJSONObject:all options:0 error:nil] encoding:NSUTF8StringEncoding];
}

/// A proxy that nobody answers, for all that the rules let through: WebKit connects to the site of a link before it asks
/// whether the page may go there.
static NSArray<nw_proxy_config_t> *nowhere(void) {
    nw_proxy_config_t dead = nw_proxy_config_create_socksv5(nw_endpoint_create_host("127.0.0.1", "1"));
    nw_proxy_config_set_failover_allowed(dead, false);
    return @[ dead ];
}

/// Neither covers these ways out, which only a script can take.
static NSString *const NO_PEERS = @"for (const n of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'WebTransport'])"
    " Object.defineProperty(window, n, { value: undefined, writable: false, configurable: false });";

/// For a video that is opened by itself: WebKit's page for it plays at once, and is as small as the one for sound. A frame
/// has a page of its own, which doesn't.
static NSString *const FILM = @"if (/^(video|audio)/.test(document.contentType)) new MutationObserver((_, o) => {"
    " const old = document.querySelector('video'); if (!old) return; o.disconnect(); old.autoplay = false; old.pause();"
    " const page = document.createElement('iframe'), v = document.createElement('video');"
    " v.controls = true; v.preload = 'auto'; v.src = location.href;"
    " page.style = v.style = 'position: fixed; inset: 0; width: 100%; height: 100%; border: 0; background: black';"
    " old.replaceWith(page); page.contentDocument.body.append(v);"
    "}).observe(document, { childList: true, subtree: true });";

/// The address without the place in the page.
static NSString *whole(NSURL *url) {
    return [url.absoluteString componentsSeparatedByString:@"#"].firstObject ?: @"";
}

/// What a part is known by: an address can be written in more ways than one.
static NSString *known(NSString *address) {
    return (address.stringByRemovingPercentEncoding ?: address).precomposedStringWithCanonicalMapping;
}

@interface AbWebView : WKWebView
/// When the person last clicked or typed in the page.
@property NSTimeInterval touched;
@property(copy) void (^command)(unichar);
@end

@implementation AbWebView
// Files dragged from Finder are for the panels under this view.
- (void)registerForDraggedTypes:(NSArray *)types {
}

- (void)touch {
    self.touched = NSProcessInfo.processInfo.systemUptime;
}

- (void)mouseDown:(NSEvent *)event {
    [self touch];
    [super mouseDown:event];
}

- (void)mouseUp:(NSEvent *)event {
    [self touch];
    [super mouseUp:event];
}

- (void)otherMouseUp:(NSEvent *)event {
    [self touch];
    [super otherMouseUp:event];
}

- (void)keyDown:(NSEvent *)event {
    [self touch];
    [super keyDown:event];
}

- (void)willOpenMenu:(NSMenu *)menu withEvent:(NSEvent *)event {
    [super willOpenMenu:menu withEvent:event];
    // There is nowhere for these to go.
    for (NSMenuItem *item in menu.itemArray.copy) {
        NSString *what = item.identifier ?: @"";
        if ([what containsString:@"Download"] || [what containsString:@"InNewWindow"]) [menu removeItem:item];
    }
}

- (void)didCloseMenu:(NSMenu *)menu withEvent:(NSEvent *)event {
    [self touch];
    [super didCloseMenu:menu withEvent:event];
}

- (BOOL)performKeyEquivalent:(NSEvent *)event {
    NSEventModifierFlags held = event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagOption | NSEventModifierFlagControl);
    unichar key = event.charactersIgnoringModifiers.length ? [event.charactersIgnoringModifiers.lowercaseString characterAtIndex:0] : 0;
    if (held == NSEventModifierFlagCommand && (key == 'f' || key == 'g')) {
        // The filter field belongs to the window.
        NSView *window = self.window.contentView;
        [self.window makeFirstResponder:window];
        [window keyDown:event];
        return YES;
    }
    if (held == NSEventModifierFlagCommand && key < 128 && key && strchr("=+-0r", key)) {
        self.command(key);
        return YES;
    }
    return [super performKeyEquivalent:event];
}
@end

@interface AbWeb : NSObject <WKNavigationDelegate, WKUIDelegate, WKURLSchemeHandler, WKScriptMessageHandler>
@end

@implementation AbWeb {
@public
    AbWebView *view;
    NSURL *file, *folder, *start;
    NSDictionary<NSString *, NSArray *> *parts;
    BOOL scripts, remote, loading;
    int found, search, load;
    NSString *error, *helper;
    BOOL helper_zooms;
    double zoom;
    int told[3];
    Wake wake;
    void *context;
}

- (void)changed {
    if (wake) wake(context);
}

- (void)zoom:(double)to {
    zoom = MAX(0.3, MIN(5, to));
    if (helper_zooms) [self run:[NSString stringWithFormat:@"ab.zoom(%f)", zoom]];
    else view.pageZoom = zoom;
    [self changed];
}

/// Runs our own script, in a world that the page's scripts can't reach.
- (void)run:(NSString *)script {
    [view evaluateJavaScript:script inFrame:nil inContentWorld:WKContentWorld.defaultClientWorld completionHandler:nil];
}

- (void)userContentController:(WKUserContentController *)content didReceiveScriptMessage:(WKScriptMessage *)message {
    NSArray *all = message.body;
    if (![all isKindOfClass:NSArray.class] || all.count != 3) return;
    for (int i = 0; i < 3; i++) told[i] = [all[i] isKindOfClass:NSNumber.class] ? [all[i] intValue] : 0;
    [self changed];
}

- (void)command:(unichar)key {
    switch (key) {
        case '=': case '+': [self zoom:zoom * 1.1]; break;
        case '-': [self zoom:zoom / 1.1]; break;
        case '0': [self zoom:1]; break;
        case 'r': [self load]; break;
    }
}

- (void)load {
    loading = YES;
    error = nil;
    [self changed];
    int turn = ++load;
    WKContentRuleListStore *store = WKContentRuleListStore.defaultStore;
    NSString *name = NSUUID.UUID.UUIDString;
    __weak AbWeb *weak = self;
    [store compileContentRuleListForIdentifier:name encodedContentRuleList:rules(folder, remote) completionHandler:^(WKContentRuleList *list, NSError *why) {
        // The list stays in memory. This is only its copy on disk.
        [store removeContentRuleListForIdentifier:name completionHandler:^(NSError *e) {}];
        AbWeb *web = weak;
        if (!web || !web->view || turn != web->load) return;
        if (list) return [web loadWith:list];
        // Without the rules the page could reach the network, so it is not shown.
        [web failed:[NSString stringWithFormat:@"The page isn't shown, because its access to other files and sites can't be limited: %@", why.localizedDescription]];
    }];
}

- (void)loadWith:(WKContentRuleList *)list {
    WKUserContentController *content = view.configuration.userContentController;
    [content removeAllContentRuleLists];
    [content removeAllUserScripts];
    [content addContentRuleList:list];
    view.configuration.websiteDataStore.proxyConfigurations = remote ? @[] : nowhere();
    [content addUserScript:[[WKUserScript alloc] initWithSource:FILM injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:YES
                                                 inContentWorld:WKContentWorld.defaultClientWorld]];
    if (!remote) [content addUserScript:[[WKUserScript alloc] initWithSource:NO_PEERS injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:NO]];
    if (helper) {
        [content addUserScript:[[WKUserScript alloc] initWithSource:helper injectionTime:WKUserScriptInjectionTimeAtDocumentEnd forMainFrameOnly:YES
                                                     inContentWorld:WKContentWorld.defaultClientWorld]];
    }
    if (file) [view loadFileURL:file allowingReadAccessToURL:folder];
    else [view loadRequest:[NSURLRequest requestWithURL:start]];
}

- (void)failed:(NSString *)why {
    loading = NO;
    error = why;
    [self changed];
}

/// Whether the page may go to `url` by itself. Other addresses are for the browser.
- (BOOL)isOurs:(NSURL *)url {
    NSString *scheme = url.scheme.lowercaseString;
    if ([scheme isEqual:@"about"]) return YES;
    if (!file) return [scheme isEqual:SCHEME];
    NSString *inside = folder.URLByStandardizingPath.path;
    if (![inside hasSuffix:@"/"]) inside = [inside stringByAppendingString:@"/"];
    return url.isFileURL && [url.URLByStandardizingPath.path hasPrefix:inside];
}

/// Opens a link in the browser, but only when the person has just clicked: a page could otherwise send out what it
/// likes in an address.
- (void)openOutside:(NSURL *)url {
    BOOL clicked = NSProcessInfo.processInfo.systemUptime - view.touched < 1;
    if (clicked && [@[ @"http", @"https", @"mailto" ] containsObject:url.scheme.lowercaseString ?: @""]) [NSWorkspace.sharedWorkspace openURL:url];
}

- (void)webView:(WKWebView *)v decidePolicyForNavigationAction:(WKNavigationAction *)action preferences:(WKWebpagePreferences *)preferences
    decisionHandler:(void (^)(WKNavigationActionPolicy, WKWebpagePreferences *))decide {
    preferences.allowsContentJavaScript = scripts;
    NSURL *url = action.request.URL;
    BOOL main = !action.targetFrame || action.targetFrame.isMainFrame;
    BOOL ours = [self isOurs:url];
    if (action.shouldPerformDownload) return decide(WKNavigationActionPolicyCancel, preferences);
    if (!action.targetFrame && ours) {
        // A link that wants a new window gets this one.
        decide(WKNavigationActionPolicyCancel, preferences);
        [view loadRequest:action.request];
        return;
    }
    NSArray *framed = remote ? @[ @"data", @"blob", @"http", @"https" ] : @[ @"data", @"blob" ];
    if (ours && main && !file && !parts[known(whole(url))] && ![url.scheme isEqual:@"about"]) {
        // A link to a page that was not saved with this one.
        ours = NO;
        url = [NSURL URLWithString:[@"https" stringByAppendingString:[url.absoluteString substringFromIndex:SCHEME.length]]];
    }
    if (ours || (!main && [framed containsObject:url.scheme.lowercaseString ?: @""])) return decide(WKNavigationActionPolicyAllow, preferences);
    decide(WKNavigationActionPolicyCancel, preferences);
    if (action.navigationType == WKNavigationTypeLinkActivated) [self openOutside:url];
}

- (void)webView:(WKWebView *)v decidePolicyForNavigationResponse:(WKNavigationResponse *)response decisionHandler:(void (^)(WKNavigationResponsePolicy))decide {
    decide(response.canShowMIMEType ? WKNavigationResponsePolicyAllow : WKNavigationResponsePolicyCancel);
}

- (void)webView:(WKWebView *)v didStartProvisionalNavigation:(WKNavigation *)navigation {
    loading = YES;
    error = nil;
    [self changed];
}

- (void)webView:(WKWebView *)v didFinishNavigation:(WKNavigation *)navigation {
    loading = NO;
    [self changed];
}

- (void)webView:(WKWebView *)v didFailNavigation:(WKNavigation *)navigation withError:(NSError *)why {
    [self stopped:why];
}

- (void)webView:(WKWebView *)v didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)why {
    [self stopped:why];
}

- (void)stopped:(NSError *)why {
    // A link that went to the browser, a load that another one replaced, or a video, which its own player loads.
    BOOL ordinary = why.code == NSURLErrorCancelled || ([why.domain isEqual:@"WebKitErrorDomain"] && (why.code == 102 || why.code == 204));
    [self failed:ordinary ? nil : why.localizedDescription];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)v {
    [self failed:@"The page stopped working. Reload it to try again."];
}

- (WKWebView *)webView:(WKWebView *)v createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
    forNavigationAction:(WKNavigationAction *)action windowFeatures:(WKWindowFeatures *)features {
    return nil;
}

- (void)webView:(WKWebView *)v requestMediaCapturePermissionForOrigin:(WKSecurityOrigin *)origin initiatedByFrame:(WKFrameInfo *)frame
    type:(WKMediaCaptureType)type decisionHandler:(void (^)(WKPermissionDecision))decide {
    decide(WKPermissionDecisionDeny);
}

- (void)webView:(WKWebView *)v startURLSchemeTask:(id<WKURLSchemeTask>)task {
    NSURL *url = task.request.URL;
    NSArray *part = parts[known(whole(url))];
    // Fonts are only taken from another host when it says so.
    NSDictionary *headers = @{ @"Content-Type" : part ? part[0] : @"text/plain", @"Access-Control-Allow-Origin" : @"*" };
    [task didReceiveResponse:[[NSHTTPURLResponse alloc] initWithURL:url statusCode:part ? 200 : 404 HTTPVersion:@"HTTP/1.1" headerFields:headers]];
    [task didReceiveData:part ? part[1] : NSData.data];
    [task didFinish];
}

- (void)webView:(WKWebView *)v stopURLSchemeTask:(id<WKURLSchemeTask>)task {
}
@end

/// Puts a web view into `holder`. It shows `file`, or the first of `parts` when there is no file. `wake` is called when
/// something in `web_state` has changed.
void *web_new(void *holder, const char *file, const Part *parts, size_t count, Wake wake, void *context) {
    @autoreleasepool {
        AbWeb *web = [AbWeb new];
        web->wake = wake;
        web->context = context;
        web->zoom = 1;
        if (file) {
            // WebKit takes the dots out of a path, and the rules have to match what it asks for.
            web->file = [NSURL fileURLWithFileSystemRepresentation:file isDirectory:NO relativeToURL:nil].standardizedURL;
            web->folder = web->file.URLByDeletingLastPathComponent;
        }
        NSMutableDictionary *all = [NSMutableDictionary new];
        for (size_t i = 0; i < count; i++) {
            NSURL *url = [NSURL URLWithString:@(parts[i].url) ?: @""];
            NSString *mime = @(parts[i].mime);
            if (!url || !mime) continue;
            if (!web->start) web->start = url;
            all[known(url.absoluteString)] = @[ mime, [NSData dataWithBytes:parts[i].bytes length:parts[i].length] ];
        }
        web->parts = all;
        WKWebViewConfiguration *setup = [WKWebViewConfiguration new];
        setup.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
        setup.allowsAirPlayForMediaPlayback = NO;
        setup.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeAll;
        setup.preferences.javaScriptCanOpenWindowsAutomatically = NO;
        setup.preferences.elementFullscreenEnabled = NO;
        setup.defaultWebpagePreferences.allowsContentJavaScript = NO;
        [setup setURLSchemeHandler:web forURLScheme:SCHEME];
        NSView *in = (__bridge NSView *)holder;
        AbWebView *view = [[AbWebView alloc] initWithFrame:in ? in.bounds : NSMakeRect(0, 0, 800, 600) configuration:setup];
        view.navigationDelegate = web;
        view.UIDelegate = web;
        view.allowsLinkPreview = NO;
        view.allowsMagnification = YES;
        __weak AbWeb *weak = web;
        view.command = ^(unichar key) {
            [weak command:key];
        };
        web->view = view;
        [in addSubview:view];
        return (__bridge_retained void *)web;
    }
}

/// Gives the page a script of our own, which runs even with the page's scripts off. It can post `told` to the handler `ab`.
/// With `zooms` it does the zooming too, in `ab.zoom`. Call it before the first `web_load`.
void web_help(void *web, const char *script, bool zooms) {
    AbWeb *w = (__bridge AbWeb *)web;
    w->helper = @(script);
    w->helper_zooms = zooms;
    [w->view.configuration.userContentController addScriptMessageHandler:w contentWorld:WKContentWorld.defaultClientWorld name:@"ab"];
}

void web_run(void *web, const char *script) {
    [(__bridge AbWeb *)web run:@(script)];
}

void web_load(void *web, bool scripts, bool remote) {
    AbWeb *w = (__bridge AbWeb *)web;
    w->scripts = scripts;
    w->remote = remote;
    [w load];
}

/// The keys of the page: `+`, `-` and `0` zoom, `r` reloads.
void web_command(void *web, char key) {
    [(__bridge AbWeb *)web command:(unichar)key];
}

void web_back(void *web) {
    [((__bridge AbWeb *)web)->view goBack];
}

/// Selects the next `text` in the page. An empty one selects nothing.
void web_find(void *web, const char *text, bool backwards) {
    AbWeb *w = (__bridge AbWeb *)web;
    NSString *what = @(text);
    int search = ++w->search;
    w->found = 0;
    if (!what.length) {
        [w->view evaluateJavaScript:@"getSelection().removeAllRanges()" inFrame:nil inContentWorld:WKContentWorld.defaultClientWorld completionHandler:nil];
        return;
    }
    WKFindConfiguration *how = [WKFindConfiguration new];
    how.backwards = backwards;
    [w->view findString:what withConfiguration:how completionHandler:^(WKFindResult *result) {
        if (search != w->search) return;
        w->found = result.matchFound ? 1 : 2;
        [w changed];
    }];
}

/// Lets what is behind the page through where it paints nothing. There is no public name for this on macOS.
void web_clear(void *web) {
    WKWebView *view = ((__bridge AbWeb *)web)->view;
    if ([view respondsToSelector:NSSelectorFromString(@"_setDrawsBackground:")]) [view setValue:@NO forKey:@"drawsBackground"];
}

void web_shown(void *web, bool on) {
    AbWeb *w = (__bridge AbWeb *)web;
    w->view.hidden = !on;
    [w->view setAllMediaPlaybackSuspended:!on completionHandler:nil];
}

void web_state(void *web, WebState *out) {
    AbWeb *w = (__bridge AbWeb *)web;
    out->zoom = w->zoom;
    out->loading = w->loading;
    out->can_go_back = w->view.canGoBack;
    out->found = w->found;
    strlcpy(out->title, w->view.title.UTF8String ?: "", sizeof out->title);
    strlcpy(out->error, w->error.UTF8String ?: "", sizeof out->error);
    memcpy(out->told, w->told, sizeof out->told);
}

/// `context` is not used again after this.
void web_close(void *web) {
    @autoreleasepool {
        AbWeb *w = (__bridge_transfer AbWeb *)web;
        w->wake = NULL;
        [w->view stopLoading];
        [w->view.configuration.userContentController removeAllScriptMessageHandlers];
        w->view.navigationDelegate = nil;
        w->view.UIDelegate = nil;
        [w->view removeFromSuperview];
        w->view = nil;
    }
}

/// Hands every resource of a Safari web archive to `each`, the page itself first. Works on any thread.
static void walk(NSDictionary *archive, void (*each)(void *, const char *, const char *, const char *, const uint8_t *, size_t), void *to, int depth) {
    if (![archive isKindOfClass:NSDictionary.class] || depth > 16) return;
    NSMutableArray *all = [NSMutableArray new];
    if (archive[@"WebMainResource"]) [all addObject:archive[@"WebMainResource"]];
    NSArray *more = archive[@"WebSubresources"], *frames = archive[@"WebSubframeArchives"];
    if ([more isKindOfClass:NSArray.class]) [all addObjectsFromArray:more];
    for (NSDictionary *r in all) {
        if (![r isKindOfClass:NSDictionary.class]) continue;
        NSString *url = r[@"WebResourceURL"], *mime = r[@"WebResourceMIMEType"], *charset = r[@"WebResourceTextEncodingName"];
        NSData *data = r[@"WebResourceData"];
        if (![url isKindOfClass:NSString.class] || ![mime isKindOfClass:NSString.class] || ![data isKindOfClass:NSData.class]) continue;
        if (![charset isKindOfClass:NSString.class]) charset = @"";
        each(to, url.UTF8String, mime.UTF8String, charset.UTF8String, data.bytes, data.length);
    }
    if ([frames isKindOfClass:NSArray.class])
        for (NSDictionary *f in frames) walk(f, each, to, depth + 1);
}

void web_archive(const uint8_t *bytes, size_t length, void (*each)(void *, const char *, const char *, const char *, const uint8_t *, size_t), void *to) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
        walk([NSPropertyListSerialization propertyListWithData:data options:0 format:nil error:nil], each, to, 0);
    }
}

// Printing, in a process of its own: it needs the main thread for itself.

@interface AbPrinted : NSObject {
@public
    BOOL over, good;
}
@end

@implementation AbPrinted
- (void)printed:(NSPrintOperation *)operation good:(BOOL)yes context:(void *)context {
    over = YES;
    good = yes;
}
@end

/// Runs what is due until `over` says that it is enough, or for too long.
static BOOL until(NSTimeInterval seconds, BOOL (^over)(void)) {
    NSDate *end = [NSDate dateWithTimeIntervalSinceNow:seconds];
    while (!over() && end.timeIntervalSinceNow > 0) {
        @autoreleasepool { [NSRunLoop.mainRunLoop runMode:NSDefaultRunLoopMode beforeDate:[NSDate dateWithTimeIntervalSinceNow:0.02]]; }
    }
    return over();
}

/// Writes a page as a PDF on paper of `width` and `height` points, with `edges` at the top, right, bottom and left. With
/// `slides`, each element of the class `slide` is a page. No width is the paper of this Mac, and -1 the same on its side. A document of Office says its own paper. Returns nothing, or why
/// not, which the caller frees.
char *web_print(const char *file, const Part *parts, size_t count, const char *css, double width, double height, const double *edges, bool slides, const char *out) {
    @autoreleasepool {
        [NSApplication.sharedApplication setActivationPolicy:NSApplicationActivationPolicyProhibited];
        if (!width) {
            // The paper that people use here.
            NSSize paper = NSPrintInfo.sharedPrintInfo.paperSize;
            width = MIN(paper.width, paper.height), height = MAX(paper.width, paper.height);
        } else if (width < 0) {
            NSSize paper = NSPrintInfo.sharedPrintInfo.paperSize;
            width = MAX(paper.width, paper.height), height = MIN(paper.width, paper.height);
        }
        AbWeb *web = (__bridge_transfer AbWeb *)web_new(NULL, file, parts, count, NULL, NULL);
        WKWebView *view = web->view;
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, width, height) styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
        window.releasedWhenClosed = NO;
        view.frame = NSMakeRect(0, 0, width, height);
        [window.contentView addSubview:view];
        [web load];
        if (!until(90, ^{ return (BOOL)!web->loading; })) return strdup("The page took too long to lay out");
        if (web->error) return strdup(web->error.UTF8String);
        __block NSDictionary *said = nil;
        __block BOOL asked = NO;
        NSString *script = @"const s = new CSSStyleSheet(); s.replaceSync(css); document.adoptedStyleSheets = [...document.adoptedStyleSheets, s];"
            " for (const i of document.images) i.loading = 'eager';"
            " await Promise.all([document.fonts.ready, ...[...document.images].map((i) => i.decode().catch(() => {}))]);"
            " const sheet = document.querySelector('.sheet'), root = getComputedStyle(document.documentElement), out = { slides: document.querySelectorAll('main .slide').length };"
            " if (sheet && !sheet.classList.contains('old')) { const c = getComputedStyle(sheet); out.w = parseFloat(root.getPropertyValue('--w')); out.h = parseFloat(root.getPropertyValue('--h'));"
            " out.edges = [c.paddingTop, c.paddingRight, c.paddingBottom, c.paddingLeft].map((v) => parseFloat(v) * 0.75); }"
            " if (sheet) for (const e of document.querySelectorAll('.sheet')) e.style.cssText += ';padding:0!important;margin:0!important;width:auto!important;max-width:none!important;min-height:0!important;box-shadow:none!important';"
            " return out;";
        [view callAsyncJavaScript:script arguments:@{ @"css" : @(css) } inFrame:nil inContentWorld:WKContentWorld.defaultClientWorld completionHandler:^(id result, NSError *why) {
            said = [result isKindOfClass:NSDictionary.class] ? result : nil;
            asked = YES;
        }];
        until(60, ^{ return asked; });
        NSURL *to = [NSURL fileURLWithFileSystemRepresentation:out isDirectory:NO relativeToURL:nil];
        if (slides) {
            NSInteger all = [said[@"slides"] integerValue];
            PDFDocument *pdf = [PDFDocument new];
            view.frame = NSMakeRect(0, 0, width, height * MAX(all, 1));
            [window setContentSize:view.frame.size];
            for (NSInteger i = 0; i < all; i++) {
                @autoreleasepool {
                    WKPDFConfiguration *one = [WKPDFConfiguration new];
                    one.rect = CGRectMake(0, height * i, width, height);
                    __block NSData *data = nil;
                    __block BOOL over = NO;
                    [view createPDFWithConfiguration:one completionHandler:^(NSData *d, NSError *why) {
                        data = d;
                        over = YES;
                    }];
                    until(60, ^{ return over; });
                    PDFPage *page = data ? [[[PDFDocument alloc] initWithData:data] pageAtIndex:0] : nil;
                    if (!page) return strdup("macOS can't draw one of the slides");
                    [pdf insertPage:page atIndex:pdf.pageCount];
                }
            }
            return all && [pdf writeToURL:to] ? NULL : strdup("There are no slides to write");
        }
        NSPrintInfo *info = [[NSPrintInfo alloc] initWithDictionary:@{ NSPrintJobDisposition : NSPrintSaveJob, NSPrintJobSavingURL : to, NSPrintHeaderAndFooter : @NO }];
        double w = [said[@"w"] doubleValue], h = [said[@"h"] doubleValue];
        NSArray *own = said[@"edges"];
        bool has = w > 100 && h > 100 && w < 5000 && h < 5000 && own.count == 4;
        info.paperSize = has ? NSMakeSize(w, h) : NSMakeSize(width, height);
        // Printers don't matter here, but text at the very edge looks broken.
        double (^edge)(int) = ^(int i) { return has ? MAX(0, MIN([own[(NSUInteger)i] doubleValue], w / 3)) : edges[i]; };
        info.topMargin = edge(0);
        info.rightMargin = edge(1);
        info.bottomMargin = edge(2);
        info.leftMargin = edge(3);
        info.horizontalPagination = NSPrintingPaginationModeFit;
        info.verticalPagination = NSPrintingPaginationModeAutomatic;
        info.horizontallyCentered = info.verticallyCentered = NO;
        NSPrintOperation *operation = [view printOperationWithPrintInfo:info];
        operation.showsPrintPanel = operation.showsProgressPanel = NO;
        operation.view.frame = NSMakeRect(0, 0, info.paperSize.width, info.paperSize.height);
        AbPrinted *end = [AbPrinted new];
        [operation runOperationModalForWindow:window delegate:end didRunSelector:@selector(printed:good:context:) contextInfo:NULL];
        until(300, ^{ return end->over; });
        return end->good ? NULL : strdup("macOS can't print this page");
    }
}
