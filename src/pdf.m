// PDF files in Apple's own view, which gives them selection, links, search and zooming. Except for `pdf_read` everything
// here runs on the main thread.
#import <AppKit/AppKit.h>
#import <PDFKit/PDFKit.h>
#import <QuartzCore/QuartzCore.h>

typedef void (*Wake)(void *);

typedef struct {
    double zoom;
    /// The page in view, the match in use and how many matches there are. The first two count from 1.
    int page, at, found;
    bool searching;
} PdfState;

/// Finding more than this takes too long and helps nobody.
static const NSUInteger MOST = 5000;

/// What part of the pages is in view, and how large they are. A zoom of 0 fits the width.
typedef struct {
    double x, y, zoom;
} PdfSpot;

/// No side of a mark's layer gets more pixels than this.
static const CGFloat SHARPEST = 4096;

/// PDFKit draws the annotations of a page in layers of their own, always for a page at its natural size, so they get coarse when it is
/// larger. This gives those layers as many pixels as the page has.
static void sharpen(CALayer *layer, CGFloat scale) {
    if ([NSStringFromClass(layer.class) containsString:@"Annotation"]) {
        CGFloat side = MAX(layer.bounds.size.width, layer.bounds.size.height);
        CGFloat to = MAX(1, MIN(scale, SHARPEST / MAX(side, 1)));
        if (fabs(layer.contentsScale - to) > 0.01) {
            layer.contentsScale = to;
            [layer setNeedsDisplay];
        }
    }
    for (CALayer *one in layer.sublayers) sharpen(one, scale);
}

@interface AbPdfView : PDFView
- (void)sharpenSoon;
@end

@implementation AbPdfView
- (void)sharpenMarks {
    if (self.layer && self.window) sharpen(self.layer, self.scaleFactor * self.window.backingScaleFactor);
}

/// PDFKit makes the layers a little after a page comes into view, so this looks twice.
- (void)sharpenSoon {
    [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(sharpenMarks) object:nil];
    for (NSNumber *after in @[ @0, @0.3 ])
        [self performSelector:@selector(sharpenMarks) withObject:nil afterDelay:after.doubleValue inModes:@[ NSRunLoopCommonModes ]];
}

// Called on any thread, for each part of a page.
- (void)drawPage:(PDFPage *)page toContext:(CGContextRef)context {
    [super drawPage:page toContext:context];
    __weak AbPdfView *me = self;
    dispatch_async(dispatch_get_main_queue(), ^{ [me sharpenSoon]; });
}

- (void)viewDidChangeBackingProperties {
    [super viewDidChangeBackingProperties];
    [self sharpenSoon];
}

// Files dragged from Finder are for the panels under this view.
- (void)registerForDraggedTypes:(NSArray *)types {
}

- (BOOL)performKeyEquivalent:(NSEvent *)event {
    NSEventModifierFlags held = event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagOption | NSEventModifierFlagControl);
    unichar key = event.charactersIgnoringModifiers.length ? [event.charactersIgnoringModifiers.lowercaseString characterAtIndex:0] : 0;
    BOOL here = [self.window.firstResponder isKindOfClass:NSView.class] && [(NSView *)self.window.firstResponder isDescendantOf:self];
    if (here && held == NSEventModifierFlagCommand && key && key < 128 && strchr("fg=+-0", key)) {
        // These belong to the window.
        NSView *window = self.window.contentView;
        [self.window makeFirstResponder:window];
        [window keyDown:event];
        return YES;
    }
    return [super performKeyEquivalent:event];
}
@end

static NSScrollView *scroller(PDFView *view) { return view.documentView.enclosingScrollView; }

@interface AbPdf : NSObject <PDFViewDelegate, PDFDocumentDelegate>
@end

@implementation AbPdf {
@public
    AbPdfView *view;
    PDFDocument *document;
    NSMutableArray<PDFSelection *> *matches;
    NSMutableArray<PDFAnnotation *> *marks;
    NSInteger at;
    BOOL searching;
    /// The page to find the first match on, from 1, and how many matches there to pass over. 0 for any page.
    NSUInteger wanted, skipped;
    Wake wake;
    void *context;
    /// Hears when the pages move.
    BOOL follows;
    /// The height of what covers the top.
    CGFloat top;
    /// Where to go once the view has a size.
    PdfSpot back;
    BOOL returns;
}

- (void)makeRoom {
    if (top <= 0) return;
    NSScrollView *in = scroller(view);
    in.automaticallyAdjustsContentInsets = NO;
    in.contentInsets = NSEdgeInsetsMake(top, 0, 0, 0);
}

