// What macOS's own frameworks write: pictures, PDF, sound, film and the tables of fonts. Everything here blocks, so it is for
// worker threads. Functions return nothing when they are done, or why they are not, which the caller frees.
#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreText/CoreText.h>
#import <ImageIO/ImageIO.h>
#import <PDFKit/PDFKit.h>
#import <stdatomic.h>

/// What the person asked for, and how far it is.
typedef struct {
    /// From 0 to 1.
    double quality;
    /// The longest side in pixels, or 0 to keep it.
    int side;
    /// Leaves out where and with what a picture was taken.
    bool bare;
    const _Atomic bool *stop;
    /// In thousandths.
    _Atomic uint32_t *done;
} Job;

static char *say(NSString *what) { return strdup(what.UTF8String ?: "it did not work"); }
static char *because(NSError *e) { return say(e.localizedDescription ?: @"macOS did not say why"); }
static NSURL *place(const char *path) { return [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil]; }
static bool stopped(const Job *job) { return atomic_load(job->stop); }
static void part(const Job *job, double done) { atomic_store(job->done, (uint32_t)(fmin(fmax(done, 0), 1) * 1000)); }

// Pictures

static CGContextRef canvas(size_t w, size_t h, CGColorSpaceRef space, bool deep, bool clear) {
    CGColorSpaceRef rgb = space && CGColorSpaceGetModel(space) == kCGColorSpaceModelRGB && CGColorSpaceSupportsOutput(space) ? CGColorSpaceRetain(space) : CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGBitmapInfo info = (CGBitmapInfo)(clear ? kCGImageAlphaPremultipliedLast : kCGImageAlphaNoneSkipLast) | (deep ? kCGBitmapByteOrder16Host : 0);
    CGContextRef c = CGBitmapContextCreate(NULL, w, h, deep ? 16 : 8, 0, rgb, info);
    CGColorSpaceRelease(rgb);
    if (c) CGContextSetInterpolationQuality(c, kCGInterpolationHigh);
    if (c && !clear) {
        CGContextSetRGBFillColor(c, 1, 1, 1, 1);
        CGContextFillRect(c, CGRectMake(0, 0, w, h));
    }
    return c;
}

static bool see_through(CGImageRef i) {
    CGImageAlphaInfo a = CGImageGetAlphaInfo(i);
    return a != kCGImageAlphaNone && a != kCGImageAlphaNoneSkipLast && a != kCGImageAlphaNoneSkipFirst;
}

/// An SVG drawn at a size, or at twice its own.
static CGImageRef drawn(NSImage *svg, int side) CF_RETURNS_RETAINED {
    NSSize s = svg.size;
    double most = fmax(s.width, s.height);
    if (!(most > 0) || !isfinite(most)) return NULL;
    double scale = side ? side / most : fmin(2, 16000 / most);
    size_t w = (size_t)fmax(1, round(s.width * scale)), h = (size_t)fmax(1, round(s.height * scale));
    CGContextRef c = canvas(w, h, NULL, false, true);
    if (!c) return NULL;
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:c flipped:NO];
    [svg drawInRect:NSMakeRect(0, 0, w, h) fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1];
    [NSGraphicsContext restoreGraphicsState];
    CGImageRef out = CGBitmapContextCreateImage(c);
    CGContextRelease(c);
    return out;
}

/// A frame the right way up, not larger than `side`.
static CGImageRef frame(CGImageSourceRef from, size_t i, int side) CF_RETURNS_RETAINED {
    NSDictionary *about = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, i, NULL));
    int way = [about[(id)kCGImagePropertyOrientation] intValue];
    int most = MAX([about[(id)kCGImagePropertyPixelWidth] intValue], [about[(id)kCGImagePropertyPixelHeight] intValue]);
    if (way <= 1 && (!side || most <= side)) return CGImageSourceCreateImageAtIndex(from, i, NULL);
    return CGImageSourceCreateThumbnailAtIndex(from, i, (__bridge CFDictionaryRef) @{
        (id)kCGImageSourceCreateThumbnailFromImageAlways : @YES,
        (id)kCGImageSourceCreateThumbnailWithTransform : @YES,
        (id)kCGImageSourceThumbnailMaxPixelSize : @(side ? MIN(side, most) : most),
    });
}

static CGImageRef flat(CGImageRef i) CF_RETURNS_RETAINED {
    if (!see_through(i)) return CGImageRetain(i);
    size_t w = CGImageGetWidth(i), h = CGImageGetHeight(i);
    CGContextRef c = canvas(w, h, CGImageGetColorSpace(i), CGImageGetBitsPerComponent(i) > 8, false);
    if (!c) return NULL;
    CGContextDrawImage(c, CGRectMake(0, 0, w, h), i);
    CGImageRef out = CGBitmapContextCreateImage(c);
    CGContextRelease(c);
    return out;
}

