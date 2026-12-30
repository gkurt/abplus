// Files on the clipboard, copies of files, and small pictures of what is in them.
#import <AppKit/AppKit.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>

bool ab_alt_down(void) {
    return CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState) & kCGEventFlagMaskAlternate;
}

// Puts a file on the clipboard as Finder does. Returns the number of this change.
long ab_copy_files(const char *const *paths, size_t count) {
    @autoreleasepool {
        NSMutableArray *urls = [NSMutableArray array];
        for (size_t i = 0; i < count; i++) [urls addObject:[NSURL fileURLWithFileSystemRepresentation:paths[i] isDirectory:NO relativeToURL:nil]];
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        [board clearContents];
        [board writeObjects:urls];
        return board.changeCount;
    }
}

long ab_clipboard_change(void) {
    return NSPasteboard.generalPasteboard.changeCount;
}

// How many files are on the clipboard. This can be seen without macOS asking the person.
long ab_clipboard_count(void) {
    @autoreleasepool {
        long n = 0;
        for (NSPasteboardItem *item in NSPasteboard.generalPasteboard.pasteboardItems) n += [item.types containsObject:NSPasteboardTypeFileURL];
        return n;
    }
}

// The files on the clipboard, each ended by a zero byte, for the caller to free. Without `ask` this gives nothing when macOS
// would ask the person.
char *ab_clipboard_files(bool ask, size_t *length) {
    @autoreleasepool {
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        *length = 0;
        if (!ask) {
            if (@available(macOS 15.4, *)) {
                if (board.accessBehavior != NSPasteboardAccessBehaviorAlwaysAllow) return NULL;
            }
        }
        NSMutableData *out = [NSMutableData data];
        for (NSPasteboardItem *item in board.pasteboardItems) {
            NSString *text = [item stringForType:NSPasteboardTypeFileURL];
            NSURL *url = text ? [NSURL URLWithString:text].filePathURL : nil;
            const char *path = url.path.length ? url.fileSystemRepresentation : NULL;
            if (path) [out appendBytes:path length:strlen(path) + 1];
        }
        char *bytes = malloc(out.length + 1);
        if (!bytes) return NULL;
        memcpy(bytes, out.bytes, out.length);
        *length = out.length;
        return bytes;
    }
}

// Copies a file or a folder with all it holds. Returns why it can't, for the caller to free.
char *ab_copy_to(const char *from, const char *to) {
    @autoreleasepool {
        NSError *error = nil;
        NSFileManager *files = [NSFileManager new];
        NSString *a = [files stringWithFileSystemRepresentation:from length:strlen(from)];
        NSString *b = [files stringWithFileSystemRepresentation:to length:strlen(to)];
        if ([files copyItemAtPath:a toPath:b error:&error]) return NULL;
        return strdup(error.localizedDescription.UTF8String ?: "unknown error");
    }
}

// Draws what is in a file into at most `side` x `side` RGBA pixels. Waits for macOS, so a worker calls it.
bool ab_thumbnail(const char *path, size_t side, uint8_t *rgba, size_t *width, size_t *height) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        QLThumbnailGenerationRequest *ask =
            [[QLThumbnailGenerationRequest alloc] initWithFileAtURL:url
                                                               size:CGSizeMake(side, side)
                                                              scale:1
                                                representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block CGImageRef image = NULL;
        QLThumbnailGenerator *maker = QLThumbnailGenerator.sharedGenerator;
        [maker generateBestRepresentationForRequest:ask
                                  completionHandler:^(QLThumbnailRepresentation *made, NSError *error) {
                                      if (made && !error) image = CGImageRetain(made.CGImage);
                                      dispatch_semaphore_signal(done);
                                  }];
        if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_SEC))) {
            [maker cancelRequest:ask];
            dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC));
        }
        if (!image) return false;
        double w = CGImageGetWidth(image), h = CGImageGetHeight(image), scale = MIN(1, side / MAX(w, h));
        *width = MAX(1, (size_t)(w * scale));
        *height = MAX(1, (size_t)(h * scale));
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef cg = CGBitmapContextCreate(rgba, *width, *height, 8, *width * 4, space, (uint32_t)kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (cg) {
            CGContextSetInterpolationQuality(cg, kCGInterpolationHigh);
            CGContextDrawImage(cg, CGRectMake(0, 0, *width, *height), image);
            CGContextRelease(cg);
        }
        CGImageRelease(image);
        // Rune wants colours that are not multiplied by their alpha.
        for (size_t i = 0; cg && i < *width * *height * 4; i += 4) {
            unsigned a = rgba[i + 3];
            for (size_t c = i; a && c < i + 3; c++) rgba[c] = (uint8_t)MIN(255u, (rgba[c] * 255u + a / 2) / a);
        }
        return cg != NULL;
    }
}
