// Reads the packed shapes of EXT_meshopt_compression, as its specification describes them. Part of model.m.
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    const uint8_t *at, *end;
    bool bad;
} Packed;

static uint8_t packed_byte(Packed *p) {
    if (p->at >= p->end) return p->bad = true, 0;
    return *p->at++;
}

/// Numbers in groups of 16 that differ little from the ones before them, byte by byte.
static bool meshopt_attributes(const uint8_t *from, size_t length, uint8_t *out, size_t count, size_t stride) {
    if (!stride || stride > 256 || stride % 4 || length < 1 + MAX(32, stride) || from[0] != 0xa0) return false;
    uint8_t last[256];
    memcpy(last, from + length - stride, stride);
    Packed p = { from + 1, from + length - MAX(32, stride), false };
    size_t most = MIN((8192 / stride) & ~(size_t)15, 256);
    for (size_t start = 0; start < count; start += most) {
        size_t here = MIN(most, count - start), groups = (here + 15) / 16;
        for (size_t k = 0; k < stride; k++) {
            const uint8_t *modes = p.at;
            size_t heads = (groups + 3) / 4;
            if ((size_t)(p.end - p.at) < heads) return false;
            p.at += heads;
            for (size_t g = 0; g < groups; g++) {
                int mode = modes[g / 4] >> (g % 4 * 2) & 3, bits = mode == 1 ? 2 : 4;
                uint8_t all[16] = { 0 };
                if (mode) {
                    size_t size = mode == 3 ? 16 : (size_t)bits * 2;
                    if ((size_t)(p.end - p.at) < size) return false;
                    const uint8_t *small = p.at;
                    p.at += size;
                    if (mode == 3) memcpy(all, small, 16);
                    else {
                        int each = 8 / bits, top = (1 << bits) - 1;
                        for (int i = 0; i < 16; i++) {
                            int v = small[i / each] >> (8 - bits - i % each * bits) & top;
                            all[i] = v == top ? packed_byte(&p) : (uint8_t)v;
                        }
                    }
                }
                for (size_t i = 0; i < 16 && g * 16 + i < here; i++) {
                    last[k] += (uint8_t)(all[i] >> 1 ^ -(all[i] & 1));
                    out[(start + g * 16 + i) * stride + k] = last[k];
                }
            }
            if (p.bad) return false;
        }
    }
    return true;
}

static uint32_t packed_number(Packed *p) {
    uint32_t v = 0;
    for (int shift = 0; shift < 35; shift += 7) {
        uint8_t b = packed_byte(p);
        v |= (uint32_t)(b & 127) << shift;
        if (b < 128) break;
    }
    return v;
}

static uint32_t packed_step(Packed *p, uint32_t last) {
    uint32_t v = packed_number(p);
    return last + (v >> 1 ^ -(v & 1));
}

typedef struct {
    uint32_t edges[16][2], corners[16];
    unsigned edge, corner;
} Recent;

static void keep_edge(Recent *r, uint32_t a, uint32_t b) {
    r->edges[r->edge & 15][0] = a;
    r->edges[r->edge++ & 15][1] = b;
}

static void keep_corner(Recent *r, uint32_t v, bool on) {
    r->corners[r->corner & 15] = v;
    r->corner += on;
}

