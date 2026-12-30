// The editor of pictures: a web view for the page in `src/draw`, and ImageIO, which reads and writes the pixels of the file.
#import <AppKit/AppKit.h>
#import <ImageIO/ImageIO.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <WebKit/WebKit.h>

// The page. It is our own, so its scripts run. The file reaches it only as a picture, and WebKit reads that in its own
// process. The page can load nothing but the parts below.

typedef struct {
    const char *path, *mime;
    const uint8_t *bytes;
    size_t length;
    /// The bytes are there for as long as the app runs.
    bool stays;
} Part;

/// Hears what the page sends, and says whether it was understood.
typedef bool (*Told)(void *context, const char *what, const uint8_t *body, size_t length);

static NSString *const SCHEME = @"abplus-edit";
static NSString *const HOME = @"abplus-edit://picture/";
static NSString *const POLICY = @"default-src 'none'; script-src abplus-edit: 'wasm-unsafe-eval'; style-src abplus-edit: 'unsafe-inline'; "
    "img-src abplus-edit: blob: data:; font-src abplus-edit:; connect-src abplus-edit: data:; form-action 'none'; base-uri 'none'";

@interface AbDrawView : WKWebView <NSUserInterfaceValidations>
/// Takes the keyboard once it is in a window.
@property(nonatomic) BOOL waits;
/// The shortcuts of the page, when it has a list of them. All others are for the menus.
@property(nonatomic, copy) NSArray<NSString *> *keys;
@end

@implementation AbDrawView
- (void)takeKeyboard {
    NSResponder *now = self.window.firstResponder;
    self.waits = !self.window;
    if (!now || now == self.window || now == self.window.contentView || [self isDescendantOf:(NSView *)now]) [self.window makeFirstResponder:self];
}

// WebKit takes every shortcut, and one that the page doesn't use, such as Cmd-S, never came to the menus.
- (BOOL)performKeyEquivalent:(NSEvent *)event {
    NSString *key = [event charactersByApplyingModifiers:0].lowercaseString;
    NSEventModifierFlags held = event.modifierFlags;
    BOOL shift = held & NSEventModifierFlagShift, option = held & NSEventModifierFlagOption;
    if (!self.keys || !(held & NSEventModifierFlagCommand) || self.window.firstResponder != self) return [super performKeyEquivalent:event];
    if (key.length != 1 || [key characterAtIndex:0] <= ' ' || [key characterAtIndex:0] > '~') return [super performKeyEquivalent:event];
    NSString *name = [NSString stringWithFormat:@"%@%@%@", shift ? @"shift+" : @"", option ? @"alt+" : @"", key];
    if ([self.keys containsObject:name] || [@"acvxz" containsString:key]) return [super performKeyEquivalent:event];
    return [NSApp.mainMenu performKeyEquivalent:event] || [super performKeyEquivalent:event];
}

- (void)viewDidMoveToWindow {
    [super viewDidMoveToWindow];
    if (self.window && self.waits) [self takeKeyboard];
}

// Files dragged from Finder are for the panels under this view.
- (void)registerForDraggedTypes:(NSArray *)types {
}

// The Edit menu.
- (void)undo:(id)sender {
    [self evaluateJavaScript:@"ab.undo()" completionHandler:nil];
}

- (void)redo:(id)sender {
    [self evaluateJavaScript:@"ab.redo()" completionHandler:nil];
}

- (BOOL)validateUserInterfaceItem:(id<NSValidatedUserInterfaceItem>)item {
    return item.action == @selector(undo:) || item.action == @selector(redo:) || [super validateUserInterfaceItem:item];
}

- (void)willOpenMenu:(NSMenu *)menu withEvent:(NSEvent *)event {
    [super willOpenMenu:menu withEvent:event];
    for (NSMenuItem *item in menu.itemArray.copy) {
        // Loading the page again would lose the edits.
        if ([item.identifier ?: @"" containsString:@"Reload"]) [menu removeItem:item];
    }
}
@end