/// In the middle of a square, as icons are.
static CGImageRef square(CGImageRef i, size_t side) CF_RETURNS_RETAINED {
    double w = CGImageGetWidth(i), h = CGImageGetHeight(i), scale = side / fmax(w, h);
    CGContextRef c = canvas(side, side, CGImageGetColorSpace(i), false, true);
    if (!c) return NULL;
    CGContextDrawImage(c, CGRectMake((side - w * scale) / 2, (side - h * scale) / 2, w * scale, h * scale), i);
    CGImageRef out = CGBitmapContextCreateImage(c);
    CGContextRelease(c);
    return out;
}

static NSData *bytes_of(const uint8_t *bytes, size_t length) { return [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO]; }

/// How long a frame of an animation stays.
static double stays(NSDictionary *about) {
    for (NSString *kind in @[ (id)kCGImagePropertyGIFDictionary, (id)kCGImagePropertyPNGDictionary, (id)kCGImagePropertyWebPDictionary, (id)kCGImagePropertyHEICSDictionary ]) {
        NSNumber *n = about[kind][@"UnclampedDelayTime"] ?: about[kind][@"DelayTime"];
        if (n) return n.doubleValue > 0.011 ? n.doubleValue : 0.1;
    }
    return 0;
}

/// Writes a picture as `type`, one of macOS's names. Animations stay animations where the type has them.
char *picture_write(const uint8_t *bytes, size_t length, bool svg, const char *type, const char *out, const Job *job) {
    @autoreleasepool {
        NSData *data = bytes_of(bytes, length);
        NSString *kind = @(type);
        CGImageSourceRef from = NULL;
        CGImageRef only = NULL;
        size_t count = 1;
        if (svg) {
            NSImage *image = [[NSImage alloc] initWithData:data];
            only = image ? drawn(image, job->side) : NULL;
            if (!only) return say(@"macOS can't draw this SVG");
        } else {
            from = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
            count = from ? CGImageSourceGetCount(from) : 0;
            if (!count) {
                if (from) CFRelease(from);
                return say(@"macOS can't read this picture");
            }
        }
        bool gif = [kind isEqual:@"com.compuserve.gif"], png = [kind isEqual:@"public.png"], tiff = [kind isEqual:@"public.tiff"];
        bool ico = [kind isEqual:@"com.microsoft.ico"], icns = [kind isEqual:@"com.apple.icns"];
        bool opaque = [@[ @"public.jpeg", @"com.microsoft.bmp", @"public.pbm" ] containsObject:kind];
        NSString *is = from ? (__bridge NSString *)CGImageSourceGetType(from) : @"";
        bool moves = count > 1 && [@[ @"com.compuserve.gif", @"public.png", @"org.webmproject.webp", @"public.webp", @"public.heics" ] containsObject:is];
        // An icon has the same picture in many sizes, and a photo can have others beside it.
        bool pages = count > 1 && [is isEqual:@"public.tiff"];
        size_t all = (moves && (gif || png)) || (pages && tiff) ? count : 1, main = from && !moves && !pages ? CGImageSourceGetPrimaryImageIndex(from) : 0;
        if (from && [@[ @"com.microsoft.ico", @"com.apple.icns" ] containsObject:is]) {
            int best = 0;
            for (size_t i = 0; i < count; i++) {
                NSDictionary *a = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, i, NULL));
                int w = [a[(id)kCGImagePropertyPixelWidth] intValue];
                if (w > best) best = w, main = i;
            }
        }
        NSArray *sizes = ico ? @[ @16, @32, @48, @64, @128, @256 ] : icns ? @[ @16, @32, @128, @256, @512, @1024 ] : nil;
        CGImageDestinationRef to = CGImageDestinationCreateWithURL((__bridge CFURLRef)place(out), (__bridge CFStringRef)kind, sizes ? sizes.count : all, NULL);
        if (!to) {
            if (from) CFRelease(from);
            CGImageRelease(only);
            return say(@"macOS can't write this type of picture");
        }
        if (moves && all > 1) {
            NSString *own = (id)(gif ? kCGImagePropertyGIFDictionary : kCGImagePropertyPNGDictionary);
            CGImageDestinationSetProperties(to, (__bridge CFDictionaryRef) @{ own : @{ (id)kCGImagePropertyGIFLoopCount : @0 } });
        }
        size_t added = 0;
        for (size_t i = 0; i < all && !stopped(job); i++) {
            @autoreleasepool {
                size_t at = all > 1 ? i : main;
                CGImageRef image = only ? CGImageRetain(only) : frame(from, at, sizes ? 0 : job->side);
                if (!image) continue;
                if (sizes) {
                    for (NSNumber *s in sizes) {
                        // Larger than the picture would only be blurred, but one size there has to be.
                        if (s.intValue > (int)MAX(CGImageGetWidth(image), CGImageGetHeight(image)) && s != sizes[0]) continue;
                        CGImageRef icon = square(image, s.unsignedLongValue);
                        if (icon) CGImageDestinationAddImage(to, icon, NULL), added++;
                        CGImageRelease(icon);
                    }
                    CGImageRelease(image);
                    continue;
                }
                NSDictionary *about = from ? CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, at, NULL)) : @{};
                NSMutableDictionary *with = [NSMutableDictionary dictionaryWithObject:@(job->quality) forKey:(id)kCGImageDestinationLossyCompressionQuality];
                if (!job->bare) {
                    for (NSString *key in @[ (id)kCGImagePropertyExifDictionary, (id)kCGImagePropertyGPSDictionary, (id)kCGImagePropertyIPTCDictionary, (id)kCGImagePropertyTIFFDictionary ]) {
                        NSMutableDictionary *d = [about[key] mutableCopy];
                        // The picture is upright now.
                        [d removeObjectForKey:(id)kCGImagePropertyTIFFOrientation];
                        [d removeObjectForKey:(id)kCGImagePropertyTIFFCompression];
                        [d removeObjectForKey:(id)kCGImagePropertyExifPixelXDimension];
                        [d removeObjectForKey:(id)kCGImagePropertyExifPixelYDimension];
                        if (d.count) with[key] = d;
                    }
                }
                for (NSString *key in @[ (id)kCGImagePropertyDPIWidth, (id)kCGImagePropertyDPIHeight ]) if (about[key]) with[key] = about[key];
                if (tiff) {
                    NSMutableDictionary *d = [with[(id)kCGImagePropertyTIFFDictionary] mutableCopy] ?: [NSMutableDictionary new];
                    d[(id)kCGImagePropertyTIFFCompression] = @5;
                    with[(id)kCGImagePropertyTIFFDictionary] = d;
                }
                if (moves && all > 1) with[(id)(gif ? kCGImagePropertyGIFDictionary : kCGImagePropertyPNGDictionary)] = @{ @"DelayTime" : @(stays(about)), @"UnclampedDelayTime" : @(stays(about)) };
                CGImageRef last = opaque ? flat(image) : CGImageRetain(image);
                if (last) CGImageDestinationAddImage(to, last, (__bridge CFDictionaryRef)with), added++;
                CGImageRelease(last);
                CGImageRelease(image);
                part(job, (double)i / all);
            }
        }
        bool ok = added && !stopped(job) && CGImageDestinationFinalize(to);
        CFRelease(to);
        if (from) CFRelease(from);
        CGImageRelease(only);
        return ok ? NULL : say(stopped(job) ? @"Stopped" : @"macOS can't write this picture as that type");
    }
}

