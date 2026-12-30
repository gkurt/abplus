// Fonts through CoreText: what a file says about its faces, a sample that can be typed over, and a grid of all characters.
// `font_read` and `font_about` work on any thread, everything else on the main thread.
#import <AppKit/AppKit.h>
#import <CoreText/CoreText.h>

typedef void (*Wake)(void *);

/// From the ICU library that comes with macOS, which has no headers for it.
extern int32_t u_charName(int32_t character, int choice, char *out, int32_t length, int *trouble);

typedef struct {
    /// Cells in the grid, and the one picked, from 0. -1 when none is.
    int shown, picked;
    /// The picked glyph's character, or 0 for one that no character has.
    uint32_t character;
    int glyph;
    char name[256];
} FontState;

@interface AbFaces : NSObject
@end

@implementation AbFaces {
@public
    /// CTFontDescriptors.
    NSArray *all;
}
@end

static NSColor *rgb(uint32_t c) {
    return [NSColor colorWithSRGBRed:(c >> 16) / 255.0 green:(c >> 8 & 255) / 255.0 blue:(c & 255) / 255.0 alpha:1];
}

@class AbFont;

@interface AbGrid : NSView
@property(weak) AbFont *font;
@end

@interface AbSample : NSTextView
@end

@interface AbFont : NSObject <NSTextViewDelegate>
@end

@implementation AbFont {
@public
    NSView *in;
    NSScrollView *grid_scroll, *sample_scroll;
    AbGrid *grid;
    AbSample *sample;
    AbFaces *faces;
    int face;
    NSDictionary *axes;
    NSArray *features;
    /// Without a size, which each use gives it.
    CTFontDescriptorRef base;
    CTFontRef face_font;
    /// Two numbers for each cell: the character, or 0, and the glyph.
    NSData *cells, *shown;
    NSString *needle;
    int picked;
    double size;
    bool typed, dark, on, as_grid;
    /// Of a theme, as `0xRRGGBB`, or 0.
    uint32_t own_back, own_ink;
    Wake wake;
    void *context;
}

- (void)dealloc {
    if (base) CFRelease(base);
    if (face_font) CFRelease(face_font);
}

- (void)changed {
    if (wake) wake(context);
}

/// The face with the axes and features that are set. The caller releases it.
- (CTFontRef)at:(CGFloat)points CF_RETURNS_RETAINED {
    return CTFontCreateWithFontDescriptor(base, points, NULL);
}

- (void)rebuild {
    if (base) CFRelease(base);
    if (face_font) CFRelease(face_font);
    CTFontDescriptorRef from = (__bridge CTFontDescriptorRef)faces->all[(NSUInteger)face];
    NSMutableDictionary *with = [NSMutableDictionary new];
    if (axes.count) with[(id)kCTFontVariationAttribute] = axes;
    if (features.count) with[(id)kCTFontFeatureSettingsAttribute] = features;
    base = with.count ? CTFontDescriptorCreateCopyWithAttributes(from, (__bridge CFDictionaryRef)with) : (CTFontDescriptorRef)CFRetain(from);
    face_font = [self at:100];
}

- (void)readCells {
    CFIndex count = CTFontGetGlyphCount(face_font);
    NSMutableData *seen = [NSMutableData dataWithLength:(NSUInteger)count];
    uint8_t *had = seen.mutableBytes;
    NSMutableData *out = [NSMutableData new];
    NSCharacterSet *set = CFBridgingRelease(CTFontCopyCharacterSet(face_font));
    for (uint32_t plane = 0; plane < 17; plane++) {
        if (![set hasMemberInPlane:(uint8_t)plane]) continue;
        for (uint32_t c = plane << 16; c < (plane + 1) << 16; c++) {
            if (c < 0x20 || (c >= 0xd800 && c < 0xe000) || ![set longCharacterIsMember:c]) continue;
            UniChar units[2];
            CGGlyph glyphs[2] = { 0, 0 };
            CFIndex length = CFStringGetSurrogatePairForLongCharacter(c, units) ? 2 : 1;
            if (c < 0x10000) { units[0] = (UniChar)c; length = 1; }
            if (!CTFontGetGlyphsForCharacters(face_font, units, glyphs, length) || !glyphs[0]) continue;
            if (glyphs[0] < count) had[glyphs[0]] = 1;
            uint32_t cell[2] = { c, glyphs[0] };
            [out appendBytes:cell length:sizeof cell];
        }
    }
    // Then what only features and other glyphs reach.
    for (CFIndex g = 1; g < count; g++) {
        uint32_t cell[2] = { 0, (uint32_t)g };
        if (!had[g]) [out appendBytes:cell length:sizeof cell];
    }
    cells = out;
}