- (void)sized {
    if (!returns || view.bounds.size.width < 1 || view.bounds.size.height < 1) return;
    returns = NO;
    [self goTo:back];
}

- (void)goTo:(PdfSpot)spot {
    if (spot.zoom > 0) view.scaleFactor = spot.zoom;
    [view layoutDocumentView];
    [self makeRoom];
    NSScrollView *in = scroller(view);
    [in.contentView scrollToPoint:NSMakePoint(spot.x, spot.y)];
    [in reflectScrolledClipView:in.contentView];
    [self changed];
}

- (void)moved {
    [view sharpenSoon];
    if (follows) [self changed];
}

- (void)changed {
    [view sharpenSoon];
    if (wake) wake(context);
}

// A file can name any address, so only these leave the app.
- (void)PDFViewWillClickOnLink:(PDFView *)sender withURL:(NSURL *)url {
    if ([@[ @"http", @"https", @"mailto" ] containsObject:url.scheme.lowercaseString ?: @""]) [NSWorkspace.sharedWorkspace openURL:url];
}

- (void)PDFViewOpenPDF:(PDFView *)sender forRemoteGoToAction:(PDFActionRemoteGoTo *)action {
}

- (void)didMatchString:(PDFSelection *)match {
    if (matches.count >= MOST) return [document cancelFindString];
    match.color = NSColor.systemYellowColor;
    [matches addObject:match];
    if (!wanted) {
        if (matches.count == 1) [self show:0];
        return;
    }
    NSUInteger page = match.pages.count ? [document indexForPage:match.pages.firstObject] + 1 : 0;
    if (page < wanted || (page == wanted && skipped && skipped--)) return;
    wanted = 0;
    [self show:(NSInteger)matches.count - 1];
}

- (void)documentDidEndDocumentFind:(NSNotification *)notification {
    searching = NO;
    if (wanted && matches.count) [self show:0];
    wanted = 0;
    view.highlightedSelections = matches.count ? matches : nil;
    [self changed];
}

- (void)show:(NSInteger)i {
    at = i;
    PDFSelection *match = matches[(NSUInteger)i];
    [view setCurrentSelection:match animate:NO];
    [view scrollSelectionToVisible:nil];
    [self changed];
}
@end

/// The document in `bytes`, or NULL when macOS can't read it. `pdf_new` or `pdf_drop` takes it. Works on any thread.
void *pdf_read(const uint8_t *bytes, size_t length, int *pages) {
    @autoreleasepool {
        PDFDocument *document = [[PDFDocument alloc] initWithData:[NSData dataWithBytes:bytes length:length]];
        *pages = (int)document.pageCount;
        return document ? (__bridge_retained void *)document : NULL;
    }
}

void pdf_drop(void *document) {
    PDFDocument *gone = (__bridge_transfer PDFDocument *)document;
    (void)gone;
}

/// Puts the document into `holder`.
void *pdf_new(void *holder, void *document, Wake wake, void *context) {
    @autoreleasepool {
        AbPdf *pdf = [AbPdf new];
        NSView *in = (__bridge NSView *)holder;
        AbPdfView *view = [[AbPdfView alloc] initWithFrame:in.bounds];
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        pdf->view = view;
        pdf->document = (__bridge_transfer PDFDocument *)document;
        pdf->wake = wake;
        pdf->context = context;
        pdf->matches = [NSMutableArray new];
        pdf->marks = [NSMutableArray new];
        pdf->document.delegate = pdf;
        view.delegate = pdf;
        view.displayMode = kPDFDisplaySinglePageContinuous;
        view.displaysPageBreaks = YES;
        view.autoScales = YES;
        view.document = pdf->document;
        for (NSNotificationName name in @[ PDFViewPageChangedNotification, PDFViewScaleChangedNotification ])
            [NSNotificationCenter.defaultCenter addObserver:pdf selector:@selector(changed) name:name object:view];
        NSClipView *clip = view.documentView.enclosingScrollView.contentView;
        clip.postsBoundsChangedNotifications = YES;
        [NSNotificationCenter.defaultCenter addObserver:pdf selector:@selector(moved) name:NSViewBoundsDidChangeNotification object:clip];
        [in addSubview:view];
        return (__bridge_retained void *)pdf;
    }
}