/// The picture as bytes of red, green, blue and alpha, not multiplied. The caller frees them.
uint8_t *picture_pixels(const uint8_t *bytes, size_t length, bool svg, int side, uint32_t *width, uint32_t *height) {
    @autoreleasepool {
        CGImageRef image = NULL;
        if (svg) {
            NSImage *n = [[NSImage alloc] initWithData:bytes_of(bytes, length)];
            image = n ? drawn(n, side) : NULL;
        } else {
            CGImageSourceRef from = CGImageSourceCreateWithData((__bridge CFDataRef)bytes_of(bytes, length), NULL);
            if (from && CGImageSourceGetCount(from)) image = frame(from, CGImageSourceGetPrimaryImageIndex(from), side);
            if (from) CFRelease(from);
        }
        if (!image) return NULL;
        size_t w = CGImageGetWidth(image), h = CGImageGetHeight(image);
        uint8_t *out = calloc(h, w * 4);
        CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef c = out ? CGBitmapContextCreate(out, w, h, 8, w * 4, rgb, (CGBitmapInfo)kCGImageAlphaPremultipliedLast) : NULL;
        CGColorSpaceRelease(rgb);
        if (c) CGContextDrawImage(c, CGRectMake(0, 0, w, h), image);
        CGContextRelease(c);
        CGImageRelease(image);
        if (!c) {
            free(out);
            return NULL;
        }
        for (size_t i = 0; i < w * h; i++) {
            uint8_t *p = out + i * 4;
            if (p[3] && p[3] < 255) for (int k = 0; k < 3; k++) p[k] = (uint8_t)MIN(255, (p[k] * 255 + p[3] / 2) / p[3]);
        }
        *width = (uint32_t)w;
        *height = (uint32_t)h;
        return out;
    }
}

bool picture_about(const uint8_t *bytes, size_t length, uint32_t *width, uint32_t *height) {
    @autoreleasepool {
        CGImageSourceRef from = CGImageSourceCreateWithData((__bridge CFDataRef)bytes_of(bytes, length), NULL);
        NSDictionary *about = from && CGImageSourceGetCount(from) ? CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, 0, NULL)) : nil;
        if (from) CFRelease(from);
        *width = [about[(id)kCGImagePropertyPixelWidth] unsignedIntValue];
        *height = [about[(id)kCGImagePropertyPixelHeight] unsignedIntValue];
        return *width && *height;
    }
}

// PDF