static NSString *character_name(uint32_t c) {
    char name[256];
    int trouble = 0;
    if (!c || u_charName((int32_t)c, 0, name, sizeof name, &trouble) <= 0 || trouble > 0) return nil;
    return @(name);
}

- (NSString *)glyphName:(CGGlyph)g {
    return CFBridgingRelease(CTFontCopyNameForGlyph(face_font, g));
}

- (void)filter {
    picked = -1;
    if (!needle.length) {
        shown = cells;
    } else {
        NSString *low = needle.lowercaseString;
        unsigned value = 0;
        NSString *digits = [low hasPrefix:@"u+"] ? [low substringFromIndex:2] : nil;
        BOOL hex = digits.length && [[NSScanner scannerWithString:digits] scanHexInt:&value];
        // One character stands for itself, and more of them for a name.
        NSData *wide = [needle dataUsingEncoding:NSUTF32LittleEndianStringEncoding];
        uint32_t only = 0;
        if (wide.length == 4) memcpy(&only, wide.bytes, 4);
        const uint32_t *c = cells.bytes;
        NSMutableData *out = [NSMutableData new];
        for (NSUInteger i = 0; i < cells.length / 8; i++, c += 2) {
            BOOL fits = hex ? c[0] == value : only ? c[0] == only : NO;
            if (!hex && !only) fits = [[character_name(c[0]) lowercaseString] containsString:low] || [[self glyphName:(CGGlyph)c[1]].lowercaseString containsString:low];
            if (fits) [out appendBytes:c length:8];
        }
        shown = out;
    }
    [self layOut];
    if (shown.length == 8) picked = 0;
}

- (CGFloat)cell {
    return MAX(44, size);
}

- (int)across {
    return MAX(1, (int)(grid_scroll.contentSize.width / [self cell]));
}

- (void)layOut {
    int count = (int)(shown.length / 8), rows = (count + [self across] - 1) / [self across];
    grid.frame = NSMakeRect(0, 0, grid_scroll.contentSize.width, MAX(grid_scroll.contentSize.height, rows * [self cell] + 24));
    grid.needsDisplay = YES;
}