@interface AbDraw : NSObject <WKNavigationDelegate, WKUIDelegate, WKURLSchemeHandler>
@end

@implementation AbDraw {
@public
    AbDrawView *view;
    NSDictionary<NSString *, NSArray *> *parts;
    Told told;
    void *context;
}

- (void)say:(NSString *)what body:(NSString *)body {
    NSData *bytes = [body dataUsingEncoding:NSUTF8StringEncoding];
    if (told) told(context, what.UTF8String, bytes.bytes, bytes.length);
}

- (void)webView:(WKWebView *)v startURLSchemeTask:(id<WKURLSchemeTask>)task {
    NSURLRequest *request = task.request;
    NSString *path = request.URL.path;
    NSArray *part = parts[path];
    BOOL good = part != nil;
    if ([request.HTTPMethod isEqual:@"POST"] && [path hasPrefix:@"/app/"]) {
        NSData *body = request.HTTPBody ?: NSData.data;
        good = told && told(context, [path substringFromIndex:5].UTF8String, body.bytes, body.length);
    }
    NSDictionary *headers = @{ @"Content-Type" : part ? part[0] : @"text/plain", @"Content-Security-Policy" : POLICY, @"Access-Control-Allow-Origin" : @"*" };
    [task didReceiveResponse:[[NSHTTPURLResponse alloc] initWithURL:request.URL statusCode:good ? 200 : 400 HTTPVersion:@"HTTP/1.1" headerFields:headers]];
    [task didReceiveData:part ? part[1] : NSData.data];
    [task didFinish];
}

- (void)webView:(WKWebView *)v stopURLSchemeTask:(id<WKURLSchemeTask>)task {
}

- (void)webView:(WKWebView *)v decidePolicyForNavigationAction:(WKNavigationAction *)action decisionHandler:(void (^)(WKNavigationActionPolicy))decide {
    BOOL ours = [action.request.URL.absoluteString isEqual:HOME] && !action.shouldPerformDownload;
    decide(ours ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}

- (void)webView:(WKWebView *)v didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)why {
    [self say:@"error" body:why.localizedDescription];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)v {
    [self say:@"error" body:@"The editor has stopped, and the edits that were not saved are lost. The picture may need more memory than there is"];
}

- (WKWebView *)webView:(WKWebView *)v createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
    forNavigationAction:(WKNavigationAction *)action windowFeatures:(WKWindowFeatures *)features {
    return nil;
}

- (void)webView:(WKWebView *)v runOpenPanelWithParameters:(WKOpenPanelParameters *)parameters initiatedByFrame:(WKFrameInfo *)frame
    completionHandler:(void (^)(NSArray<NSURL *> *))done {
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.allowedContentTypes = @[ UTTypeImage ];
    panel.message = @"Choose a picture to place on this one";
    [panel beginSheetModalForWindow:v.window completionHandler:^(NSModalResponse answer) { done(answer == NSModalResponseOK ? panel.URLs : nil); }];
}

- (void)webView:(WKWebView *)v requestMediaCapturePermissionForOrigin:(WKSecurityOrigin *)origin initiatedByFrame:(WKFrameInfo *)frame
    type:(WKMediaCaptureType)type decisionHandler:(void (^)(WKPermissionDecision))decide {
    decide(WKPermissionDecisionDeny);
}
@end