/// Triangles that share edges and corners with those just before them.
static bool meshopt_triangles(const uint8_t *from, size_t length, uint32_t *out, size_t count) {
    if (count % 3 || length < 1 + count / 3 + 16 || (from[0] & 0xfe) != 0xe0) return false;
    const uint8_t *codes = from + 1, *table = from + length - 16;
    int steps = from[0] == 0xe1 ? 13 : 15;
    Packed p = { codes + count / 3, table, false };
    Recent r;
    memset(&r, 0xff, sizeof r);
    r.edge = r.corner = 0;
    uint32_t next = 0, last = 0;
    for (size_t t = 0; t < count / 3; t++, out += 3) {
        int code = codes[t];
        uint32_t a, b, c;
        if (code < 0xf0) {
            const uint32_t *edge = r.edges[(r.edge - 1 - (unsigned)(code >> 4)) & 15];
            int how = code & 15;
            a = edge[0];
            b = edge[1];
            if (how < steps) {
                c = how ? r.corners[(r.corner - 1 - (unsigned)how) & 15] : next++;
                keep_corner(&r, c, how == 0);
            } else {
                c = last = how == 15 ? packed_step(&p, last) : last + (uint32_t)(how == 13 ? -1 : 1);
                keep_corner(&r, c, true);
            }
        } else {
            bool far = code >= 0xfe;
            int more = far ? packed_byte(&p) : table[code & 15], x = more >> 4, y = more & 15;
            if (far && !more) next = 0;
            a = code == 0xff ? 0 : next++;
            b = x ? r.corners[(r.corner - (unsigned)x) & 15] : next++;
            c = y ? r.corners[(r.corner - (unsigned)y) & 15] : next++;
            if (code == 0xff) last = a = packed_step(&p, last);
            if (far && x == 15) last = b = packed_step(&p, last);
            if (far && y == 15) last = c = packed_step(&p, last);
            keep_corner(&r, a, true);
            keep_corner(&r, b, !x || (far && x == 15));
            keep_corner(&r, c, !y || (far && y == 15));
            keep_edge(&r, b, a);
        }
        keep_edge(&r, c, b);
        keep_edge(&r, a, c);
        out[0] = a;
        out[1] = b;
        out[2] = c;
        if (p.bad) return false;
    }
    return true;
}

static bool meshopt_indices(const uint8_t *from, size_t length, uint32_t *out, size_t count) {
    if (length < 1 + count + 4 || (from[0] & 0xfe) != 0xd0) return false;
    Packed p = { from + 1, from + length - 4, false };
    uint32_t last[2] = { 0, 0 };
    for (size_t i = 0; i < count && !p.bad; i++) {
        uint32_t v = packed_number(&p), which = v & 1;
        v >>= 1;
        out[i] = last[which] += v >> 1 ^ -(v & 1);
    }
    return !p.bad;
}

/// Directions kept as a point on an eight-sided shape. The fourth number stays.
static void meshopt_directions(void *all, size_t count, size_t stride) {
    for (size_t i = 0; i < count; i++) {
        int8_t *b = (int8_t *)all + i * stride;
        int16_t *s = (int16_t *)all + i * stride / 2;
        bool small = stride == 4;
        float x = small ? b[0] : s[0], y = small ? b[1] : s[1], z = (small ? b[2] : s[2]) - fabsf(x) - fabsf(y);
        float fold = MIN(z, 0);
        x += x >= 0 ? fold : -fold;
        y += y >= 0 ? fold : -fold;
        float size = sqrtf(x * x + y * y + z * z), by = size > 0 ? (small ? 127 : 32767) / size : 0;
        float v[3] = { roundf(x * by), roundf(y * by), roundf(z * by) };
        for (int k = 0; k < 3; k++) if (small) b[k] = (int8_t)v[k]; else s[k] = (int16_t)v[k];
    }
}

/// Turns without their largest number, which follows from the others.
static void meshopt_turns(int16_t *q, size_t count) {
    for (size_t i = 0; i < count; i++, q += 4) {
        float by = (float)M_SQRT1_2 / (float)(q[3] | 3), v[3], sum = 0;
        int most = q[3] & 3;
        for (int k = 0; k < 3; k++) {
            v[k] = q[k] * by;
            sum += v[k] * v[k];
        }
        for (int k = 0; k < 3; k++) q[(most + 1 + k) & 3] = (int16_t)roundf(MAX(-1, MIN(1, v[k])) * 32767);
        q[most] = (int16_t)roundf(sqrtf(MAX(0, 1 - sum)) * 32767);
    }
}

/// Numbers as a power of two and what it is taken by.
static void meshopt_powers(uint32_t *all, size_t count) {
    for (size_t i = 0; i < count; i++) {
        float f = ldexpf((float)((int32_t)(all[i] << 8) >> 8), (int32_t)all[i] >> 24);
        memcpy(all + i, &f, 4);
    }
}