- (void)dress {
    NSColor *back = own_back ? rgb(own_back) : dark ? [NSColor colorWithSRGBRed:0.11 green:0.11 blue:0.12 alpha:1] : NSColor.whiteColor;
    NSColor *ink = own_back ? rgb(own_ink) : dark ? [NSColor colorWithWhite:0.93 alpha:1] : [NSColor colorWithWhite:0.08 alpha:1];
    grid_scroll.backgroundColor = sample_scroll.backgroundColor = sample.backgroundColor = back;
    in.appearance = [NSAppearance appearanceNamed:dark ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
    sample.textColor = sample.insertionPointColor = ink;
    grid.needsDisplay = YES;
}

- (void)setSample {
    CTFontRef f = [self at:size];
    NSFont *font = (__bridge NSFont *)f;
    NSMutableParagraphStyle *style = [NSMutableParagraphStyle new];
    style.paragraphSpacing = size * 0.35;
    if (!typed) sample.string = [self words];
    sample.font = font;
    sample.typingAttributes = @{ NSFontAttributeName : font, NSParagraphStyleAttributeName : style, NSForegroundColorAttributeName : sample.textColor ?: NSColor.textColor };
    [sample.textStorage addAttribute:NSParagraphStyleAttributeName value:style range:NSMakeRange(0, sample.textStorage.length)];
    CFRelease(f);
}

/// Text that this font can write: the usual lines when it has the Latin letters, and else its own first characters.
- (NSString *)words {
    NSCharacterSet *set = CFBridgingRelease(CTFontCopyCharacterSet(face_font));
    NSString *latin = @"The quick brown fox jumps over the lazy dog\nABCDEFGHIJKLMNOPQRSTUVWXYZ\nabcdefghijklmnopqrstuvwxyz\n0123456789 &@€$£%!?.,:;()[]{}\nÀÉÎÕÜ çñøß ğış ąęł čřž";
    NSMutableString *out = [NSMutableString new];
    BOOL letters = YES;
    for (const char *c = "quickTHE"; *c; c++) letters &= [set longCharacterIsMember:(UTF32Char)*c];
    if (letters) {
        [latin enumerateSubstringsInRange:NSMakeRange(0, latin.length) options:NSStringEnumerationByComposedCharacterSequences
                               usingBlock:^(NSString *s, NSRange r, NSRange e, BOOL *stop) {
            if ([s isEqual:@"\n"] || [s isEqual:@" "] || [set longCharacterIsMember:[s characterAtIndex:0]]) [out appendString:s];
        }];
    }
    NSString *own = CFBridgingRelease(CTFontCopyName(face_font, kCTFontSampleTextNameKey));
    if (own.length) [out insertString:[own stringByAppendingString:@"\n"] atIndex:0];
    NSArray *others = @[ @"Съешь ещё этих мягких французских булок", @"Ξεσκεπάζω την ψυχοφθόρα βδελυγμία", @"نص حكيم له سر قاطع وذو شأن عظيم", @"דג סקרן שט בים מאוכזב ולפתע מצא חברה",
        @"いろはにほへと ちりぬるを", @"天地玄黃 宇宙洪荒", @"다람쥐 헌 쳇바퀴에 타고파", @"ऋषियों को सताने वाले", @"เป็นมนุษย์สุดประเสริฐ" ];
    for (NSString *s in others) {
        if ([set longCharacterIsMember:[s characterAtIndex:0]] && [set longCharacterIsMember:[s characterAtIndex:1]]) [out appendFormat:@"%@%@", out.length ? @"\n" : @"", s];
    }
    if (out.length) return out;
    const uint32_t *c = cells.bytes;
    for (NSUInteger i = 0; i < MIN(cells.length / 8, 120u); i++) {
        if (c[i * 2] <= 0x20) continue;
        [out appendString:[[NSString alloc] initWithBytes:&(uint32_t){ NSSwapHostIntToLittle(c[i * 2]) } length:4 encoding:NSUTF32LittleEndianStringEncoding] ?: @""];
    }
    return out;
}

- (void)textDidChange:(NSNotification *)notification {
    typed = sample.string.length > 0;
}

/// Draws a glyph with its middle at a place. The page is upside down here, as the grid is.
- (void)draw:(CGGlyph)glyph with:(CTFontRef)font at:(NSPoint)middle in:(CGContextRef)to ink:(NSColor *)ink {
    CGSize wide;
    CTFontGetAdvancesForGlyphs(font, kCTFontOrientationHorizontal, &glyph, &wide, 1);
    CGFloat up = CTFontGetAscent(font), down = CTFontGetDescent(font);
    CGFloat most = CTFontGetSize(font) * 1.9, scale = wide.width > most ? most / wide.width : 1;
    CGContextSaveGState(to);
    CGContextTranslateCTM(to, middle.x, middle.y);
    CGContextScaleCTM(to, scale, -scale);
    CGContextSetTextMatrix(to, CGAffineTransformIdentity);
    CGContextSetFillColorWithColor(to, ink.CGColor);
    CGPoint at = CGPointMake(-wide.width / 2, -(up - down) / 2);
    CTFontDrawGlyphs(font, &glyph, &at, 1, to);
    CGContextRestoreGState(to);
}

- (void)pick:(int)i {
    int count = (int)(shown.length / 8);
    if (!count) return;
    picked = MAX(0, MIN(count - 1, i));
    CGFloat cell = [self cell];
    [grid scrollRectToVisible:NSMakeRect(0, picked / [self across] * cell - 8, 10, cell + 32)];
    grid.needsDisplay = YES;
    [self changed];
}
@end

@implementation AbSample
// Files dragged from Finder are for the panels under this view.
- (void)updateDragTypeRegistration {
}

- (BOOL)performKeyEquivalent:(NSEvent *)event {
    // These belong to the window.
    NSString *key = event.charactersIgnoringModifiers.lowercaseString;
    NSEventModifierFlags held = event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagOption | NSEventModifierFlagControl);
    if (self.window.firstResponder == self && held == NSEventModifierFlagCommand && key.length && [@"f=+-0" containsString:key]) {
        NSView *window = self.window.contentView;
        [self.window makeFirstResponder:window];
        [window keyDown:event];
        return YES;
    }
    return [super performKeyEquivalent:event];
}
@end