/// Puts the page into `holder`. `told` is only called on the main thread.
void *draw_new(void *holder, const Part *parts, size_t count, Told told, void *context) {
    @autoreleasepool {
        AbDraw *draw = [AbDraw new];
        draw->told = told;
        draw->context = context;
        NSMutableDictionary *all = [NSMutableDictionary new];
        for (size_t i = 0; i < count; i++) {
            NSData *bytes = parts[i].stays ? [NSData dataWithBytesNoCopy:(void *)parts[i].bytes length:parts[i].length freeWhenDone:NO]
                                           : [NSData dataWithBytes:parts[i].bytes length:parts[i].length];
            all[@(parts[i].path)] = @[ @(parts[i].mime), bytes ];
        }
        draw->parts = all;
        WKWebViewConfiguration *setup = [WKWebViewConfiguration new];
        setup.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
        setup.preferences.javaScriptCanOpenWindowsAutomatically = NO;
        [setup setURLSchemeHandler:draw forURLScheme:SCHEME];
        NSView *in = (__bridge NSView *)holder;
        AbDrawView *view = [[AbDrawView alloc] initWithFrame:in ? in.bounds : NSMakeRect(0, 0, 1000, 700) configuration:setup];
        view.navigationDelegate = draw;
        view.UIDelegate = draw;
        view.allowsLinkPreview = NO;
        view.allowsMagnification = NO;
        NSArray *keys = all[@"/keys"];
        if (keys) view.keys = [[[NSString alloc] initWithData:keys[1] encoding:NSUTF8StringEncoding] componentsSeparatedByString:@" "];
        draw->view = view;
        [in addSubview:view];
        [view loadRequest:[NSURLRequest requestWithURL:[NSURL URLWithString:HOME]]];
        return (__bridge_retained void *)draw;
    }
}

void draw_run(void *draw, const char *script) {
    [((__bridge AbDraw *)draw)->view evaluateJavaScript:@(script) completionHandler:nil];
}

void draw_shown(void *draw, bool on) { ((__bridge AbDraw *)draw)->view.hidden = !on; }

/// Gives the page the keyboard, unless something else in the window has it.
void draw_focus(void *draw) {
    [(AbDrawView *)((__bridge AbDraw *)draw)->view takeKeyboard];
}

/// `context` is not used again after this.
void draw_close(void *draw) {
    @autoreleasepool {
        AbDraw *d = (__bridge_transfer AbDraw *)draw;
        d->told = NULL;
        d->view.navigationDelegate = nil;
        d->view.UIDelegate = nil;
        [d->view stopLoading];
        [d->view removeFromSuperview];
        d->view = nil;
    }
}

// The file. All of this is for worker threads.

typedef struct {
    /// The place in `TYPES`, or -1.
    int type;
    uint32_t width, height;
    /// How the picture has to be turned to be upright, from 1 to 8.
    int way;
    /// It has more than one picture.
    bool many;
    /// Its colours can't be kept: CMYK, Lab, HDR and numbers with a point.
    bool odd;
    bool clear;
    /// It has data for HDR screens or about depth beside the picture.
    bool more;
} About;

static NSArray<NSString *> *types(void) {
    return @[ @"public.png", @"public.jpeg", @"public.tiff", @"org.webmproject.webp", @"public.heic", @"com.compuserve.gif", @"com.microsoft.bmp" ];
}

static CGImageSourceRef source(const uint8_t *bytes, size_t length) CF_RETURNS_RETAINED {
    NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
    return CGImageSourceCreateWithData((__bridge CFDataRef)data, (__bridge CFDictionaryRef) @{ (id)kCGImageSourceShouldCache : @NO });
}

