// Which app opens a type of file, through AppKit.
#import <AppKit/AppKit.h>
#import <FinderSync/FinderSync.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

bool ab_default_app(const char *ext, char *out, size_t len) {
    @autoreleasepool {
        UTType *type = [UTType typeWithFilenameExtension:@(ext)];
        NSURL *app = type ? [NSWorkspace.sharedWorkspace URLForApplicationToOpenContentType:type] : nil;
        return app && [app getFileSystemRepresentation:out maxLength:len];
    }
}

void ab_set_default_app(const char *ext, const char *app, void (*done)(void *, const char *), void *context) {
    @autoreleasepool {
        UTType *type = [UTType typeWithFilenameExtension:@(ext)];
        if (!type) { done(context, "macOS doesn't know this type"); return; }
        [NSWorkspace.sharedWorkspace setDefaultApplicationAtURL:[NSURL fileURLWithPath:@(app)]
                                              toOpenContentType:type
                                              completionHandler:^(NSError *error) {
            done(context, error ? (error.localizedDescription.UTF8String ?: "unknown error") : NULL);
        }];
    }
}

/// Whether the person has turned on the extension in finder/.
bool ab_in_finder(void) {
    @autoreleasepool { return FIFinderSyncController.isExtensionEnabled; }
}

void ab_show_finder_settings(void) {
    @autoreleasepool { [FIFinderSyncController showExtensionManagementInterface]; }
}