@implementation AbGrid
- (BOOL)isFlipped {
    return YES;
}

- (BOOL)acceptsFirstResponder {
    return YES;
}

- (void)drawRect:(NSRect)dirty {
    AbFont *f = self.font;
    if (!f || !f->shown) return;
    CGContextRef to = NSGraphicsContext.currentContext.CGContext;
    int across = [f across], count = (int)(f->shown.length / 8);
    CGFloat cell = [f cell], points = cell * 0.5;
    CTFontRef font = [f at:points];
    NSColor *ink = f->sample.textColor, *faint = [ink colorWithAlphaComponent:0.45];
    NSColor *accent = [NSColor colorWithSRGBRed:0.18 green:0.48 blue:0.96 alpha:1];
    const uint32_t *cells = f->shown.bytes;
    int first = MAX(0, (int)(dirty.origin.y / cell)) * across, last = MIN(count, ((int)(NSMaxY(dirty) / cell) + 1) * across);
    NSDictionary *small = @{ NSFontAttributeName : [NSFont monospacedSystemFontOfSize:8.5 weight:NSFontWeightRegular], NSForegroundColorAttributeName : faint };
    for (int i = first; i < last; i++) {
        NSRect box = NSMakeRect(i % across * cell, i / across * cell, cell, cell);
        if (i == f->picked) {
            [[accent colorWithAlphaComponent:0.22] setFill];
            [[NSBezierPath bezierPathWithRoundedRect:NSInsetRect(box, 2, 2) xRadius:6 yRadius:6] fill];
        }
        if (cell >= 60 && cells[i * 2]) {
            NSString *code = [NSString stringWithFormat:@"%04X", cells[i * 2]];
            [code drawAtPoint:NSMakePoint(NSMidX(box) - [code sizeWithAttributes:small].width / 2, NSMaxY(box) - 15) withAttributes:small];
        }
        CGFloat middle = NSMidY(box) - (cell >= 60 ? 5 : 0);
        [f draw:(CGGlyph)cells[i * 2 + 1] with:font at:NSMakePoint(NSMidX(box), middle) in:to ink:ink];
    }
    CFRelease(font);
    if (f->picked >= 0 && f->picked < count) [self bubble:f in:to accent:accent];
}

