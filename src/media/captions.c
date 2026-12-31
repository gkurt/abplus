// One selected track per process. stdin carries bytes, never paths. The protocol is local,
// with native 32-bit words. Send only changed pixels, cropped to the subtitle bounds.
#include <ass/ass.h>
#include <libavcodec/avcodec.h>
#include <libavutil/mem.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static unsigned word(void) {
    uint32_t value;
    if (fread(&value, sizeof(value), 1, stdin) != 1) exit(1);
    return value;
}

static unsigned budget = 128 << 20;
static uint8_t *block(int *size) {
    unsigned n = word();
    if (n > budget) exit(1);
    budget -= n;
    *size = n;
    uint8_t *p = av_mallocz(n + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!p || fread(p, 1, n, stdin) != n) exit(1);
    return p;
}

static int width, height, left, top, right, bottom;
static uint8_t *rgba;
static void bounds(int x, int y, int w, int h) {
    if (w <= 0 || h <= 0 || w > 16384 || h > 16384 || x >= width || y >= height || x <= -w || y <= -h) return;
    if (x < left) left = x < 0 ? 0 : x;
    if (y < top) top = y < 0 ? 0 : y;
    if (x + w > right) right = x + w > width ? width : x + w;
    if (y + h > bottom) bottom = y + h > height ? height : y + h;
}

static int canvas(void) {
    if (left >= right || top >= bottom) return 0;
    size_t count = (size_t)(right - left) * (bottom - top);
    if (count > 4096 * 2160 || !(rgba = calloc(count, 4))) exit(1);
    return 1;
}

// Source over, straight alpha, as Rune takes it.
static void blend(int x, int y, unsigned rgb, unsigned a) {
    if (!a || x < left || y < top || x >= right || y >= bottom) return;
    uint8_t *p = rgba + 4 * ((y - top) * (right - left) + x - left);
    unsigned under = p[3] * (255 - a), total = a * 255 + under;
    for (int i = 0; i < 3; i++) {
        unsigned c = (rgb >> (16 - 8*i)) & 255;
        p[i] = (c * a * 255 + p[i] * under + total / 2) / total;
    }
    p[3] = (total + 127) / 255;
}

static ASS_Library *library;
static ASS_Renderer *renderer;
static ASS_Track *track;
static unsigned scale;

static int styled(unsigned now, unsigned size) {
    ass_set_frame_size(renderer, width, height);
    if (size != scale) ass_set_font_scale(renderer, (scale = size) / 1000.);
    int changed = 0;
    ASS_Image *images = ass_render_frame(renderer, track, now, &changed);
    if (!changed) return 0;
    for (ASS_Image *i = images; i; i = i->next)
        bounds(i->dst_x, i->dst_y, i->w, i->h);
    if (!canvas()) return 2;
    for (ASS_Image *i = images; i; i = i->next) {
        if (i->w > 16384 || i->h > 16384 || i->stride < i->w) exit(1);
        unsigned opacity = 255 - (i->color & 255);
        for (int y = 0; y < i->h; y++)
            for (int x = 0; x < i->w; x++)
                blend(i->dst_x+x, i->dst_y+y, i->color >> 8, (i->bitmap[(size_t)y*i->stride+x]*opacity+127)/255);
    }
    return 1;
}

typedef struct { unsigned start, duration; AVPacket *packet; } Part;
static Part *parts;
static unsigned count, next, previous;
static const AVCodec *codec;
static AVCodecContext *context;
static uint8_t *setup;
static int length;
static AVSubtitle showing;
static uint64_t start, end;
static int visible;

static void open_decoder(void) {
    avsubtitle_free(&showing);
    avcodec_free_context(&context);
    context = avcodec_alloc_context3(codec);
    if (!context) exit(1);
    context->pkt_timebase = (AVRational){1,1000};
    context->max_pixels = 4096 * 2160;
    context->extradata = av_memdup(setup, length + AV_INPUT_BUFFER_PADDING_SIZE);
    context->extradata_size = length;
    if (!context->extradata || avcodec_open2(context, codec, NULL) < 0) exit(1);
    next = end = 0;
}

