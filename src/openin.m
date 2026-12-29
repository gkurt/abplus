// The apps that can open a file, their icons, and opening one, through AppKit.
#import <AppKit/AppKit.h>

// One line for an app: `flag \t bundle id \t name \t path`. The flag is `d` for the default app, `h` for one without a
// Dock icon, `l` for one that macOS lists for the file, and `i` for one that is only installed.
static void add(NSMutableString *out, NSURL *app, NSString *flag) {
    NSBundle *bundle = [NSBundle bundleWithURL:app];
    NSString *identifier = bundle.bundleIdentifier;
    if (!identifier || !app.path) return;
    if (![flag isEqual:@"d"]) {
        BOOL helper = [[bundle objectForInfoDictionaryKey:@"LSUIElement"] boolValue] || [[bundle objectForInfoDictionaryKey:@"LSBackgroundOnly"] boolValue];
        if (helper) flag = @"h";
    }
    NSString *name = [NSFileManager.defaultManager displayNameAtPath:app.path];
    if ([name.pathExtension isEqual:@"app"]) name = name.stringByDeletingPathExtension;
    NSString *line = [@[flag, identifier, name, app.path] componentsJoinedByString:@"\t"];
    [out appendFormat:@"%@\n", [line stringByReplacingOccurrencesOfString:@"\n" withString:@" "]];
}

// The apps for a file, best first, then those of `ids` and `paths` that are installed. The caller frees the text.
char *ab_apps(const char *file, const char *const *ids, size_t id_count, const char *const *paths, size_t path_count) {
    @autoreleasepool {
        NSWorkspace *ws = NSWorkspace.sharedWorkspace;
        NSMutableString *out = [NSMutableString string];
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:file isDirectory:NO relativeToURL:nil];
        NSURL *first = [ws URLForApplicationToOpenURL:url];
        if (first) add(out, first, @"d");
        for (NSURL *app in [ws URLsForApplicationsToOpenURL:url]) add(out, app, @"l");
        for (size_t i = 0; i < id_count; i++) {
            NSURL *app = [ws URLForApplicationWithBundleIdentifier:@(ids[i])];
            if (app) add(out, app, @"i");
        }
        for (size_t i = 0; i < path_count; i++) {
            add(out, [NSURL fileURLWithFileSystemRepresentation:paths[i] isDirectory:YES relativeToURL:nil], @"i");
        }
        return strdup(out.UTF8String ?: "");
    }
}

// Draws the icon of an app into `side` x `side` RGBA pixels.
bool ab_app_icon(const char *app, uint8_t *rgba, size_t side) {
    @autoreleasepool {
        NSString *path = [NSFileManager.defaultManager stringWithFileSystemRepresentation:app length:strlen(app)];
        NSImage *icon = [NSWorkspace.sharedWorkspace iconForFile:path];
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef cg = CGBitmapContextCreate(rgba, side, side, 8, side * 4, space, (uint32_t)kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (!cg) return false;
        [NSGraphicsContext saveGraphicsState];
        NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:cg flipped:NO];
        NSGraphicsContext.currentContext.imageInterpolation = NSImageInterpolationHigh;
        [icon drawInRect:NSMakeRect(0, 0, side, side)];
        [NSGraphicsContext restoreGraphicsState];
        CGContextRelease(cg);
        // Rune wants colours that are not multiplied by their alpha.
        for (size_t i = 0; i < side * side * 4; i += 4) {
            unsigned a = rgba[i + 3];
            for (size_t c = i; a && c < i + 3; c++) rgba[c] = (uint8_t)MIN(255u, (rgba[c] * 255u + a / 2) / a);
        }
        return true;
    }
}

// Opens a file (`kind` 0), a folder (1) or an address (2) with an app. With `args`, starts a new copy of the app with them instead.
void ab_open_in(const char *app, const char *path, uint8_t kind, const char *const *args, size_t count, void (*done)(void *, const char *), void *context) {
    @autoreleasepool {
        NSURL *with = [NSURL fileURLWithFileSystemRepresentation:app isDirectory:YES relativeToURL:nil];
        NSWorkspaceOpenConfiguration *how = [NSWorkspaceOpenConfiguration configuration];
        void (^finish)(NSRunningApplication *, NSError *) = ^(NSRunningApplication *running, NSError *error) {
            done(context, error ? (error.localizedDescription.UTF8String ?: "unknown error") : NULL);
        };
        if (count) {
            NSMutableArray *list = [NSMutableArray array];
            for (size_t i = 0; i < count; i++) {
                NSString *arg = [NSFileManager.defaultManager stringWithFileSystemRepresentation:args[i] length:strlen(args[i])];
                [list addObject:arg ?: @""];
            }
            how.arguments = list;
            how.createsNewApplicationInstance = YES;
            [NSWorkspace.sharedWorkspace openApplicationAtURL:with configuration:how completionHandler:finish];
        } else {
            NSURL *url = kind == 2 ? [NSURL URLWithString:@(path)] : [NSURL fileURLWithFileSystemRepresentation:path isDirectory:kind == 1 relativeToURL:nil];
            if (!url) return done(context, "the address is not valid");
            [NSWorkspace.sharedWorkspace openURLs:@[url] withApplicationAtURL:with configuration:how completionHandler:finish];
        }
    }
}

void ab_reveal(const char *path) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[url]];
    }
}

/// Moves a file to the Trash. Returns why it can't, for the caller to free.
char *ab_trash(const char *path) {
    @autoreleasepool {
        NSError *error = nil;
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        if ([NSFileManager.defaultManager trashItemAtURL:url resultingItemURL:nil error:&error]) return NULL;
        return strdup(error.localizedDescription.UTF8String ?: "unknown error");
    }
}