/// The picked glyph, large, over the cells around it.
- (void)bubble:(AbFont *)f in:(CGContextRef)to accent:(NSColor *)accent {
    CGFloat cell = [f cell], side = MAX(150, cell * 1.6);
    int across = [f across];
    NSRect at = NSMakeRect((f->picked % across + 0.5) * cell - side / 2, f->picked / across * cell - side - 6, side, side);
    if (at.origin.y < self.visibleRect.origin.y + 4) at.origin.y = (f->picked / across + 1) * cell + 6;
    at.origin.x = MAX(6, MIN(self.bounds.size.width - side - 6, at.origin.x));
    NSBezierPath *shape = [NSBezierPath bezierPathWithRoundedRect:at xRadius:12 yRadius:12];
    [NSGraphicsContext saveGraphicsState];
    NSShadow *shadow = [NSShadow new];
    shadow.shadowBlurRadius = 14;
    shadow.shadowColor = [NSColor colorWithWhite:0 alpha:0.35];
    [shadow set];
    [(f->own_back ? f->grid_scroll.backgroundColor : f->dark ? [NSColor colorWithWhite:0.2 alpha:1] : NSColor.whiteColor) setFill];
    [shape fill];
    [NSGraphicsContext restoreGraphicsState];
    [[accent colorWithAlphaComponent:0.6] setStroke];
    [shape stroke];
    CTFontRef big = [f at:side * 0.6];
    [f draw:(CGGlyph)((const uint32_t *)f->shown.bytes)[f->picked * 2 + 1] with:big at:NSMakePoint(NSMidX(at), NSMidY(at)) in:to ink:f->sample.textColor];
    CFRelease(big);
}

- (void)mouseDown:(NSEvent *)event {
    AbFont *f = self.font;
    NSPoint p = [self convertPoint:event.locationInWindow fromView:nil];
    int x = (int)(p.x / [f cell]), i = (int)(p.y / [f cell]) * [f across] + x;
    [self.window makeFirstResponder:self];
    if (x >= [f across] || i >= (int)(f->shown.length / 8) || i == f->picked) {
        f->picked = -1;
        self.needsDisplay = YES;
        return [f changed];
    }
    [f pick:i];
}

- (void)keyDown:(NSEvent *)event {
    AbFont *f = self.font;
    unichar key = event.charactersIgnoringModifiers.length ? [event.charactersIgnoringModifiers characterAtIndex:0] : 0;
    switch (key) {
        case NSLeftArrowFunctionKey: return [f pick:f->picked - 1];
        case NSRightArrowFunctionKey: return [f pick:f->picked + 1];
        case NSUpArrowFunctionKey: return [f pick:f->picked - [f across]];
        case NSDownArrowFunctionKey: return [f pick:f->picked < 0 ? 0 : f->picked + [f across]];
    }
    [self.window.contentView keyDown:event];
}
@end

/// The faces in a file, or NULL when macOS can't read it. `font_new` or `font_drop` takes them.
void *font_read(const uint8_t *bytes, size_t length, int *count) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytes:bytes length:length];
        AbFaces *faces = [AbFaces new];
        faces->all = CFBridgingRelease(CTFontManagerCreateFontDescriptorsFromData((__bridge CFDataRef)data));
        *count = (int)faces->all.count;
        return faces->all.count ? (__bridge_retained void *)faces : NULL;
    }
}

void font_drop(void *faces) {
    AbFaces *gone = (__bridge_transfer AbFaces *)faces;
    (void)gone;
}