/// A PDF with a page for each picture in the file.
char *pdf_from_picture(const uint8_t *bytes, size_t length, bool svg, const char *out, const Job *job) {
    @autoreleasepool {
        NSData *data = bytes_of(bytes, length);
        CGContextRef pdf = CGPDFContextCreateWithURL((__bridge CFURLRef)place(out), NULL, NULL);
        if (!pdf) return say(@"The PDF can't be written");
        int pages = 0;
        if (svg) {
            NSImage *image = [[NSImage alloc] initWithData:data];
            NSSize s = image.size;
            if (s.width > 0 && s.height > 0) {
                CGRect box = CGRectMake(0, 0, s.width, s.height);
                CGContextBeginPage(pdf, &box);
                [NSGraphicsContext saveGraphicsState];
                NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:pdf flipped:NO];
                [image drawInRect:box fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1];
                [NSGraphicsContext restoreGraphicsState];
                CGContextEndPage(pdf);
                pages++;
            }
        } else {
            CGImageSourceRef from = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
            size_t count = from ? CGImageSourceGetCount(from) : 0;
            // Only a TIFF has pages. Others have frames, or sizes of the same picture.
            if (count > 1 && ![(__bridge NSString *)CGImageSourceGetType(from) isEqual:@"public.tiff"]) count = 1;
            for (size_t i = 0; i < count && !stopped(job); i++) {
                @autoreleasepool {
                    CGImageRef image = frame(from, count > 1 ? i : CGImageSourceGetPrimaryImageIndex(from), job->side);
                    if (!image) continue;
                    NSDictionary *about = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, i, NULL));
                    double dpi = [about[(id)kCGImagePropertyDPIWidth] doubleValue], w = CGImageGetWidth(image), h = CGImageGetHeight(image);
                    double scale = 72 / (dpi >= 72 && dpi <= 2400 ? dpi : 72);
                    // Readers stop at this size.
                    scale = fmin(scale, 14000 / fmax(w, h));
                    CGRect box = CGRectMake(0, 0, w * scale, h * scale);
                    CGContextBeginPage(pdf, &box);
                    CGContextDrawImage(pdf, box, image);
                    CGContextEndPage(pdf);
                    CGImageRelease(image);
                    pages++;
                    part(job, (double)i / count);
                }
            }
            if (from) CFRelease(from);
        }
        CGPDFContextClose(pdf);
        CGContextRelease(pdf);
        return pages ? NULL : say(@"macOS can't read this picture");
    }
}

static PDFDocument *open_pdf(const uint8_t *bytes, size_t length, char **why) {
    PDFDocument *d = [[PDFDocument alloc] initWithData:[NSData dataWithBytes:bytes length:length]];
    if (!d) *why = say(@"This PDF is damaged");
    else if (d.isLocked) *why = say(@"This PDF needs a password, so it can't be converted");
    return *why ? nil : d;
}

/// Writes each page as a picture. `out` has a `%d` for its number.
char *pdf_pictures(const uint8_t *bytes, size_t length, const char *type, const char *out, int *count, const Job *job) {
    @autoreleasepool {
        char *why = NULL;
        PDFDocument *d = open_pdf(bytes, length, &why);
        if (!d) return why;
        *count = 0;
        for (NSUInteger i = 0; i < d.pageCount; i++) {
            @autoreleasepool {
                if (stopped(job)) return say(@"Stopped");
                PDFPage *page = [d pageAtIndex:i];
                NSRect box = [page boundsForBox:kPDFDisplayBoxCropBox];
                bool side = page.rotation % 180 != 0;
                double w = side ? box.size.height : box.size.width, h = side ? box.size.width : box.size.height;
                double scale = job->side ? job->side / fmax(w, h) : fmin(2, 12000 / fmax(w, h));
                CGContextRef c = canvas((size_t)fmax(1, round(w * scale)), (size_t)fmax(1, round(h * scale)), NULL, false, false);
                if (!c) return say(@"A page is too large");
                CGContextScaleCTM(c, scale, scale);
                [page drawWithBox:kPDFDisplayBoxCropBox toContext:c];
                CGImageRef image = CGBitmapContextCreateImage(c);
                CGContextRelease(c);
                NSURL *to = [NSURL fileURLWithPath:[@(out) stringByReplacingOccurrencesOfString:@"%d" withString:[NSString stringWithFormat:@"%0*lu", d.pageCount > 99 ? 3 : d.pageCount > 9 ? 2 : 1, i + 1]]];
                CGImageDestinationRef file = CGImageDestinationCreateWithURL((__bridge CFURLRef)to, (__bridge CFStringRef) @(type), 1, NULL);
                if (file) CGImageDestinationAddImage(file, image, (__bridge CFDictionaryRef) @{ (id)kCGImageDestinationLossyCompressionQuality : @(job->quality), (id)kCGImagePropertyDPIWidth : @(72 * scale), (id)kCGImagePropertyDPIHeight : @(72 * scale) });
                bool ok = file && CGImageDestinationFinalize(file);
                if (file) CFRelease(file);
                CGImageRelease(image);
                if (!ok) return say(@"macOS can't write this type of picture");
                (*count)++;
                part(job, (double)(i + 1) / d.pageCount);
            }
        }
        return NULL;
    }
}

