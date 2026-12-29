// What AVFoundation knows about a video or sound: its codecs, and how loud it is over time. Both block, so
// they are for worker threads.
#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <VideoToolbox/VideoToolbox.h>
#import <stdatomic.h>

/// Turns on the decoders that macOS has but leaves out unless asked. Returns whether it can decode Vorbis.
bool media_decoders(void) {
    VTRegisterSupplementalVideoDecoderIfAvailable(kCMVideoCodecType_VP9);
    VTRegisterSupplementalVideoDecoderIfAvailable(kCMVideoCodecType_AV1);
    AudioStreamBasicDescription vorbis = { .mSampleRate = 48000, .mFormatID = 'vorb', .mChannelsPerFrame = 2 };
    AudioStreamBasicDescription plain = { 48000, kAudioFormatLinearPCM, kAudioFormatFlagsNativeFloatPacked, 8, 1, 8, 2, 32, 0 };
    AudioConverterRef converter = NULL;
    if (AudioConverterNew(&vorbis, &plain, &converter)) return false;
    AudioConverterDispose(converter);
    return true;
}

typedef struct {
    bool playable;
    /// Four-character codes, 0 without such a track.
    uint32_t video, audio;
    uint32_t channels;
    double rate;
} Tracks;

static AVAssetTrack *track(AVURLAsset *asset, AVMediaType type) {
    __block AVAssetTrack *found = nil;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    [asset loadTracksWithMediaType:type completionHandler:^(NSArray<AVAssetTrack *> *tracks, NSError *error) {
        found = tracks.firstObject;
        dispatch_semaphore_signal(done);
    }];
    return dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_SEC)) ? nil : found;
}

static AVURLAsset *open_asset(const char *path) {
    NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
    // A playlist or a movie that points to other files or sites must not make us fetch them.
    return [AVURLAsset URLAssetWithURL:url options:@{ AVURLAssetReferenceRestrictionsKey : @(AVAssetReferenceRestrictionForbidAll) }];
}

static uint32_t codec(AVAssetTrack *t) {
    CMFormatDescriptionRef format = (__bridge CMFormatDescriptionRef)t.formatDescriptions.firstObject;
    return format ? CMFormatDescriptionGetMediaSubType(format) : 0;
}

void media_tracks(const char *path, Tracks *out) {
    @autoreleasepool {
        AVURLAsset *asset = open_asset(path);
        AVAssetTrack *video = track(asset, AVMediaTypeVideo), *audio = track(asset, AVMediaTypeAudio);
        out->playable = (video || audio) && asset.isPlayable;
        out->video = codec(video);
        out->audio = codec(audio);
        CMFormatDescriptionRef format = (__bridge CMFormatDescriptionRef)audio.formatDescriptions.firstObject;
        const AudioStreamBasicDescription *sound = format ? CMAudioFormatDescriptionGetStreamBasicDescription(format) : NULL;
        if (sound) {
            out->channels = sound->mChannelsPerFrame;
            out->rate = sound->mSampleRate;
        }
    }
}

/// Fills `peaks` with the loudest sample of each of `count` equal stretches. Reads the sound in small pieces,
/// and gives up when `stop` becomes true.
bool media_wave(const char *path, float *peaks, size_t count, const _Atomic bool *stop) {
    @autoreleasepool {
        AVURLAsset *asset = open_asset(path);
        AVAssetTrack *audio = track(asset, AVMediaTypeAudio);
        double seconds = audio ? CMTimeGetSeconds(asset.duration) : 0;
        if (!(seconds > 0) || !isfinite(seconds)) return false;
        AVAssetReader *reader = [AVAssetReader assetReaderWithAsset:asset error:nil];
        AVAssetReaderTrackOutput *output = [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:audio outputSettings:@{
            AVFormatIDKey : @(kAudioFormatLinearPCM), AVLinearPCMBitDepthKey : @32, AVLinearPCMIsFloatKey : @YES,
            AVLinearPCMIsBigEndianKey : @NO, AVLinearPCMIsNonInterleaved : @NO,
        }];
        output.alwaysCopiesSampleData = NO;
        if (!reader || ![reader canAddOutput:output]) return false;
        [reader addOutput:output];
        if (![reader startReading]) return false;
        for (;;) {
            @autoreleasepool {
                if (atomic_load(stop)) {
                    [reader cancelReading];
                    return false;
                }
                CMSampleBufferRef piece = [output copyNextSampleBuffer];
                if (!piece) break;
                CMBlockBufferRef block = CMSampleBufferGetDataBuffer(piece);
                double start = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(piece));
                double length = CMTimeGetSeconds(CMSampleBufferGetDuration(piece));
                size_t bytes = block ? CMBlockBufferGetDataLength(block) : 0, at = 0;
                while (at < bytes) {
                    char *data = NULL;
                    size_t here = 0;
                    if (CMBlockBufferGetDataPointer(block, at, &here, NULL, &data) != kCMBlockBufferNoErr || here == 0) break;
                    const float *samples = (const float *)data;
                    for (size_t i = 0; i < here / sizeof(float); i++) {
                        double t = (start + length * (double)(at + i * sizeof(float)) / (double)bytes) / seconds;
                        // The start can be before 0, where a codec warms up.
                        size_t bin = t > 0 ? (size_t)(t * (double)count) : 0;
                        float v = fabsf(samples[i]);
                        if (bin < count && v > peaks[bin]) peaks[bin] = v;
                    }
                    at += here;
                }
                CFRelease(piece);
            }
        }
        return reader.status == AVAssetReaderStatusCompleted;
    }
}
