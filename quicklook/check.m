// Prints the page for a file, to look at and to test the extension's code without Finder.
#import "preview.h"

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc != 2) return 2;
        __block int state = 1;
        NSThread *thread = [[NSThread alloc] initWithBlock:^{
            NSError *error = nil;
            NSData *page = ab_page([NSURL fileURLWithPath:@(argv[1])], &error);
            if (page) fwrite(page.bytes, 1, page.length, stdout);
            else fprintf(stderr, "%s\n", error.localizedDescription.UTF8String);
            state = page ? 0 : 1;
            exit(state);
        }];
        thread.stackSize = 16 << 20;
        [thread start];
        [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:30]];
        return 3;
    }
}
