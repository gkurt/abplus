// AB+ in Finder's right-click menu. It only hands files over to the app.
#import <AppKit/AppKit.h>
#import <FinderSync/FinderSync.h>

@interface FinderMenu : FIFinderSync
@end

/// The repository that a file or folder is in.
static NSURL *repository(NSURL *url) {
    NSFileManager *files = NSFileManager.defaultManager;
    NSURL *at = url.URLByStandardizingPath;
    for (int i = 0; i < 64 && at.path.length > 1; i++, at = at.URLByDeletingLastPathComponent) {
        // A worktree has a file there instead of a folder.
        if ([files fileExistsAtPath:[at URLByAppendingPathComponent:@".git"].path]) return at;
    }
    return nil;
}

@implementation FinderMenu

- (instancetype)init {
    if ((self = [super init])) {
        // Finder asks only for what is in these folders.
        FIFinderSyncController.defaultController.directoryURLs = [NSSet setWithObject:[NSURL fileURLWithPath:@"/"]];
    }
    return self;
}

/// What the menu is for: the files that are picked, or else the folder that is shown.
- (NSArray<NSURL *> *)targets {
    FIFinderSyncController *finder = FIFinderSyncController.defaultController;
    if (finder.selectedItemURLs.count) return finder.selectedItemURLs;
    return finder.targetedURL ? @[finder.targetedURL] : @[];
}

- (NSMenu *)menuForMenuKind:(FIMenuKind)kind {
    if (kind == FIMenuKindToolbarItemMenu) return nil;
    // With the background of a window, the files that are picked in it aren't meant.
    BOOL background = kind == FIMenuKindContextualMenuForContainer;
    NSURL *folder = FIFinderSyncController.defaultController.targetedURL;
    NSArray<NSURL *> *targets = background && folder ? @[folder] : self.targets;
    if (!targets.count) return nil;
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@""];
    [self add:background ? @"Open Folder in AB+" : @"Open in AB+" action:background ? @selector(openFolder:) : @selector(openFiles:) to:menu];
    if (!background && [self files].count) [self add:@"Convert with AB+…" action:@selector(convert:) to:menu];
    if (!background && targets.count == 2 && [self files].count != 1) [self add:@"Compare in AB+" action:@selector(compare:) to:menu];
    NSURL *root = targets.count == 1 ? repository(targets[0]) : nil;
    // Opening the repository's own folder shows it already.
    if (root && ![root.path isEqual:targets[0].URLByStandardizingPath.path]) {
        [self add:@"Show Repository in AB+" action:background ? @selector(openFolderRepository:) : @selector(openRepository:) to:menu];
    }
    return menu;
}

- (void)add:(NSString *)title action:(SEL)action to:(NSMenu *)menu {
    NSMenuItem *item = [menu addItemWithTitle:title action:action keyEquivalent:@""];
    item.target = self;
}

- (void)openFiles:(id)sender { [self open:self.targets]; }

/// The targets that are not folders.
- (NSArray<NSURL *> *)files {
    return [self.targets filteredArrayUsingPredicate:[NSPredicate predicateWithBlock:^BOOL(NSURL *url, NSDictionary *with) { return !url.hasDirectoryPath; }]];
}

- (void)convert:(id)sender { [self ask:@"convert" about:self.files]; }

- (void)compare:(id)sender { [self ask:@"compare" about:self.targets]; }

/// Hands the files over with what to do with them.
- (void)ask:(NSString *)what about:(NSArray<NSURL *> *)files {
    NSMutableArray *all = [NSMutableArray new];
    NSCharacterSet *plain = [NSCharacterSet characterSetWithCharactersInString:@"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~/"];
    for (NSURL *file in files) [all addObject:[@"file=" stringByAppendingString:[file.path stringByAddingPercentEncodingWithAllowedCharacters:plain]]];
    NSURL *url = [NSURL URLWithString:[NSString stringWithFormat:@"abplus:%@?%@", what, [all componentsJoinedByString:@"&"]]];
    if (url) [self open:@[url]];
}

- (void)openFolder:(id)sender {
    NSURL *folder = FIFinderSyncController.defaultController.targetedURL;
    if (folder) [self open:@[folder]];
}

- (void)openRepository:(id)sender {
    NSURL *root = self.targets.count ? repository(self.targets[0]) : nil;
    if (root) [self open:@[root]];
}

- (void)openFolderRepository:(id)sender {
    NSURL *folder = FIFinderSyncController.defaultController.targetedURL, *root = folder ? repository(folder) : nil;
    if (root) [self open:@[root]];
}

- (void)open:(NSArray<NSURL *> *)files {
    // AB+.app/Contents/PlugIns/ABFinder.appex
    NSURL *app = NSBundle.mainBundle.bundleURL.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent;
    [NSWorkspace.sharedWorkspace openURLs:files
                     withApplicationAtURL:app
                            configuration:[NSWorkspaceOpenConfiguration configuration]
                        completionHandler:^(NSRunningApplication *running, NSError *error) {
        if (error) NSLog(@"AB+ did not open: %@", error);
    }];
}

@end
