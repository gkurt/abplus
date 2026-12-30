// Recognizes text in pictures with Vision, which works on this Mac and needs no network, and reads the facts of a PDF.
// Both block, so they are for worker threads.
#import <AppKit/AppKit.h>
#import <ImageIO/ImageIO.h>
#import <PDFKit/PDFKit.h>
#import <Vision/Vision.h>

/// More pixels only make it slow.
static const CGFloat LARGEST = 6000;

static CGImageRef picture(NSData *data) CF_RETURNS_RETAINED {
    CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
    if (!source) return NULL;
    // Turned the way it is shown.
    CGImageRef image = CGImageSourceCreateThumbnailAtIndex(source, CGImageSourceGetPrimaryImageIndex(source), (__bridge CFDictionaryRef)@{
        (id)kCGImageSourceCreateThumbnailFromImageAlways : @YES,
        (id)kCGImageSourceCreateThumbnailWithTransform : @YES,
        (id)kCGImageSourceThumbnailMaxPixelSize : @(LARGEST),
    });
    CFRelease(source);
    return image;
}

/// The page as it is shown, on white.
static CGImageRef drawn(NSData *data, int number) CF_RETURNS_RETAINED {
    PDFDocument *document = [[PDFDocument alloc] initWithData:data];
    PDFPage *page = number >= 1 && (NSUInteger)number <= document.pageCount ? [document pageAtIndex:number - 1] : nil;
    if (!page) return NULL;
    NSRect box = [page boundsForBox:kPDFDisplayBoxCropBox];
    CGFloat w = box.size.width, h = box.size.height;
    if (page.rotation % 180) { CGFloat t = w; w = h; h = t; }
    if (!(w > 0) || !(h > 0)) return NULL;
    CGFloat scale = MIN(3, LARGEST / MAX(w, h));
    size_t across = MAX(1, (size_t)(w * scale)), down = MAX(1, (size_t)(h * scale));
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef context = CGBitmapContextCreate(NULL, across, down, 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    if (!context) return NULL;
    CGContextSetRGBFillColor(context, 1, 1, 1, 1);
    CGContextFillRect(context, CGRectMake(0, 0, across, down));
    CGContextScaleCTM(context, scale, scale);
    [page drawWithBox:kPDFDisplayBoxCropBox toContext:context];
    CGImageRef image = CGBitmapContextCreateImage(context);
    CGContextRelease(context);
    return image;
}

/// A line for each line of text: its left, top, width and height as parts of the whole, and what it says, with tabs between them.
/// `page` is 0 for a picture, or that of a PDF. Returns NULL when the file can't be read. The caller frees it.
static char *said_on(CGImageRef CF_CONSUMED image) {
    @autoreleasepool {
        if (!image) return NULL;
        VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
        request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
        request.usesLanguageCorrection = YES;
        request.automaticallyDetectsLanguage = YES;
        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
        BOOL done = [handler performRequests:@[ request ] error:nil];
        if (!done) {
            // The accurate way needs a model that macOS sometimes can't load. The fast way needs none, and reads a little worse.
            request = [VNRecognizeTextRequest new];
            request.recognitionLevel = VNRequestTextRecognitionLevelFast;
            done = [handler performRequests:@[ request ] error:nil];
        }
        CGImageRelease(image);
        if (!done) return NULL;
        NSMutableString *out = [NSMutableString new];
        for (VNRecognizedTextObservation *one in request.results) {
            NSString *said = [one topCandidates:1].firstObject.string;
            if (!said.length) continue;
            CGRect r = one.boundingBox;
            said = [[said componentsSeparatedByCharactersInSet:NSCharacterSet.newlineCharacterSet] componentsJoinedByString:@" "];
            [out appendFormat:@"%.5f\t%.5f\t%.5f\t%.5f\t%@\n", r.origin.x, 1 - r.origin.y - r.size.height, r.size.width, r.size.height, said];
        }
        return strdup(out.UTF8String);
    }
}

char *words_find(const uint8_t *bytes, size_t length, int page) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
        return said_on(page > 0 ? drawn(data, page) : picture(data));
    }
}

/// The same for pixels.
char *words_see(const uint8_t *rgba, size_t width, size_t height) {
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef context = CGBitmapContextCreate((void *)rgba, width, height, 8, width * 4, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    // It has a copy of the pixels.
    CGImageRef image = context ? CGBitmapContextCreateImage(context) : NULL;
    CGContextRelease(context);
    return said_on(image);
}

/// A line for each fact, with a tab after its name. The caller frees it.
char *words_pdf(const uint8_t *bytes, size_t length) {
    @autoreleasepool {
        PDFDocument *document = [[PDFDocument alloc] initWithData:[NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO]];
        if (!document) return NULL;
        NSDictionary *about = document.documentAttributes;
        NSDateFormatter *clock = [NSDateFormatter new];
        clock.locale = [NSLocale localeWithLocaleIdentifier:@"en_US_POSIX"];
        clock.dateFormat = @"yyyy-MM-dd HH:mm";
        NSMutableString *out = [NSMutableString new];
        void (^say)(NSString *, id) = ^(NSString *name, id what) {
            if ([what isKindOfClass:NSDate.class]) what = [clock stringFromDate:what];
            if ([what isKindOfClass:NSArray.class]) what = [what componentsJoinedByString:@", "];
            if (![what isKindOfClass:NSString.class] || ![what length]) return;
            what = [[what componentsSeparatedByCharactersInSet:NSCharacterSet.newlineCharacterSet] componentsJoinedByString:@" "];
            [out appendFormat:@"%@\t%@\n", name, what];
        };
        say(@"Title", about[PDFDocumentTitleAttribute]);
        say(@"Subject", about[PDFDocumentSubjectAttribute]);
        say(@"Author", about[PDFDocumentAuthorAttribute]);
        say(@"Keywords", about[PDFDocumentKeywordsAttribute]);
        say(@"Made with", about[PDFDocumentCreatorAttribute]);
        say(@"Written by", about[PDFDocumentProducerAttribute]);
        say(@"Made on", about[PDFDocumentCreationDateAttribute]);
        say(@"Changed on", about[PDFDocumentModificationDateAttribute]);
        if (!document.isLocked) {
            say(@"Pages", [NSString stringWithFormat:@"%lu", (unsigned long)document.pageCount]);
            NSRect box = [[document pageAtIndex:0] boundsForBox:kPDFDisplayBoxCropBox];
            CGFloat w = box.size.width * 25.4 / 72, h = box.size.height * 25.4 / 72;
            if ([document pageAtIndex:0].rotation % 180) { CGFloat t = w; w = h; h = t; }
            if (w > 0 && h > 0) say(@"Size of the first page", [NSString stringWithFormat:@"%.0f × %.0f mm", w, h]);
        }
        say(@"Version", [NSString stringWithFormat:@"PDF %ld.%ld", (long)document.majorVersion, (long)document.minorVersion]);
        if (document.isEncrypted) say(@"Protection", document.isLocked ? @"Needs a password" : @"Encrypted, and opens without a password");
        return strdup(out.UTF8String);
    }
}