/// `back` is a colour as `0xRRGGBB`, or 0 for the usual one.
void pdf_shown(void *pdf, bool on, bool dark, uint32_t back) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    p->view.hidden = !on;
    p->view.backgroundColor = back ? [NSColor colorWithSRGBRed:(back >> 16) / 255.0 green:(back >> 8 & 255) / 255.0 blue:(back & 255) / 255.0 alpha:1]
                                   : [NSColor colorWithWhite:dark ? 0.09 : 0.91 alpha:1];
}

/// `+` and `-` zoom, `0` fits the width. The other keys scroll: `u` and `d` a page, `k` and `j` a line, `h` and `e` to the
/// start and the end.
void pdf_command(void *pdf, char key) {
    PDFView *view = ((__bridge AbPdf *)pdf)->view;
    switch (key) {
        case '+': [view zoomIn:nil]; break;
        case '-': [view zoomOut:nil]; break;
        case '0': view.autoScales = YES; break;
        case 'u': [view scrollPageUp:nil]; break;
        case 'd': [view scrollPageDown:nil]; break;
        case 'k': [view scrollLineUp:nil]; break;
        case 'j': [view scrollLineDown:nil]; break;
        case 'h': [view goToFirstPage:nil]; break;
        case 'e': [view goToLastPage:nil]; break;
    }
}

void pdf_find(void *pdf, const char *text) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    [p->document cancelFindString];
    [p->matches removeAllObjects];
    p->view.highlightedSelections = nil;
    [p->view clearSelection];
    NSString *what = @(text) ?: @"";
    p->searching = what.length > 0;
    p->wanted = 0;
    if (what.length) [p->document beginFindString:what withOptions:NSCaseInsensitiveSearch | NSDiacriticInsensitiveSearch];
}

/// Goes to a page, and the search that has just begun to a match on it.
void pdf_want(void *pdf, uint32_t page, uint32_t skip) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    if (page > 0 && page <= p->document.pageCount) [p->view goToPage:[p->document pageAtIndex:page - 1]];
    p->wanted = page;
    p->skipped = skip;
}

/// Goes to the next match, or the one before.
void pdf_step(void *pdf, bool back) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    NSInteger count = (NSInteger)p->matches.count;
    if (count) [p show:(p->at + (back ? count - 1 : 1)) % count];
}

/// Goes to a page, from 1, as large as `zoom` says. A zoom of 0 fits the width.
void pdf_go(void *pdf, int page, double zoom) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    if (zoom > 0) p->view.scaleFactor = zoom;
    if (page > 0 && (NSUInteger)page <= p->document.pageCount) [p->view goToPage:[p->document pageAtIndex:(NSUInteger)page - 1]];
}

/// Marks places on a page, instead of those marked before. Each has its left, top, width and height as parts of the page as it is shown.
void pdf_mark(void *pdf, int number, const double *places, size_t count) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    for (PDFAnnotation *old in p->marks) [old.page removeAnnotation:old];
    [p->marks removeAllObjects];
    PDFPage *page = number > 0 && (NSUInteger)number <= p->document.pageCount ? [p->document pageAtIndex:(NSUInteger)number - 1] : nil;
    if (!page) return;
    NSRect box = [page boundsForBox:kPDFDisplayBoxCropBox];
    for (size_t i = 0; i < count; i++) {
        double x = places[i * 4], y = places[i * 4 + 1], w = places[i * 4 + 2], h = places[i * 4 + 3];
        double left = x, bottom = 1 - y - h, across = w, up = h;
        switch (((page.rotation % 360) + 360) % 360) {
            case 90: left = y; bottom = x; across = h; up = w; break;
            case 180: left = 1 - x - w; bottom = y; break;
            case 270: left = 1 - y - h; bottom = 1 - x - w; across = h; up = w; break;
        }
        NSRect at = NSMakeRect(box.origin.x + left * box.size.width, box.origin.y + bottom * box.size.height, across * box.size.width, up * box.size.height);
        PDFAnnotation *mark = [[PDFAnnotation alloc] initWithBounds:at forType:PDFAnnotationSubtypeSquare withProperties:nil];
        mark.color = [NSColor.systemBlueColor colorWithAlphaComponent:0.8];
        mark.interiorColor = [NSColor.systemBlueColor colorWithAlphaComponent:0.12];
        [page addAnnotation:mark];
        [p->marks addObject:mark];
    }
    [p->view sharpenSoon];
}

void pdf_state(void *pdf, PdfState *out) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    PDFPage *page = p->view.currentPage;
    out->zoom = p->view.autoScales ? 0 : p->view.scaleFactor;
    out->page = page ? (int)[p->document indexForPage:page] + 1 : 0;
    out->found = (int)p->matches.count;
    out->at = out->found ? (int)p->at + 1 : 0;
    out->searching = p->searching;
}