/// What a face says about itself: lines of a word, a tab and more fields. The caller frees it.
char *font_about(void *of, int face) {
    @autoreleasepool {
        AbFaces *faces = (__bridge AbFaces *)of;
        CTFontRef font = CTFontCreateWithFontDescriptor((__bridge CTFontDescriptorRef)faces->all[(NSUInteger)face], 100, NULL);
        NSMutableString *out = [NSMutableString new];
        NSString * (^clean)(id) = ^(id s) {
            NSArray *parts = [[s description] componentsSeparatedByCharactersInSet:NSCharacterSet.controlCharacterSet];
            return [parts componentsJoinedByString:@" "];
        };
        NSDictionary *names = @{
            @"name" : (id)kCTFontFullNameKey, @"family" : (id)kCTFontFamilyNameKey, @"style" : (id)kCTFontStyleNameKey, @"version" : (id)kCTFontVersionNameKey,
            @"designer" : (id)kCTFontDesignerNameKey, @"maker" : (id)kCTFontManufacturerNameKey, @"copyright" : (id)kCTFontCopyrightNameKey,
            @"license" : (id)kCTFontLicenseNameKey, @"postscript" : (id)kCTFontPostScriptNameKey, @"about" : (id)kCTFontDescriptionNameKey
        };
        for (NSString *key in names) {
            NSString *value = CFBridgingRelease(CTFontCopyName(font, (__bridge CFStringRef)names[key]));
            if (value.length) [out appendFormat:@"%@\t%@\n", key, clean(value)];
        }
        [out appendFormat:@"glyphs\t%ld\n", CTFontGetGlyphCount(font)];
        for (NSDictionary *axis in (NSArray *)CFBridgingRelease(CTFontCopyVariationAxes(font))) {
            uint32_t tag = [axis[(id)kCTFontVariationAxisIdentifierKey] unsignedIntValue];
            // A font can hide an axis that isn't for people.
            if ([axis[(id)kCTFontVariationAxisHiddenKey] boolValue]) continue;
            [out appendFormat:@"axis\t%u\t%@\t%f\t%f\t%f\n", tag, clean(axis[(id)kCTFontVariationAxisNameKey]), [axis[(id)kCTFontVariationAxisMinimumValueKey] doubleValue],
                 [axis[(id)kCTFontVariationAxisDefaultValueKey] doubleValue], [axis[(id)kCTFontVariationAxisMaximumValueKey] doubleValue]];
        }
        NSMutableSet *had = [NSMutableSet new];
        for (NSDictionary *feature in (NSArray *)CFBridgingRelease(CTFontCopyFeatures(font))) {
            for (NSDictionary *choice in feature[(id)kCTFontFeatureTypeSelectorsKey]) {
                NSString *tag = choice[(id)kCTFontOpenTypeFeatureTag];
                if (tag.length != 4 || [had containsObject:tag]) continue;
                // The value says on or off, and only the first of them is a choice.
                [had addObject:tag];
                [out appendFormat:@"feature\t%@\t%@\t%d\n", clean(tag), clean(choice[(id)kCTFontFeatureSelectorNameKey]), [choice[(id)kCTFontFeatureSelectorDefaultKey] boolValue]];
            }
        }
        CFRelease(font);
        return strdup(out.UTF8String ?: "");
    }
}

static NSScrollView *scroller(NSView *in, NSView *document) {
    NSScrollView *s = [[NSScrollView alloc] initWithFrame:in.bounds];
    s.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    s.hasVerticalScroller = YES;
    s.autohidesScrollers = YES;
    s.documentView = document;
    s.hidden = YES;
    [in addSubview:s];
    return s;
}

/// Puts a font into `holder`.
void *font_new(void *holder, void *faces, Wake wake, void *context) {
    @autoreleasepool {
        AbFont *f = [AbFont new];
        f->in = (__bridge NSView *)holder;
        f->faces = (__bridge_transfer AbFaces *)faces;
        f->wake = wake;
        f->context = context;
        f->size = 48;
        f->picked = -1;
        f->grid = [[AbGrid alloc] initWithFrame:f->in.bounds];
        f->grid.font = f;
        f->grid_scroll = scroller(f->in, f->grid);
        f->sample = [[AbSample alloc] initWithFrame:f->in.bounds];
        f->sample.richText = NO;
        f->sample.allowsUndo = YES;
        f->sample.autoresizingMask = NSViewWidthSizable;
        f->sample.textContainerInset = NSMakeSize(24, 24);
        f->sample.automaticQuoteSubstitutionEnabled = f->sample.automaticSpellingCorrectionEnabled = f->sample.continuousSpellCheckingEnabled = NO;
        f->sample.delegate = f;
        f->sample_scroll = scroller(f->in, f->sample);
        f->grid_scroll.postsFrameChangedNotifications = YES;
        [NSNotificationCenter.defaultCenter addObserver:f selector:@selector(layOut) name:NSViewFrameDidChangeNotification object:f->grid_scroll];
        return (__bridge_retained void *)f;
    }
}