/// The words of a PDF, or with `rich` as RTF with their fonts.
char *pdf_words(const uint8_t *bytes, size_t length, bool rich, const char *out, const Job *job) {
    @autoreleasepool {
        char *why = NULL;
        PDFDocument *d = open_pdf(bytes, length, &why);
        if (!d) return why;
        NSMutableAttributedString *all = [NSMutableAttributedString new];
        for (NSUInteger i = 0; i < d.pageCount; i++) {
            @autoreleasepool {
                if (stopped(job)) return say(@"Stopped");
                PDFPage *page = [d pageAtIndex:i];
                if (all.length) [all appendAttributedString:[[NSAttributedString alloc] initWithString:rich ? @"\f" : @"\n\n"]];
                if (rich && page.attributedString) [all appendAttributedString:page.attributedString];
                else if (page.string) [all appendAttributedString:[[NSAttributedString alloc] initWithString:page.string]];
                part(job, (double)(i + 1) / d.pageCount);
            }
        }
        if (![all.string stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length) return say(@"This PDF has no text, only pictures of it");
        NSError *e = nil;
        NSData *data = rich ? [all RTFFromRange:NSMakeRange(0, all.length) documentAttributes:@{ NSDocumentTypeDocumentAttribute : NSRTFTextDocumentType }] : [all.string dataUsingEncoding:NSUTF8StringEncoding];
        return [data writeToURL:place(out) options:0 error:&e] ? NULL : because(e);
    }
}

/// Hands over the text of each page, until `each` says no.
char *pdf_each(const uint8_t *bytes, size_t length, void *to, bool (*each)(void *to, uint32_t page, const char *text)) {
    @autoreleasepool {
        char *why = NULL;
        PDFDocument *d = open_pdf(bytes, length, &why);
        if (!d) return why;
        for (NSUInteger i = 0; i < d.pageCount; i++) {
            @autoreleasepool {
                if (!each(to, (uint32_t)i + 1, [d pageAtIndex:i].string.UTF8String ?: "")) return NULL;
            }
        }
        return NULL;
    }
}

char *pdf_join(const char *const *files, size_t count, const char *out) {
    @autoreleasepool {
        PDFDocument *all = [PDFDocument new];
        for (size_t i = 0; i < count; i++) {
            PDFDocument *d = [[PDFDocument alloc] initWithURL:place(files[i])];
            if (!d || d.isLocked) return say([NSString stringWithFormat:@"%@ can't be added", place(files[i]).lastPathComponent]);
            for (NSUInteger p = 0; p < d.pageCount; p++) [all insertPage:[d pageAtIndex:p] atIndex:all.pageCount];
        }
        return [all writeToURL:place(out)] ? NULL : say(@"The PDF can't be written");
    }
}

// Fonts

static uint32_t sum(const uint8_t *b, size_t n) {
    uint32_t s = 0;
    for (size_t i = 0; i < n; i++) s += (uint32_t)b[i] << (24 - 8 * (i & 3));
    return s;
}

static void put32(uint8_t *b, uint32_t v) { for (int i = 0; i < 4; i++) b[i] = (uint8_t)(v >> (24 - 8 * i)); }
static void put16(uint8_t *b, uint32_t v) { b[0] = (uint8_t)(v >> 8); b[1] = (uint8_t)v; }

/// A face of a font as a plain TrueType or OpenType file, whatever it was packed in. The caller frees it.
uint8_t *font_plain(const uint8_t *bytes, size_t length, int face, size_t *size) {
    @autoreleasepool {
        NSArray *all = CFBridgingRelease(CTFontManagerCreateFontDescriptorsFromData((__bridge CFDataRef)[NSData dataWithBytes:bytes length:length]));
        if (face >= (int)all.count) return NULL;
        CTFontRef font = CTFontCreateWithFontDescriptor((__bridge CTFontDescriptorRef)all[face], 12, NULL);
        CFArrayRef raw = CTFontCopyAvailableTables(font, kCTFontTableOptionNoOptions);
        NSMutableDictionary<NSNumber *, NSData *> *tables = [NSMutableDictionary new];
        for (CFIndex i = 0; raw && i < CFArrayGetCount(raw); i++) {
            CTFontTableTag tag = (CTFontTableTag)(uintptr_t)CFArrayGetValueAtIndex(raw, i);
            NSData *t = CFBridgingRelease(CTFontCopyTable(font, tag, kCTFontTableOptionNoOptions));
            // A signature no longer fits the file.
            if (t && tag != 'DSIG') tables[@(tag)] = t;
        }
        if (raw) CFRelease(raw);
        CFRelease(font);
        if (!tables[@((uint32_t)'head')] || tables[@((uint32_t)'head')].length < 54) return NULL;
        NSArray<NSNumber *> *tags = [tables.allKeys sortedArrayUsingSelector:@selector(compare:)];
        size_t n = tags.count, at = 12 + 16 * n, total = at;
        for (NSNumber *t in tags) total += (tables[t].length + 3) & ~3ul;
        uint8_t *out = calloc(1, total);
        put32(out, tables[@((uint32_t)'CFF ')] || tables[@((uint32_t)'CFF2')] ? 'OTTO' : 0x00010000);
        int log = 0;
        while ((2u << log) <= n) log++;
        put16(out + 4, (uint32_t)n);
        put16(out + 6, 16u << log);
        put16(out + 8, (uint32_t)log);
        put16(out + 10, (uint32_t)(n * 16 - (16u << log)));
        size_t head = 0;
        for (size_t i = 0; i < n; i++) {
            NSData *t = tables[tags[i]];
            memcpy(out + at, t.bytes, t.length);
            if (tags[i].unsignedIntValue == 'head') {
                head = at;
                put32(out + at + 8, 0);
            }
            uint8_t *e = out + 12 + 16 * i;
            put32(e, tags[i].unsignedIntValue);
            put32(e + 4, sum(out + at, t.length));
            put32(e + 8, (uint32_t)at);
            put32(e + 12, (uint32_t)t.length);
            at += (t.length + 3) & ~3ul;
        }
        put32(out + head + 8, 0xB1B0AFBAu - sum(out, total));
        *size = total;
        return out;
    }
}

// Sound

static AVURLAsset *open_film(const char *path) {
    // Nothing that points to other files or sites makes us fetch them.
    return [AVURLAsset URLAssetWithURL:place(path) options:@{ AVURLAssetReferenceRestrictionsKey : @(AVAssetReferenceRestrictionForbidAll) }];
}

static AVAssetTrack *first(AVURLAsset *asset, AVMediaType type) {
    __block AVAssetTrack *found = nil;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    [asset loadTracksWithMediaType:type completionHandler:^(NSArray<AVAssetTrack *> *tracks, NSError *error) {
        found = tracks.firstObject;
        dispatch_semaphore_signal(done);
    }];
    return dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_SEC)) ? nil : found;
}