// For the editor, which draws over the view and takes the mouse itself. Points are those of a page, as its file counts them.

typedef struct {
    int page;
    /// From the top left corner of the view.
    double x, y, width, height;
} PdfPlace;

typedef struct {
    int page;
    double left, bottom, right, top;
} PdfLine;

void pdf_spot(void *pdf, PdfSpot *out) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    if (p->returns) {
        *out = p->back;
        return;
    }
    NSPoint at = scroller(p->view).contentView.bounds.origin;
    *out = (PdfSpot){ at.x, at.y, p->view.autoScales ? 0 : p->view.scaleFactor };
}

/// Goes to a spot, as soon as the view has a size.
void pdf_return(void *pdf, const PdfSpot *spot) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    p->back = *spot;
    p->returns = YES;
    p->view.postsFrameChangedNotifications = YES;
    [NSNotificationCenter.defaultCenter addObserver:p selector:@selector(sized) name:NSViewFrameDidChangeNotification object:p->view];
    [p sized];
}

/// Shows another document, which it takes, in the same place.
void pdf_swap(void *pdf, void *document) {
    @autoreleasepool {
        AbPdf *p = (__bridge AbPdf *)pdf;
        PdfSpot at;
        pdf_spot(pdf, &at);
        [p->document cancelFindString];
        p->document.delegate = nil;
        [p->matches removeAllObjects];
        p->document = (__bridge_transfer PDFDocument *)document;
        p->document.delegate = p;
        p->view.document = p->document;
        [p goTo:at];
    }
}

/// The pages in view, up to `room` of them.
int pdf_places(void *pdf, PdfPlace *out, int room) {
    PDFView *view = ((__bridge AbPdf *)pdf)->view;
    int count = 0;
    for (PDFPage *page in view.visiblePages) {
        if (count == room) break;
        NSRect r = [view convertRect:[page boundsForBox:view.displayBox] fromPage:page];
        out[count++] = (PdfPlace){ (int)[view.document indexForPage:page], r.origin.x, view.isFlipped ? r.origin.y : view.bounds.size.height - NSMaxY(r), r.size.width, r.size.height };
    }
    return count;
}

/// From now on it also wakes when pages move or grow. What covers the first `top` points can be scrolled out from under it.
void pdf_follow(void *pdf, double top) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    p->follows = YES;
    p->top = top;
    [p makeRoom];
}

void pdf_scroll(void *pdf, double dx, double dy) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    NSScrollView *in = scroller(p->view);
    NSClipView *clip = in.contentView;
    NSRect to = clip.bounds;
    to.origin.x -= dx;
    to.origin.y += clip.isFlipped ? -dy : dy;
    [clip scrollToPoint:[clip constrainBoundsRect:to].origin];
    [in reflectScrolledClipView:clip];
    [p changed];
}

/// Zooms around a point of the view.
void pdf_magnify(void *pdf, double by, double x, double y) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    PDFView *view = p->view;
    NSPoint here = NSMakePoint(x, view.isFlipped ? y : view.bounds.size.height - y);
    PDFPage *page = [view pageForPoint:here nearest:YES];
    NSPoint held = [view convertPoint:here toPage:page];
    view.scaleFactor = MIN(MAX(view.scaleFactor * by, view.minScaleFactor), view.maxScaleFactor);
    [view layoutDocumentView];
    if (!page) return;
    NSPoint now = [view convertPoint:held fromPage:page];
    pdf_scroll(pdf, here.x - now.x, view.isFlipped ? here.y - now.y : now.y - here.y);
}

/// Selects the text between two points, by letters, words (2 clicks) or lines (3), and gives a box for each line of it.
int pdf_select(void *pdf, int first, double x1, double y1, int last, double x2, double y2, int clicks, PdfLine *out, int room) {
    @autoreleasepool {
        AbPdf *p = (__bridge AbPdf *)pdf;
        NSUInteger count = p->document.pageCount;
        if (first < 0 || last < 0 || (NSUInteger)first >= count || (NSUInteger)last >= count) {
            [p->view clearSelection];
            return 0;
        }
        PDFPage *a = [p->document pageAtIndex:(NSUInteger)first], *b = [p->document pageAtIndex:(NSUInteger)last];
        PDFSelectionGranularity how = clicks >= 3 ? PDFSelectionGranularityLine : clicks == 2 ? PDFSelectionGranularityWord : PDFSelectionGranularityCharacter;
        PDFSelection *all = [p->document selectionFromPage:a atPoint:NSMakePoint(x1, y1) toPage:b atPoint:NSMakePoint(x2, y2) withGranularity:how];
        [p->view setCurrentSelection:all.string.length ? all : nil animate:NO];
        int found = 0;
        for (PDFSelection *line in all.selectionsByLine) {
            for (PDFPage *page in line.pages) {
                NSRect r = [line boundsForPage:page];
                if (found == room || NSIsEmptyRect(r) || !line.string.length) continue;
                out[found++] = (PdfLine){ (int)[p->document indexForPage:page], NSMinX(r), NSMinY(r), NSMaxX(r), NSMaxY(r) };
            }
        }
        return found;
    }
}

