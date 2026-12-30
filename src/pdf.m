// PDF files in Apple's own view, which gives them selection, links, search and zooming. Except for `pdf_read` everything
// here runs on the main thread.
#import <AppKit/AppKit.h>
#import <PDFKit/PDFKit.h>

typedef void (*Wake)(void *);

typedef struct {
    double zoom;
    /// The page in view, the match in use and how many matches there are. The first two count from 1.
    int page, at, found;
    bool searching;
} PdfState;

/// Finding more than this takes too long and helps nobody.
static const NSUInteger MOST = 5000;

@interface AbPdfView : PDFView
@end

@implementation AbPdfView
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
}

- (void)changed {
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
        [in addSubview:view];
        return (__bridge_retained void *)pdf;
    }
}

void pdf_shown(void *pdf, bool on, bool dark) {
    AbPdf *p = (__bridge AbPdf *)pdf;
    p->view.hidden = !on;
    p->view.backgroundColor = [NSColor colorWithWhite:dark ? 0.09 : 0.91 alpha:1];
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