/// `kind` is `w` for WAV, `a` for AIFF, `f` for FLAC, `m` for AAC and `l` for Apple Lossless.
char *sound_write(const char *path, char kind, const char *out, const Job *job) {
    @autoreleasepool {
        ExtAudioFileRef in = NULL, to = NULL;
        AudioStreamBasicDescription was = { 0 };
        UInt32 size = sizeof was;
        AVAssetReader *reader = nil;
        AVAssetReaderTrackOutput *track = nil;
        double seconds = 0;
        SInt64 frames = 0, read = 0;
        if (ExtAudioFileOpenURL((__bridge CFURLRef)place(path), &in) == noErr) {
            ExtAudioFileGetProperty(in, kExtAudioFileProperty_FileDataFormat, &size, &was);
            size = sizeof frames;
            ExtAudioFileGetProperty(in, kExtAudioFileProperty_FileLengthFrames, &size, &frames);
        } else {
            AVURLAsset *asset = open_film(path);
            AVAssetTrack *t = first(asset, AVMediaTypeAudio);
            CMFormatDescriptionRef f = (__bridge CMFormatDescriptionRef)t.formatDescriptions.firstObject;
            const AudioStreamBasicDescription *d = f ? CMAudioFormatDescriptionGetStreamBasicDescription(f) : NULL;
            if (!d) return say(@"There is no sound in it that macOS can read");
            was = *d;
            seconds = CMTimeGetSeconds(asset.duration);
            reader = [AVAssetReader assetReaderWithAsset:asset error:nil];
            track = [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:t outputSettings:@{
                AVFormatIDKey : @(kAudioFormatLinearPCM), AVLinearPCMBitDepthKey : @32, AVLinearPCMIsFloatKey : @YES, AVLinearPCMIsBigEndianKey : @NO,
                AVLinearPCMIsNonInterleaved : @NO, AVNumberOfChannelsKey : @(MIN(was.mChannelsPerFrame ?: 2, 2)),
            }];
            if (![reader canAddOutput:track]) return say(@"macOS can't read its sound");
            [reader addOutput:track];
            if (![reader startReading]) return because(reader.error);
        }
        UInt32 channels = MIN(was.mChannelsPerFrame ?: 2, 2);
        double rate = was.mSampleRate > 0 ? was.mSampleRate : 44100;
        // AAC goes up to this.
        double target = kind == 'm' ? fmin(rate, 48000) : rate;
        AudioStreamBasicDescription client = { rate, kAudioFormatLinearPCM, kAudioFormatFlagsNativeFloatPacked, 4 * channels, 1, 4 * channels, channels, 32, 0 };
        AudioStreamBasicDescription next = { .mSampleRate = target, .mChannelsPerFrame = channels };
        bool deep = was.mBitsPerChannel > 16 || (was.mFormatID == kAudioFormatAppleLossless && was.mFormatFlags > 1) || (was.mFormatID == kAudioFormatFLAC && was.mFormatFlags > 1);
        AudioFileTypeID type = kind == 'w' ? kAudioFileWAVEType : kind == 'a' ? kAudioFileAIFFType : kind == 'f' ? kAudioFileFLACType : kAudioFileM4AType;
        if (kind == 'w' || kind == 'a') {
            UInt32 bits = deep ? 24 : 16;
            next = (AudioStreamBasicDescription){ target, kAudioFormatLinearPCM, kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked | (kind == 'a' ? kAudioFormatFlagIsBigEndian : 0), bits / 8 * channels, 1, bits / 8 * channels, channels, bits, 0 };
        } else {
            next.mFormatID = kind == 'f' ? kAudioFormatFLAC : kind == 'l' ? kAudioFormatAppleLossless : kAudioFormatMPEG4AAC;
            if (kind != 'm') next.mFormatFlags = deep ? kAppleLosslessFormatFlag_24BitSourceData : kAppleLosslessFormatFlag_16BitSourceData;
            size = sizeof next;
            AudioFormatGetProperty(kAudioFormatProperty_FormatInfo, 0, NULL, &size, &next);
        }
        OSStatus s = ExtAudioFileCreateWithURL((__bridge CFURLRef)place(out), type, &next, NULL, kAudioFileFlags_EraseFile, &to);
        if (!s) s = ExtAudioFileSetProperty(to, kExtAudioFileProperty_ClientDataFormat, sizeof client, &client);
        if (!s && in) s = ExtAudioFileSetProperty(in, kExtAudioFileProperty_ClientDataFormat, sizeof client, &client);
        if (!s && kind == 'm') {
            AudioConverterRef converter = NULL;
            size = sizeof converter;
            UInt32 speed = (UInt32)((64 + 192 * job->quality) * 1000) / (channels == 1 ? 2 : 1);
            if (!ExtAudioFileGetProperty(to, kExtAudioFileProperty_AudioConverter, &size, &converter) && converter) {
                AudioConverterSetProperty(converter, kAudioConverterEncodeBitRate, sizeof speed, &speed);
                CFArrayRef none = NULL;
                ExtAudioFileSetProperty(to, kExtAudioFileProperty_ConverterConfig, sizeof none, &none);
            }
        }
        char *why = NULL;
        const UInt32 step = 32768;
        float *room = malloc(step * 4 * channels);
        while (!s && !why) {
            if (stopped(job)) {
                why = say(@"Stopped");
                break;
            }
            @autoreleasepool {
                if (in) {
                    AudioBufferList list = { 1, { { channels, step * 4 * channels, room } } };
                    UInt32 count = step;
                    s = ExtAudioFileRead(in, &count, &list);
                    if (s || !count) break;
                    s = ExtAudioFileWrite(to, count, &list);
                    read += count;
                    if (frames > 0) part(job, (double)read / frames);
                    continue;
                }
                CMSampleBufferRef piece = [track copyNextSampleBuffer];
                if (!piece) break;
                CMBlockBufferRef block = CMSampleBufferGetDataBuffer(piece);
                size_t length = block ? CMBlockBufferGetDataLength(block) : 0;
                for (size_t at = 0; at < length && !s;) {
                    size_t here = MIN(length - at, (size_t)step * 4 * channels);
                    if (CMBlockBufferCopyDataBytes(block, at, here, room)) break;
                    AudioBufferList list = { 1, { { channels, (UInt32)here, room } } };
                    s = ExtAudioFileWrite(to, (UInt32)(here / (4 * channels)), &list);
                    at += here;
                }
                if (seconds > 0) part(job, CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(piece)) / seconds);
                CFRelease(piece);
            }
        }
        free(room);
        if (!why && reader.status == AVAssetReaderStatusFailed) why = because(reader.error);
        if (in) ExtAudioFileDispose(in);
        OSStatus end = to ? ExtAudioFileDispose(to) : noErr;
        if (!why && (s || end)) why = say([NSString stringWithFormat:@"macOS can't write this sound (%d)", (int)(s ?: end)]);
        return why;
    }
}