/// Whether a point is on a line of text, or just beside it.
bool pdf_on_text(void *pdf, int number, double x, double y) {
    @autoreleasepool {
        PDFDocument *document = ((__bridge AbPdf *)pdf)->document;
        if (number < 0 || (NSUInteger)number >= document.pageCount) return false;
        PDFPage *page = [document pageAtIndex:(NSUInteger)number];
        PDFSelection *line = [page selectionForLineAtPoint:NSMakePoint(x, y)];
        if (![line.string stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length) return false;
        NSRect r = [line boundsForPage:page];
        CGFloat near = -0.25 * MIN(r.size.width, r.size.height);
        return NSPointInRect(NSMakePoint(x, y), NSInsetRect(r, near, near));
    }
}

/// How many letters a page has. A scanned one has none.
int pdf_letters(void *document, int number) {
    @autoreleasepool {
        return (int)[(__bridge PDFDocument *)document pageAtIndex:(NSUInteger)number].numberOfCharacters;
    }
}

/// The text that is selected goes to the clipboard.
bool pdf_copy(void *pdf) {
    NSString *text = ((__bridge AbPdf *)pdf)->view.currentSelection.string;
    if (!text.length) return false;
    [NSPasteboard.generalPasteboard clearContents];
    return [NSPasteboard.generalPasteboard setString:text forType:NSPasteboardTypeString];
}

/// Draws a page into `width` by `height` pixels. Works on any thread, but not on two for the same document.
bool pdf_draw(void *document, int number, int width, int height, uint8_t *rgba) {
    @autoreleasepool {
        PDFPage *page = [(__bridge PDFDocument *)document pageAtIndex:(NSUInteger)number];
        CGColorSpaceRef colours = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef to = CGBitmapContextCreate(rgba, (size_t)width, (size_t)height, 8, (size_t)width * 4, colours, kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(colours);
        if (!page || !to) {
            CGContextRelease(to);
            return false;
        }
        NSRect box = [page boundsForBox:kPDFDisplayBoxCropBox];
        bool lying = page.rotation % 180 != 0;
        CGContextSetRGBFillColor(to, 1, 1, 1, 1);
        CGContextFillRect(to, CGRectMake(0, 0, width, height));
        CGContextScaleCTM(to, width / (lying ? box.size.height : box.size.width), height / (lying ? box.size.width : box.size.height));
        [page drawWithBox:kPDFDisplayBoxCropBox toContext:to];
        CGContextRelease(to);
        return true;
    }
}

/// The values of the text fields and menus of a page, with a zero byte after each. A second opinion for tests.
size_t pdf_values(void *document, int number, char *out, size_t room) {
    @autoreleasepool {
        size_t used = 0;
        for (PDFAnnotation *a in [(__bridge PDFDocument *)document pageAtIndex:(NSUInteger)number].annotations) {
            if (![a.type isEqual:@"Widget"] || a.isReadOnly || !a.widgetStringValue.length || [a.widgetFieldType isEqual:PDFAnnotationWidgetSubtypeButton]) continue;
            const char *value = a.widgetStringValue.UTF8String;
            if (used + strlen(value) + 1 > room) break;
            strcpy(out + used, value);
            used += strlen(value) + 1;
        }
        return used;
    }
}

/// `context` is not used again after this.
void pdf_close(void *pdf) {
    @autoreleasepool {
        AbPdf *p = (__bridge_transfer AbPdf *)pdf;
        p->wake = NULL;
        [NSNotificationCenter.defaultCenter removeObserver:p];
        [p->document cancelFindString];
        p->document.delegate = nil;
        p->view.delegate = nil;
        p->view.document = nil;
        [p->view removeFromSuperview];
        p->view = nil;
    }
}
