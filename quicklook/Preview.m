// The Quick Look extension: answers Finder with a page made from the file.
#import <QuickLookUI/QuickLookUI.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import "preview.h"

@interface PreviewProvider : QLPreviewProvider <QLPreviewingController>
@end

@implementation PreviewProvider

- (void)providePreviewForFileRequest:(QLFilePreviewRequest *)request
                   completionHandler:(void (^)(QLPreviewReply *, NSError *))handler {
    // Files can nest deeply, and the stack of a dispatch thread is only 512 KB.
    NSThread *thread = [[NSThread alloc] initWithBlock:^{
        NSError *error = nil;
        NSData *page = ab_page(request.fileURL, &error);
        if (!page) return handler(nil, error);
        QLPreviewReply *reply = [[QLPreviewReply alloc] initWithDataOfContentType:UTTypeHTML
                                                                      contentSize:CGSizeMake(900, 640)
                                                                dataCreationBlock:^(QLPreviewReply *r, NSError **e) { return page; }];
        reply.stringEncoding = NSUTF8StringEncoding;
        handler(reply, nil);
    }];
    thread.stackSize = 16 << 20;
    [thread start];
}

@end