// Film

static uint32_t coded(AVAssetTrack *t) {
    CMFormatDescriptionRef f = (__bridge CMFormatDescriptionRef)t.formatDescriptions.firstObject;
    return f ? CMFormatDescriptionGetMediaSubType(f) : 0;
}

/// Writes MP4, or a QuickTime film with `mov`. What the new file can hold is copied as it is, unless a size is asked for.
/// `copied` says whether it was.
char *film_write(const char *path, bool mov, bool hevc, const char *out, bool *copied, const Job *job) {
    @autoreleasepool {
        AVURLAsset *asset = open_film(path);
        AVAssetTrack *video = first(asset, AVMediaTypeVideo), *sound = first(asset, AVMediaTypeAudio);
        if (!video) return say(@"There is no film in it that macOS can read");
        uint32_t v = coded(video), a = coded(sound);
        bool is_hevc = v == 'hvc1' || v == 'hev1' || v == 'dvh1';
        bool fits = (v == 'avc1' || is_hevc) && (!sound || a == 'aac ' || a == 'mp4a' || a == 'ac-3' || a == 'ec-3' || (mov && (a == 'lpcm' || a == 'alac' || a == 'sowt' || a == 'twos')));
        bool same = fits && !job->side && (!hevc || is_hevc);
        NSString *sized = !job->side ? (hevc ? AVAssetExportPresetHEVCHighestQuality : AVAssetExportPresetHighestQuality)
            : job->side <= 640 ? AVAssetExportPreset640x480
            : job->side <= 1280 ? AVAssetExportPreset1280x720
            : job->side <= 1920 ? (hevc ? AVAssetExportPresetHEVC1920x1080 : AVAssetExportPreset1920x1080)
                                : (hevc ? AVAssetExportPresetHEVC3840x2160 : AVAssetExportPreset3840x2160);
        char *why = NULL;
        for (NSString *preset in same ? @[ AVAssetExportPresetPassthrough, sized ] : @[ sized ]) {
            free(why);
            why = NULL;
            [NSFileManager.defaultManager removeItemAtURL:place(out) error:nil];
            AVAssetExportSession *session = [AVAssetExportSession exportSessionWithAsset:asset presetName:preset];
            if (!session) {
                why = say(@"macOS can't convert this film");
                continue;
            }
            session.outputURL = place(out);
            session.outputFileType = mov ? AVFileTypeQuickTimeMovie : AVFileTypeMPEG4;
            session.shouldOptimizeForNetworkUse = YES;
            if (job->bare) session.metadataItemFilter = AVMetadataItemFilter.metadataItemFilterForSharing;
            if (![session.supportedFileTypes containsObject:session.outputFileType]) {
                why = say(@"macOS can't put this film in that type of file");
                continue;
            }
            dispatch_semaphore_t done = dispatch_semaphore_create(0);
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
            [session exportAsynchronouslyWithCompletionHandler:^{ dispatch_semaphore_signal(done); }];
            while (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC))) {
                part(job, session.progress);
                if (stopped(job)) [session cancelExport];
            }
            if (stopped(job)) return say(@"Stopped");
            if (session.status == AVAssetExportSessionStatusCompleted) {
                *copied = preset == AVAssetExportPresetPassthrough;
                return NULL;
            }
            why = because(session.error);
#pragma clang diagnostic pop
        }
        return why;
    }
}

