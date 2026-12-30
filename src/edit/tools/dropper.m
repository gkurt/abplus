// The system's loupe, which picks the colour of a point on the screen. It needs no permission.
#import <AppKit/AppKit.h>

// Calls `done` once, with the colour as 0xRRGGBB, or with -1 when nothing was picked.
void ab_pick_colour(void (*done)(void *, int), void *context) {
    NSColorSampler *sampler = [NSColorSampler new];
    [sampler showSamplerWithSelectionHandler:^(NSColor *picked) {
        NSColor *colour = [picked colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
        int (^part)(CGFloat) = ^(CGFloat of) { return (int)lround(MIN(MAX(of, 0), 1) * 255); };
        int rgb = colour ? part(colour.redComponent) << 16 | part(colour.greenComponent) << 8 | part(colour.blueComponent) : -1;
        // It has to live until it answers.
        (void)sampler;
        done(context, rgb);
    }];
}