/// Reads only what is before the pixels.
bool picture_look(const uint8_t *bytes, size_t length, About *out) {
    @autoreleasepool {
        CGImageSourceRef from = source(bytes, length);
        if (!from) return false;
        size_t count = CGImageSourceGetCount(from);
        NSDictionary *about = count ? CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, 0, NULL)) : nil;
        NSUInteger type = [types() indexOfObject:(__bridge NSString *)CGImageSourceGetType(from) ?: @""];
        NSString *model = about[(id)kCGImagePropertyColorModel];
        out->type = type == NSNotFound ? -1 : (int)type;
        out->width = [about[(id)kCGImagePropertyPixelWidth] unsignedIntValue];
        out->height = [about[(id)kCGImagePropertyPixelHeight] unsignedIntValue];
        out->way = MAX(1, MIN(8, [about[(id)kCGImagePropertyOrientation] intValue]));
        // A photo can have a small copy of itself or another one beside it, which are not edited.
        out->many = count > 1 && type != 1;
        bool known = [model isEqual:(id)kCGImagePropertyColorModelRGB] || [model isEqual:(id)kCGImagePropertyColorModelGray];
        NSString *profile = about[(id)kCGImagePropertyProfileName] ?: @"";
        bool hdr = [profile containsString:@"PQ"] || [profile containsString:@"HLG"];
        out->odd = !known || hdr || [about[(id)kCGImagePropertyIsFloat] boolValue] || [about[(id)kCGImagePropertyDepth] intValue] > 16;
        out->clear = [about[(id)kCGImagePropertyHasAlpha] boolValue];
        out->more = false;
        if (type == 1 || type == 4) {
            for (id kind in @[ (id)kCGImageAuxiliaryDataTypeHDRGainMap, (id)kCGImageAuxiliaryDataTypeISOGainMap, (id)kCGImageAuxiliaryDataTypeDepth, (id)kCGImageAuxiliaryDataTypeDisparity ]) {
                NSDictionary *found = CFBridgingRelease(CGImageSourceCopyAuxiliaryDataInfoAtIndex(from, 0, (__bridge CFStringRef)kind));
                if (found) out->more = true;
            }
        }
        CFRelease(from);
        return out->width && out->height;
    }
}

/// A gray without a profile of its own has the same numbers as the gray in sRGB.
static bool plain_gray(CGColorSpaceRef space) {
    if (CGColorSpaceGetModel(space) != kCGColorSpaceModelMonochrome) return false;
    NSString *name = CFBridgingRelease(CGColorSpaceCopyName(space));
    return !name || [name containsString:@"DeviceGray"] || [name isEqual:(id)kCGColorSpaceGenericGrayGamma2_2];
}

/// Copies pixels that are stored in a plain way, without a change to any of them.
static bool copied(CGImageRef image, bool deep, void *out) {
    CGColorSpaceModel model = CGColorSpaceGetModel(CGImageGetColorSpace(image));
    CGBitmapInfo info = CGImageGetBitmapInfo(image);
    CGImageAlphaInfo alpha = CGImageGetAlphaInfo(image);
    size_t bits = CGImageGetBitsPerComponent(image), step = CGImageGetBitsPerPixel(image) / bits;
    size_t colours = model == kCGColorSpaceModelRGB ? 3 : plain_gray(CGImageGetColorSpace(image)) ? 1 : 0;
    bool first = alpha == kCGImageAlphaFirst || alpha == kCGImageAlphaPremultipliedFirst || alpha == kCGImageAlphaNoneSkipFirst;
    bool none = alpha == kCGImageAlphaNone || alpha == kCGImageAlphaNoneSkipFirst || alpha == kCGImageAlphaNoneSkipLast;
    if (!colours || bits != (deep ? 16 : 8) || CGImageGetBitsPerPixel(image) % bits || (info & kCGBitmapFloatComponents)) return false;
    if (CGImageGetPixelFormatInfo(image) != kCGImagePixelFormatPacked || CGImageGetDecode(image)) return false;
    if (alpha == kCGImageAlphaPremultipliedFirst || alpha == kCGImageAlphaPremultipliedLast) return false;
    if (step != colours + (alpha == kCGImageAlphaNone ? 0 : 1)) return false;
    CGBitmapInfo order = info & kCGBitmapByteOrderMask;
    bool back = order == kCGBitmapByteOrder32Little && !deep, little = order == kCGBitmapByteOrder16Little && deep;
    if (!back && !little && order != kCGBitmapByteOrderDefault && order != (deep ? kCGBitmapByteOrder16Big : kCGBitmapByteOrder32Big)) return false;
    if (back && step != 4) return false;
    CFDataRef data = CGDataProviderCopyData(CGImageGetDataProvider(image));
    size_t w = CGImageGetWidth(image), h = CGImageGetHeight(image), row = CGImageGetBytesPerRow(image), size = deep ? 2 : 1;
    if (!data) return false;
    if ((size_t)CFDataGetLength(data) < row * (h - 1) + w * step * size) {
        CFRelease(data);
        return false;
    }
    const uint8_t *all = CFDataGetBytePtr(data);
    // Where red, green, blue and alpha are in a pixel.
    size_t at[4];
    for (size_t k = 0; k < 3; k++) at[k] = (first ? 1 : 0) + (colours == 3 ? k : 0);
    at[3] = first ? 0 : colours;
    if (back) for (size_t k = 0; k < 4; k++) at[k] = 3 - at[k];
    for (size_t y = 0; y < h; y++) {
        const uint8_t *p = all + y * row;
        for (size_t x = 0; x < w; x++, p += step * size) {
            size_t i = (y * w + x) * 4;
            for (size_t k = 0; k < 4; k++) {
                if (k == 3 && none) {
                    if (deep) ((uint16_t *)out)[i + 3] = 65535;
                    else ((uint8_t *)out)[i + 3] = 255;
                } else if (deep) {
                    const uint8_t *v = p + at[k] * 2;
                    ((uint16_t *)out)[i + k] = (uint16_t)(little ? v[0] | v[1] << 8 : v[0] << 8 | v[1]);
                } else {
                    ((uint8_t *)out)[i + k] = p[at[k]];
                }
            }
        }
    }
    CFRelease(data);
    return true;
}