/// The film as an animated picture, without its sound. `cut` says whether its end is missing.
char *film_gif(const char *path, const char *out, bool *cut, const Job *job) {
    @autoreleasepool {
        AVURLAsset *asset = open_film(path);
        AVAssetTrack *video = first(asset, AVMediaTypeVideo);
        double seconds = CMTimeGetSeconds(asset.duration);
        if (!video || !(seconds > 0)) return say(@"There is no film in it that macOS can read");
        double rate = fmin(video.nominalFrameRate > 0 ? video.nominalFrameRate : 12, 12.5);
        // All of the pictures are in memory until the end.
        size_t count = (size_t)fmax(1, ceil(seconds * rate)), most = 750;
        *cut = count > most;
        count = MIN(count, most);
        AVAssetImageGenerator *from = [AVAssetImageGenerator assetImageGeneratorWithAsset:asset];
        from.appliesPreferredTrackTransform = YES;
        from.requestedTimeToleranceBefore = from.requestedTimeToleranceAfter = CMTimeMakeWithSeconds(0.5 / rate, 600);
        int side = job->side ?: 480;
        from.maximumSize = CGSizeMake(side, side);
        CGImageDestinationRef to = CGImageDestinationCreateWithURL((__bridge CFURLRef)place(out), CFSTR("com.compuserve.gif"), count, NULL);
        if (!to) return say(@"The picture can't be written");
        CGImageDestinationSetProperties(to, (__bridge CFDictionaryRef) @{ (id)kCGImagePropertyGIFDictionary : @{ (id)kCGImagePropertyGIFLoopCount : @0 } });
        size_t added = 0;
        for (size_t i = 0; i < count && !stopped(job); i++) {
            @autoreleasepool {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
                CGImageRef image = [from copyCGImageAtTime:CMTimeMakeWithSeconds(i / rate, 600) actualTime:NULL error:nil];
#pragma clang diagnostic pop
                if (!image) continue;
                CGImageDestinationAddImage(to, image, (__bridge CFDictionaryRef) @{ (id)kCGImagePropertyGIFDictionary : @{ (id)kCGImagePropertyGIFDelayTime : @(1 / rate), (id)kCGImagePropertyGIFUnclampedDelayTime : @(1 / rate) } });
                CGImageRelease(image);
                added++;
                part(job, (double)i / count);
            }
        }
        bool ok = added && !stopped(job) && CGImageDestinationFinalize(to);
        CFRelease(to);
        return ok ? NULL : say(stopped(job) ? @"Stopped" : @"macOS can't read the pictures of this film");
    }
}