// PGS and DVB can refer back to earlier palettes and objects. Rebuild the decoder
// after a backwards seek. A display with no rectangles clears the previous one.
static int bitmap(unsigned now) {
    int changed = 0;
    if (now < previous) { open_decoder(); changed = 1; }
    previous = now;
    while (next < count && parts[next].start <= now) {
        Part *p = parts + next++;
        AVSubtitle sub = {0};
        int got = 0;
        if (avcodec_decode_subtitle2(context, &sub, &got, p->packet) < 0 || !got) {
            avsubtitle_free(&sub);
            continue;
        }
        avsubtitle_free(&showing);
        showing = sub;
        uint64_t at = sub.pts >= 0 ? (uint64_t)sub.pts / 1000 : p->start;
        start = at + sub.start_display_time;
        unsigned duration = sub.end_display_time;
        if (!duration) duration = UINT32_MAX;
        if (p->duration && p->duration < duration) duration = p->duration;
        end = at + duration;
        changed = 1;
    }
    int on = showing.num_rects && now >= start && now < end;
    if (!changed && on == visible) return 0;
    visible = on;
    if (!on) return 2;
    width = context->width > 0 ? context->width : 720;
    height = context->height > 0 ? context->height : 576;
    if (width > 16384 || height > 16384 || showing.num_rects > 256) exit(1);
    left = width;
    top = height;
    for (unsigned i = 0; i < showing.num_rects; i++) {
        AVSubtitleRect *r = showing.rects[i];
        bounds(r->x, r->y, r->w, r->h);
    }
    if (!canvas()) return 2;
    for (unsigned i = 0; i < showing.num_rects; i++) {
        AVSubtitleRect *r = showing.rects[i];
        if (r->type != SUBTITLE_BITMAP || !r->data[0] || !r->data[1] || r->linesize[0] < r->w ||
            r->w > 16384 || r->h > 16384 || r->x < 0 || r->y < 0 || r->x >= width || r->y >= height) continue;
        for (int y = 0; y < r->h; y++) {
            for (int x = 0; x < r->w; x++) {
                int index = r->data[0][(size_t)y*r->linesize[0]+x];
                if (index >= r->nb_colors) continue;
                uint32_t color = ((uint32_t *)r->data[1])[index];
                blend(r->x+x, r->y+y, color, color >> 24);
            }
        }
    }
    return 1;
}

int main(int argc, char **argv) {
    if (argc != 2) return 1;
    alarm(15);
    av_max_alloc(128 << 20);
    setup = block(&length);
    unsigned fonts = word();
    if (!strcmp(argv[1], "ass") || !strcmp(argv[1], "chunks")) {
        library = ass_library_init();
        if (!library) return 1;
        ass_set_extract_fonts(library, 1);
        for (unsigned i = 0; i < fonts; i++) {
            int len;
            char *font = (char *)block(&len);
            char name[32];
            snprintf(name, sizeof(name), "font-%u.ttf", i);
            ass_add_font(library, name, font, len);
            av_free(font);
        }
        if (!strcmp(argv[1], "ass")) track = ass_read_memory(library, (char *)setup, length, NULL);
        else {
            track = ass_new_track(library);
            if (track) ass_process_codec_private(track, (char *)setup, length);
        }
        renderer = ass_renderer_init(library);
        if (!track || !renderer) return 1;
        ass_set_cache_limits(renderer, 2048, 64);
    } else {
        if (fonts || !(codec = avcodec_find_decoder_by_name(argv[1]))) return 1;
        open_decoder();
    }
    count = word();
    if (count > 500000) return 1;
    if (codec && !(parts = calloc(count, sizeof(Part)))) return 1;
    for (unsigned i = 0; i < count; i++) {
        unsigned at = word(), duration = word();
        int len;
        uint8_t *data = block(&len);
        if (track) {
            ass_process_chunk(track, (char *)data, len, at, duration);
            av_free(data);
        } else {
            AVPacket *p = av_packet_alloc();
            if (!p || av_packet_from_data(p, data, len) < 0) return 1;
            p->pts = at;
            p->duration = duration;
            parts[i] = (Part){at,duration,p};
        }
    }
    if (track) {
        if (!track->n_events) return 1;
        ass_set_fonts(renderer, NULL, "Arial", ASS_FONTPROVIDER_AUTODETECT, NULL, 1);
    }
    putchar(1);
    fflush(stdout);
    for (;;) {
        alarm(0);
        unsigned now = word();
        alarm(10);
        width = word();
        height = word();
        unsigned size = word();
        if (width < 1 || height < 1 || width > 4096 || height > 4096 || size > 2000) return 1;
        left = width;
        top = height;
        right = bottom = 0;
        int status = track ? styled(now, size) : bitmap(now);
        putchar(status);
        if (status == 1) {
            unsigned frame[] = {width, height, left, top, right-left, bottom-top};
            fwrite(frame, sizeof(frame), 1, stdout);
            fwrite(rgba, 4, (size_t)(right-left)*(bottom-top), stdout);
            free(rgba);
        }
        if (fflush(stdout)) return 1;
    }
}