static CGColorSpaceRef srgb(void) CF_RETURNS_RETAINED { return CGColorSpaceCreateWithName(kCGColorSpaceSRGB); }

/// Draws `image` in the colours of `space`. In 16 bits, so that colours under a faint alpha survive being multiplied by it.
static bool drawn(CGImageRef image, CGColorSpaceRef space, bool deep, void *out) {
    size_t w = CGImageGetWidth(image), h = CGImageGetHeight(image);
    uint16_t *wide = deep ? out : calloc(h, w * 8);
    CGContextRef c = wide ? CGBitmapContextCreate(wide, w, h, 16, w * 8, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder16Host) : NULL;
    if (c) {
        CGContextSetBlendMode(c, kCGBlendModeCopy);
        CGContextDrawImage(c, CGRectMake(0, 0, w, h), image);
        for (size_t i = 0; i < w * h; i++) {
            uint16_t *p = wide + i * 4;
            uint32_t a = p[3];
            if (a && a < 65535) for (int k = 0; k < 3; k++) p[k] = (uint16_t)MIN(65535u, (uint32_t)(((uint64_t)p[k] * 65535 + a / 2) / a));
            if (!deep) for (int k = 0; k < 4; k++) ((uint8_t *)out)[i * 4 + k] = (uint8_t)((p[k] + 128) / 257);
        }
    }
    CGContextRelease(c);
    if (!deep) free(wide);
    return c != NULL;
}

/// The pixels as they are in the file: red, green, blue and alpha, not multiplied, with 8 or 16 bits each. The colours are
/// those of `space`, which the caller gives back to `space_free`, and the bytes are the caller's to free.
void *picture_read(const uint8_t *bytes, size_t length, uint32_t *width, uint32_t *height, bool *deep, void **space) {
    @autoreleasepool {
        CGImageSourceRef from = source(bytes, length);
        CGImageRef image = from ? CGImageSourceCreateImageAtIndex(from, 0, NULL) : NULL;
        if (from) CFRelease(from);
        if (!image) return NULL;
        size_t w = CGImageGetWidth(image), h = CGImageGetHeight(image);
        *deep = CGImageGetBitsPerComponent(image) > 8;
        CGColorSpaceRef own = CGImageGetColorSpace(image), to = NULL;
        if (own && CGColorSpaceGetModel(own) == kCGColorSpaceModelIndexed) own = CGColorSpaceGetBaseColorSpace(own);
        if (own && CGColorSpaceGetModel(own) == kCGColorSpaceModelRGB && CGColorSpaceSupportsOutput(own)) to = CGColorSpaceRetain(own);
        if (!to) to = srgb();
        void *out = calloc(h, w * (*deep ? 8 : 4));
        if (out && !copied(image, *deep, out) && !drawn(image, to, *deep, out)) {
            free(out);
            out = NULL;
        }
        CGImageRelease(image);
        *width = (uint32_t)w;
        *height = (uint32_t)h;
        *space = (void *)to;
        return out;
    }
}