/// Shows a face with values for its axes (pairs of a tag and a value) and with features on or off (pairs of four letters and
/// a digit, such as `smcp1`).
void font_face(void *font, int face, const double *axes, size_t count, const char *features) {
    @autoreleasepool {
        AbFont *f = (__bridge AbFont *)font;
        BOOL other = !f->cells || f->face != face;
        f->face = face;
        NSMutableDictionary *values = [NSMutableDictionary new];
        for (size_t i = 0; i < count; i++) values[@((uint32_t)axes[i * 2])] = @(axes[i * 2 + 1]);
        f->axes = values;
        NSMutableArray *set = [NSMutableArray new];
        for (const char *p = features; strlen(p) >= 5; p += 5) {
            NSString *tag = [[NSString alloc] initWithBytes:p length:4 encoding:NSASCIIStringEncoding];
            if (tag) [set addObject:@{ (id)kCTFontOpenTypeFeatureTag : tag, (id)kCTFontOpenTypeFeatureValue : @(p[4] == '1') }];
        }
        f->features = set;
        [f rebuild];
        if (other) {
            [f readCells];
            [f filter];
        }
        [f setSample];
        f->grid.needsDisplay = YES;
    }
}

void font_show(void *font, bool on, bool grid, bool dark, uint32_t back, uint32_t ink, double size) {
    AbFont *f = (__bridge AbFont *)font;
    BOOL sized = f->size != size;
    f->size = size;
    f->dark = dark;
    f->own_back = back;
    f->own_ink = ink;
    f->grid_scroll.hidden = !on || !grid;
    f->sample_scroll.hidden = !on || grid;
    [f dress];
    if (sized) [f setSample];
    [f layOut];
}

/// Leaves only the characters that `text` names, by itself, as `U+41` or by a part of a name.
void font_find(void *font, const char *text) {
    @autoreleasepool {
        AbFont *f = (__bridge AbFont *)font;
        f->needle = @(text) ?: @"";
        [f filter];
        [f changed];
    }
}

/// Moves the pick in the grid: `l`, `r`, `u` and `d`.
void font_move(void *font, char way) {
    AbFont *f = (__bridge AbFont *)font;
    int by = way == 'l' ? -1 : way == 'r' ? 1 : way == 'u' ? -[f across] : [f across];
    [f pick:f->picked < 0 ? 0 : f->picked + by];
}

void font_state(void *font, FontState *out) {
    @autoreleasepool {
        AbFont *f = (__bridge AbFont *)font;
        memset(out, 0, sizeof *out);
        out->shown = (int)(f->shown.length / 8);
        out->picked = f->picked;
        if (f->picked < 0 || f->picked >= out->shown) return;
        const uint32_t *cell = (const uint32_t *)f->shown.bytes + f->picked * 2;
        out->character = cell[0];
        out->glyph = (int)cell[1];
        NSString *name = character_name(cell[0]) ?: [f glyphName:(CGGlyph)cell[1]] ?: @"";
        strlcpy(out->name, name.UTF8String ?: "", sizeof out->name);
    }
}

/// `context` is not used again after this.
void font_close(void *font) {
    @autoreleasepool {
        AbFont *f = (__bridge_transfer AbFont *)font;
        f->wake = NULL;
        [NSNotificationCenter.defaultCenter removeObserver:f];
        f->sample.delegate = nil;
        [f->grid_scroll removeFromSuperview];
        [f->sample_scroll removeFromSuperview];
    }
}