void space_free(void *space) { CGColorSpaceRelease((CGColorSpaceRef)space); }

static CGImageRef image_of(const void *pixels, size_t w, size_t h, bool deep, bool clear, CGColorSpaceRef space) CF_RETURNS_RETAINED {
    size_t row = w * (deep ? 8 : 4);
    CGDataProviderRef data = CGDataProviderCreateWithData(NULL, pixels, row * h, NULL);
    CGBitmapInfo info = (CGBitmapInfo)(clear ? kCGImageAlphaLast : kCGImageAlphaNoneSkipLast) | (deep ? kCGBitmapByteOrder16Host : 0);
    CGImageRef out = CGImageCreate(w, h, deep ? 16 : 8, deep ? 64 : 32, row, space, info, data, NULL, false, kCGRenderingIntentDefault);
    CGDataProviderRelease(data);
    return out;
}

/// Turns 8-bit pixels in sRGB, which is what a page has, into the colours of `space`.
bool picture_match(const uint8_t *pixels, uint32_t w, uint32_t h, void *space, bool deep, void *out) {
    @autoreleasepool {
        CGColorSpaceRef from = srgb();
        CGImageRef image = image_of(pixels, w, h, false, true, from);
        bool good = image && (CFEqual(from, space) && !deep ? (memcpy(out, pixels, (size_t)w * h * 4), true) : drawn(image, (CGColorSpaceRef)space, deep, out));
        CGImageRelease(image);
        CGColorSpaceRelease(from);
        return good;
    }
}

/// The picture with one gray instead of three colours, when it has no others and the file had none.
static CGImageRef grayed(const void *pixels, size_t w, size_t h, bool deep, CGColorSpaceRef gray, void **kept) CF_RETURNS_RETAINED {
    const uint8_t *a = pixels;
    const uint16_t *b = pixels;
    for (size_t i = 0; i < w * h * 4; i += 4) {
        if (deep ? b[i] != b[i + 1] || b[i] != b[i + 2] || b[i + 3] != 65535 : a[i] != a[i + 1] || a[i] != a[i + 2] || a[i + 3] != 255) return NULL;
    }
    size_t row = w * (deep ? 2 : 1);
    *kept = malloc(row * h);
    if (!*kept) return NULL;
    for (size_t i = 0; i < w * h; i++) {
        if (deep) ((uint16_t *)*kept)[i] = b[i * 4];
        else ((uint8_t *)*kept)[i] = a[i * 4];
    }
    CGDataProviderRef data = CGDataProviderCreateWithData(NULL, *kept, row * h, NULL);
    CGImageRef out = CGImageCreate(w, h, deep ? 16 : 8, deep ? 16 : 8, row, gray, deep ? kCGBitmapByteOrder16Host : 0, data, NULL, false, kCGRenderingIntentDefault);
    CGDataProviderRelease(data);
    return out;
}

static uint8_t *given(NSData *data, size_t *size) {
    uint8_t *out = data.length ? malloc(data.length) : NULL;
    if (out) memcpy(out, data.bytes, data.length);
    *size = out ? data.length : 0;
    return out;
}

/// The file `bytes` with these pixels in place of its own. The picture is upright now.
uint8_t *picture_put(const uint8_t *bytes, size_t length, const void *pixels, uint32_t w, uint32_t h, bool deep, bool clear, void *space, double quality, size_t *size) {
    @autoreleasepool {
        CGImageSourceRef from = source(bytes, length);
        if (!from) return NULL;
        NSString *type = (__bridge NSString *)CGImageSourceGetType(from);
        NSDictionary *about = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, 0, NULL));
        CGMutableImageMetadataRef facts = NULL;
        CGImageMetadataRef old = CGImageSourceCopyMetadataAtIndex(from, 0, NULL);
        if (old) facts = CGImageMetadataCreateMutableCopy(old), CFRelease(old);
        if (facts) {
            CGImageMetadataSetValueMatchingImageProperty(facts, kCGImagePropertyTIFFDictionary, kCGImagePropertyTIFFOrientation, (__bridge CFTypeRef) @1);
            CGImageMetadataSetValueMatchingImageProperty(facts, kCGImagePropertyExifDictionary, kCGImagePropertyExifPixelXDimension, (__bridge CFTypeRef) @(w));
            CGImageMetadataSetValueMatchingImageProperty(facts, kCGImagePropertyExifDictionary, kCGImagePropertyExifPixelYDimension, (__bridge CFTypeRef) @(h));
        }
        CGImageRef was = CGImageSourceCreateImageAtIndex(from, 0, NULL);
        CGColorSpaceRef own = was ? CGImageGetColorSpace(was) : NULL;
        void *kept = NULL;
        CGImageRef image = own && plain_gray(own) ? grayed(pixels, w, h, deep, own, &kept) : NULL;
        CGImageRelease(was);
        if (!image) image = image_of(pixels, w, h, deep, clear, (CGColorSpaceRef)space);
        NSMutableDictionary *how = [@{ (id)kCGImageDestinationLossyCompressionQuality : @(quality), (id)kCGImagePropertyOrientation : @1 } mutableCopy];
        for (id key in @[ (id)kCGImagePropertyDPIWidth, (id)kCGImagePropertyDPIHeight ]) if (about[key]) how[key] = about[key];
        if ([type isEqual:@"public.tiff"]) {
            // Without loss.
            NSNumber *packed = about[(id)kCGImagePropertyTIFFDictionary][(id)kCGImagePropertyTIFFCompression];
            how[(id)kCGImagePropertyTIFFDictionary] = @{ (id)kCGImagePropertyTIFFCompression : packed.intValue == 1 ? @1 : @5 };
        }
        NSMutableData *out = [NSMutableData new];
        CGImageDestinationRef to = image ? CGImageDestinationCreateWithData((__bridge CFMutableDataRef)out, (__bridge CFStringRef)type, 1, NULL) : NULL;
        if (to) CGImageDestinationAddImageAndMetadata(to, image, facts, (__bridge CFDictionaryRef)how);
        bool good = to && CGImageDestinationFinalize(to);
        if (to) CFRelease(to);
        if (facts) CFRelease(facts);
        CGImageRelease(image);
        free(kept);
        CFRelease(from);
        return good ? given(out, size) : NULL;
    }
}

/// The file with nothing changed but which way up it is, from 1 to 8.
uint8_t *picture_turned(const uint8_t *bytes, size_t length, int way, size_t *size) {
    @autoreleasepool {
        CGImageSourceRef from = source(bytes, length);
        if (!from) return NULL;
        NSMutableData *out = [NSMutableData new];
        CGImageDestinationRef to = CGImageDestinationCreateWithData((__bridge CFMutableDataRef)out, CGImageSourceGetType(from), 1, NULL);
        bool good = to && CGImageDestinationCopyImageSource(to, from, (__bridge CFDictionaryRef) @{ (id)kCGImageDestinationOrientation : @(way) }, NULL);
        if (to) CFRelease(to);
        CFRelease(from);
        return good ? given(out, size) : NULL;
    }
}
