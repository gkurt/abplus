// Makes a page from the start of a file. An extension gets little memory and time, so files are
// mapped or read in part, never as a whole, and the page says what it leaves out.
#import <compression.h>
#import <sqlite3.h>
#import <sys/mman.h>
#import <sys/stat.h>
#import "preview.h"

// The Blood core. See core/abi.blood.
uint64_t ev_open(const uint8_t *file, size_t len, const uint8_t *name, size_t name_len, uint64_t sheet, uint32_t mode);
void ev_close(uint64_t doc);
uint64_t ev_info(uint64_t doc, const uint8_t *file, size_t len, uint8_t *out, size_t out_len);
uint64_t ev_rows(uint64_t doc, const uint8_t *file, size_t len, uint64_t first, uint64_t count, uint8_t *out, size_t out_len);
uint64_t ev_unpack_start(const uint8_t *file, size_t len, uint8_t *out, size_t out_len);
uint64_t ev_tree(const uint8_t *text, size_t len, const uint8_t *name, size_t name_len);
void ev_tree_close(uint64_t tree);
uint64_t ev_tree_info(uint64_t tree, uint8_t *out, size_t out_len);
int32_t blood_last_trap_code(void);

typedef struct { uint32_t key_at, key_len, value_at, value_len, end, shape; } Node;
typedef struct { uint32_t node, at, len; } Mark;
void ev_tree_take(uint64_t tree, Node *nodes, size_t node_count, Mark *marks, size_t mark_count, uint8_t *extra, size_t extra_len);

enum {
    HEAD = 1 << 20,          // of a table or data file
    TEXT_HEAD = 256 << 10,   // of text with colours
    TAR_HEAD = 8 << 20,      // of an unpacked archive
    HEX_HEAD = 4 << 10,
    MAX_PLIST = 16 << 20,    // binary property lists can't be read in part
    MAX_ROWS = 500,
    MAX_COLUMNS = 50,
    MAX_CELL = 300,          // bytes
    MAX_LINES = 3000,
    MAX_LINE = 2000,         // bytes
    MAX_NODES = 4000,
    MAX_ITEMS = 100,         // of one list in a tree
    MAX_DEPTH = 40,
    MAX_TABLES = 20,         // of a database
};

// The page ----------------------------------------------------------------------------------------

static const char STYLE[] =
    "<!DOCTYPE html><html><head><meta charset=utf-8>"
    "<meta http-equiv=Content-Security-Policy content=\"default-src 'none'; style-src 'unsafe-inline'\">"
    "<style>"
    ":root{color-scheme:light dark;--back:#fff;--bar:#f6f6f7;--ink:#1d1d1f;--dim:#6e6e73;--line:#e4e4e7;"
    "--c:#6a737d;--s:#0a6b2d;--n:#0550ae;--k:#953800;--w:#8250df}"
    "@media(prefers-color-scheme:dark){:root{--back:#1e1e20;--bar:#28282b;--ink:#e8e8ea;--dim:#a0a0a6;--line:#39393d;"
    "--c:#949ba4;--s:#8fd694;--n:#79c0ff;--k:#ffb77c;--w:#d2a8ff}}"
    "*{box-sizing:border-box}html,body{margin:0;min-height:100%;background:var(--back);color:var(--ink)}"
    "body{font:12px/18px -apple-system,system-ui,sans-serif;-webkit-text-size-adjust:none}"
    "header{position:sticky;top:0;left:0;z-index:2;height:30px;padding:6px 14px;background:var(--bar);"
    "border-bottom:1px solid var(--line);color:var(--dim);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}"
    "header b{color:var(--ink);font-weight:600;margin-right:8px}"
    ".note{padding:8px 14px;color:var(--k);border-bottom:1px solid var(--line)}"
    "h2{font-size:13px;line-height:18px;margin:0;padding:16px 14px 6px;position:sticky;left:0;width:max-content}"
    "table{border-collapse:separate;border-spacing:0;min-width:100%}"
    "th,td{text-align:left;padding:4px 14px;border-bottom:1px solid var(--line);white-space:pre;max-width:360px;"
    "overflow:hidden;text-overflow:ellipsis;font-variant-numeric:tabular-nums}"
    "th{font-weight:600;background:var(--bar)}table.only th{position:sticky;top:30px;z-index:1}"
    "th:last-child,td:last-child{width:100%}.r{text-align:right}td.i,th.i{color:var(--dim);text-align:right;font-weight:400;padding-right:6px;width:1px}"
    "pre,.tree{font:12px/18px ui-monospace,Menlo,monospace;margin:0;tab-size:4}"
    ".code{display:flex;padding:8px 0}.code pre:first-child{color:var(--dim);text-align:right;padding:0 12px 0 14px;user-select:none;opacity:.7}"
    ".code pre+pre{padding-right:14px}.hex{padding:8px 14px}"
    "i{font-style:normal}.c{color:var(--c)}.s{color:var(--s)}.n{color:var(--n)}.k{color:var(--k)}.w{color:var(--w)}.d{color:var(--dim)}"
    ".tree{padding:8px 14px 8px 24px;overflow-wrap:anywhere}.tree p{margin:0;white-space:pre-wrap}"
    ".tree summary{margin-left:-14px;padding-left:14px;text-indent:-14px;cursor:default}"
    ".tree summary::marker{color:var(--dim);font-size:10px}"
    ".tree details>div{padding-left:18px;margin-left:-9px;border-left:1px solid var(--line)}"
    "</style></head><body>";

void ab_markup(NSMutableData *page, const char *markup) { [page appendBytes:markup length:strlen(markup)]; }

// How many bytes the UTF-8 character at `t` has, or 0 when it is none.
static size_t character(const uint8_t *t, size_t len) {
    size_t n = t[0] < 0x80 ? 1 : t[0] >= 0xc2 && t[0] < 0xe0 ? 2 : t[0] >= 0xe0 && t[0] < 0xf0 ? 3 : t[0] >= 0xf0 && t[0] < 0xf5 ? 4 : 0;
    if (n == 0 || n > len) return 0;
    for (size_t i = 1; i < n; i++) if ((t[i] & 0xc0) != 0x80) return 0;
    if ((t[0] == 0xe0 && t[1] < 0xa0) || (t[0] == 0xed && t[1] > 0x9f) || (t[0] == 0xf0 && t[1] < 0x90) || (t[0] == 0xf4 && t[1] > 0x8f)) return 0;
    return n;
}

void ab_escape(NSMutableData *page, const uint8_t *text, size_t len, size_t most) {
    size_t i = 0, plain = 0;
    while (i < len && i < most) {
        size_t n = character(text + i, len - i);
        const char *instead = NULL;
        switch (text[i]) {
            case '&': instead = "&amp;"; break;
            case '<': instead = "&lt;"; break;
            case '>': instead = "&gt;"; break;
            case '"': instead = "&quot;"; break;
            case '\'': instead = "&#39;"; break;
            case '\t': case '\n': break;
            case '\r': instead = ""; break;
            default: if (n == 0 || text[i] < 32 || text[i] == 127) instead = "\uFFFD";
        }
        if (instead) {
            [page appendBytes:text + plain length:i - plain];
            ab_markup(page, instead);
            plain = i + MAX(n, 1);
        }
        i += MAX(n, 1);
    }
    if (i > plain) [page appendBytes:text + plain length:i - plain];
    if (i < len) ab_markup(page, "…");
}

static void escape_string(NSMutableData *page, NSString *text) {
    NSData *bytes = [text dataUsingEncoding:NSUTF8StringEncoding allowLossyConversion:YES];
    ab_escape(page, bytes.bytes, bytes.length, SIZE_MAX);
}

// Numbers are written as in the app, whatever the Mac's region.
static NSString *number(uint64_t n) {
    NSMutableString *text = [NSMutableString stringWithFormat:@"%llu", n];
    for (NSInteger at = (NSInteger)text.length - 3; at > 0; at -= 3) [text insertString:@"," atIndex:at];
    return text;
}

static NSString *size_text(uint64_t bytes) {
    if (bytes < 1000) return [NSString stringWithFormat:@"%llu byte%s", bytes, bytes == 1 ? "" : "s"];
    static const char *const UNITS[] = {"KB", "MB", "GB", "TB", "PB", "EB"};
    double n = bytes / 1000.0;
    int unit = 0;
    while (n >= 999.5 && unit < 5) { n /= 1000; unit++; }
    return [NSString stringWithFormat:n < 10 ? @"%.1f %s" : @"%.0f %s", n, UNITS[unit]];
}

static NSString *many(uint64_t n, NSString *what) { return [NSString stringWithFormat:@"%@ %@%s", number(n), what, n == 1 ? "" : "s"]; }

// Starts a page with the line above the content: the format, then `about`.
static NSMutableData *start(NSString *format, NSString *about) {
    NSMutableData *page = [NSMutableData dataWithCapacity:256 << 10];
    ab_markup(page, STYLE);
    ab_markup(page, "<header><b>");
    escape_string(page, format);
    ab_markup(page, "</b>");
    escape_string(page, about);
    ab_markup(page, "</header>");
    return page;
}

static void note(NSMutableData *page, NSString *text) {
    if (text.length == 0) return;
    ab_markup(page, "<div class=note>");
    escape_string(page, text);
    ab_markup(page, "</div>");
}

// What is shown of a file ------------------------------------------------------------------------

@interface Input : NSObject
@property NSURL *url;
@property NSString *name;    // without the ending of a compressed file
@property NSString *packing; // such as `gzip`, or nil
@property NSData *data;
@property uint64_t size;     // on disk
@property BOOL cut;          // there is more than `data`
@end
@implementation Input
- (NSString *)ending { return self.name.pathExtension.lowercaseString; }
- (NSString *)format:(NSString *)format { return self.packing ? [NSString stringWithFormat:@"%@ in %@", format, self.packing] : format; }
// Up to `most` bytes, ending with a whole line if there is more.
- (NSData *)lines:(size_t)most cut:(BOOL *)cut {
    size_t len = MIN(self.data.length, most);
    *cut = self.cut || len < self.data.length;
    if (*cut) {
        const uint8_t *b = self.data.bytes;
        size_t end = len;
        while (end > 0 && b[end - 1] != '\n') end--;
        // One endless line is cut anywhere.
        if (end > 0) len = end;
    }
    return [self.data subdataWithRange:NSMakeRange(0, len)];
}
- (BOOL)starts:(const char *)magic length:(size_t)n at:(size_t)at {
    return self.data.length >= at + n && memcmp((const uint8_t *)self.data.bytes + at, magic, n) == 0;
}
@end

// UTF-16 text becomes UTF-8, as in the app.
static NSData *to_utf8(NSData *data) {
    const uint8_t *b = data.bytes;
    if (data.length < 2 || !((b[0] == 0xff && b[1] == 0xfe) || (b[0] == 0xfe && b[1] == 0xff))) return data;
    NSStringEncoding from = b[0] == 0xff ? NSUTF16LittleEndianStringEncoding : NSUTF16BigEndianStringEncoding;
    NSString *text = [[NSString alloc] initWithData:[data subdataWithRange:NSMakeRange(2, (data.length - 2) & ~1ul)] encoding:from];
    return [text dataUsingEncoding:NSUTF8StringEncoding allowLossyConversion:YES] ?: data;
}

// Packed answers of the core ---------------------------------------------------------------------

typedef struct { const uint8_t *at, *end; } Reader;
static uint64_t take(Reader *r, size_t n) {
    uint64_t v = 0;
    if ((size_t)(r->end - r->at) < n) { r->at = r->end; return 0; }
    memcpy(&v, r->at, n);
    r->at += n;
    return v;
}
static void skip(Reader *r, size_t n) { r->at += MIN(n, (size_t)(r->end - r->at)); }
static Reader field(Reader *r) {
    size_t n = MIN(take(r, 4), (uint64_t)(r->end - r->at));
    Reader f = {r->at, r->at + n};
    r->at += n;
    return f;
}
static NSString *string(Reader f) { return [[NSString alloc] initWithBytes:f.at length:f.end - f.at encoding:NSUTF8StringEncoding] ?: @""; }

static NSData *fill(uint64_t (^call)(uint8_t *out, size_t len)) {
    NSMutableData *out = [NSMutableData dataWithLength:64 << 10];
    for (;;) {
        uint64_t need = call(out.mutableBytes, out.length);
        if (blood_last_trap_code() != 0) return nil;
        BOOL fits = need <= out.length;
        out.length = need;
        if (fits) return out;
    }
}

// Tables -----------------------------------------------------------------------------------------

// The header of a table, up to its rows.
static void columns(NSMutableData *page, NSArray<NSString *> *names, const BOOL *numeric, BOOL only) {
    ab_markup(page, only ? "<table class=only><tr><th class=i>" : "<table><tr><th class=i>");
    [names enumerateObjectsUsingBlock:^(NSString *name, NSUInteger c, BOOL *stop) {
        ab_markup(page, numeric[c] ? "<th class=r>" : "<th>");
        escape_string(page, name);
    }];
}

static void row_start(NSMutableData *page, uint64_t n) {
    char text[48];
    snprintf(text, sizeof text, "<tr><td class=i>%llu", n);
    ab_markup(page, text);
}

// The page for what the core reads as a table, or nil when it isn't one.
static NSData *table(Input *in, NSData *data, BOOL cut) {
    const uint8_t *file = data.bytes, *name = (const uint8_t *)in.name.UTF8String;
    size_t len = data.length;
    uint64_t doc = ev_open(file, len, name, strlen((const char *)name), 0, 0);
    if (blood_last_trap_code() != 0) return nil;
    NSData *info = fill(^(uint8_t *out, size_t n) { return ev_info(doc, file, len, out, n); });
    NSData *rows = fill(^(uint8_t *out, size_t n) { return ev_rows(doc, file, len, 0, MAX_ROWS, out, n); });
    ev_close(doc);
    Reader r = {info.bytes, (const uint8_t *)info.bytes + info.length};
    if (!info || !rows || take(&r, 1) != 0) return nil;
    skip(&r, 1);
    uint64_t total = take(&r, 8);
    NSString *format = string(field(&r)), *why = string(field(&r));
    uint32_t width = (uint32_t)take(&r, 4);
    NSMutableArray *names = [NSMutableArray array];
    BOOL numeric[MAX_COLUMNS] = {0};
    for (uint32_t c = 0; c < width && r.at < r.end; c++) {
        NSString *column = string(field(&r));
        BOOL n = take(&r, 1) != 0;
        if (c < MAX_COLUMNS) { [names addObject:column]; numeric[c] = n; }
    }
    BOOL archive = [format containsString:@"archive"], parquet = [format hasPrefix:@"Parquet"];
    NSString *what = archive ? @"item" : parquet ? @"column" : @"row";
    NSMutableArray *about = [NSMutableArray array];
    if (cut) [about addObject:[NSString stringWithFormat:@"The first %@", many(MIN(total, MAX_ROWS), what)]];
    else if (total > MAX_ROWS) [about addObject:[NSString stringWithFormat:@"The first %d of %@", MAX_ROWS, many(total, what)]];
    else [about addObject:many(total, what)];
    if (!archive && !parquet) [about addObject:width > MAX_COLUMNS ? [NSString stringWithFormat:@"the first %d of %@", MAX_COLUMNS, many(width, @"column")] : many(width, @"column")];
    [about addObject:size_text(in.size)];
    NSMutableData *page = start([in format:format], [about componentsJoinedByString:@" · "]);
    // Where the start of a file stops says nothing about the file.
    if (!cut) note(page, why);
    columns(page, names, numeric, YES);
    r = (Reader){rows.bytes, (const uint8_t *)rows.bytes + rows.length};
    for (uint64_t i = 1; r.at < r.end; i++) {
        skip(&r, 8);
        uint32_t cells = (uint32_t)take(&r, 4);
        row_start(page, i);
        for (uint32_t c = 0; c < cells; c++) {
            Reader f = field(&r);
            if (c >= names.count) continue;
            ab_markup(page, numeric[c] ? "<td class=r>" : "<td>");
            if ((archive || parquet) && numeric[c]) escape_string(page, size_text(string(f).longLongValue));
            else ab_escape(page, f.at, f.end - f.at, MAX_CELL);
        }
    }
    ab_markup(page, "</table>");
    return page;
}

// The list of files at the end of a ZIP archive, or nil when it can't be read. The core copies every
// packed file out of the archive, which is too much for an extension.
static uint64_t little(const uint8_t *b, size_t n) {
    uint64_t v = 0;
    memcpy(&v, b, n);
    return v;
}

static NSData *zip_list(Input *in) {
    const uint8_t *file = in.data.bytes;
    size_t len = in.data.length;
    if (len < 22) return nil;
    // The end record is the last thing in the file but for a comment of up to 64 KB.
    size_t end = len - 22, last = end > 65535 ? end - 65535 : 0;
    while (memcmp(file + end, "PK\5\6", 4) != 0) if (end-- == last) return nil;
    uint64_t total = little(file + end + 10, 2), at = little(file + end + 16, 4);
    if ((total == 0xffff || at == 0xffffffff) && end >= 20 && memcmp(file + end - 20, "PK\6\7", 4) == 0) {
        uint64_t large = little(file + end - 12, 8);
        if (large > len || len - large < 56 || memcmp(file + large, "PK\6\6", 4) != 0) return nil;
        total = little(file + large + 32, 8);
        at = little(file + large + 48, 8);
    }
    uint64_t shown = MIN(total, MAX_ROWS);
    NSString *about = total > shown ? [NSString stringWithFormat:@"The first %@ of %@", number(shown), many(total, @"item")] : many(total, @"item");
    NSMutableData *page = start([in format:@"ZIP archive"], [NSString stringWithFormat:@"%@ · %@", about, size_text(in.size)]);
    columns(page, @[ @"Name", @"Size", @"Compressed" ], (BOOL[]){NO, YES, YES}, YES);
    for (uint64_t i = 1; i <= shown; i++) {
        if (at > len || len - at < 46 || memcmp(file + at, "PK\1\2", 4) != 0) return nil;
        uint64_t packed = little(file + at + 20, 4), size = little(file + at + 24, 4);
        size_t name = little(file + at + 28, 2), more = little(file + at + 30, 2), comment = little(file + at + 32, 2);
        if (len - at - 46 < name + more + comment) return nil;
        const uint8_t *text = file + at + 46;
        // Sizes over 4 GB are in a field of their own, those that need it in this order.
        for (size_t x = 0; x + 4 <= more;) {
            const uint8_t *f = text + name + x;
            size_t n = little(f + 2, 2), used = 4;
            if (x + 4 + n > more) break;
            if (little(f, 2) == 1) {
                if (size == 0xffffffff && used + 8 <= 4 + n) { size = little(f + used, 8); used += 8; }
                if (packed == 0xffffffff && used + 8 <= 4 + n) packed = little(f + used, 8);
            }
            x += 4 + n;
        }
        row_start(page, i);
        ab_markup(page, "<td>");
        ab_escape(page, text, name, MAX_CELL);
        for (int c = 0; c < 2; c++) {
            ab_markup(page, "<td class=r>");
            escape_string(page, size_text(c == 0 ? size : packed));
        }
        at += 46 + name + more + comment;
    }
    ab_markup(page, "</table>");
    return page;
}

// Databases are read by macOS's SQLite, not by the core: it reads only the pages it needs.
// A damaged database can hold names that aren't UTF-8.
static NSString *from_sqlite(const char *text) { return text ? [NSString stringWithUTF8String:text] ?: @"" : @""; }

static int out_of_time(void *end) { return CFAbsoluteTimeGetCurrent() > *(double *)end; }

static NSData *database(Input *in) {
    sqlite3 *db = NULL;
    // `immutable` reads the file alone, because the sandbox gives no others such as its journal.
    NSString *path = [in.url.path stringByAddingPercentEncodingWithAllowedCharacters:NSCharacterSet.URLPathAllowedCharacterSet];
    NSString *uri = [NSString stringWithFormat:@"file:%@?mode=ro&immutable=1", path];
    double end = CFAbsoluteTimeGetCurrent() + 0.6;
    NSMutableArray *names = [NSMutableArray array];
    sqlite3_stmt *q = NULL;
    int state = sqlite3_open_v2(uri.UTF8String, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, NULL);
    if (state == SQLITE_OK) {
        sqlite3_exec(db, "PRAGMA hard_heap_limit=40000000", NULL, NULL, NULL);
        // The file can hold views and functions made to do harm.
        sqlite3_db_config(db, SQLITE_DBCONFIG_DEFENSIVE, 1, NULL);
        sqlite3_db_config(db, SQLITE_DBCONFIG_TRUSTED_SCHEMA, 0, NULL);
        sqlite3_limit(db, SQLITE_LIMIT_LENGTH, 16 << 20);
        sqlite3_progress_handler(db, 1000, out_of_time, &end);
        state = sqlite3_prepare_v2(db, "SELECT name FROM sqlite_schema WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' ORDER BY type, name", -1, &q, NULL);
    }
    while (state == SQLITE_OK && sqlite3_step(q) == SQLITE_ROW) [names addObject:from_sqlite((const char *)sqlite3_column_text(q, 0))];
    if (state == SQLITE_OK) state = sqlite3_finalize(q);
    NSString *about = [NSString stringWithFormat:@"%@ · %@", many(names.count, @"table"), size_text(in.size)];
    if (names.count > MAX_TABLES) about = [NSString stringWithFormat:@"The first %d of %@", MAX_TABLES, about];
    NSMutableData *page = start(@"SQLite", about);
    if (state != SQLITE_OK) note(page, [NSString stringWithFormat:@"This database can't be read: %s.", sqlite3_errmsg(db)]);
    int most = names.count == 1 ? MAX_ROWS : names.count < 5 ? 100 : 20;
    for (NSString *name in [names subarrayWithRange:NSMakeRange(0, MIN(names.count, MAX_TABLES))]) {
        ab_markup(page, "<h2>");
        escape_string(page, name);
        ab_markup(page, "</h2>");
        char *sql = sqlite3_mprintf("SELECT * FROM \"%w\" LIMIT %d", name.UTF8String, most + 1);
        state = sqlite3_prepare_v2(db, sql, -1, &q, NULL);
        sqlite3_free(sql);
        if (state != SQLITE_OK) { note(page, [NSString stringWithFormat:@"This table can't be read: %s.", sqlite3_errmsg(db)]); continue; }
        int width = MIN(sqlite3_column_count(q), MAX_COLUMNS), rows = 0;
        NSMutableArray *heads = [NSMutableArray array];
        BOOL numeric[MAX_COLUMNS] = {0};
        while ((state = sqlite3_step(q)) == SQLITE_ROW && rows < most) {
            if (rows == 0) {
                for (int c = 0; c < width; c++) {
                    [heads addObject:from_sqlite(sqlite3_column_name(q, c))];
                    int type = sqlite3_column_type(q, c);
                    numeric[c] = type == SQLITE_INTEGER || type == SQLITE_FLOAT;
                }
                columns(page, heads, numeric, NO);
            }
            row_start(page, ++rows);
            for (int c = 0; c < width; c++) {
                ab_markup(page, numeric[c] ? "<td class=r>" : "<td>");
                if (sqlite3_column_type(q, c) == SQLITE_BLOB) {
                    ab_markup(page, "<i class=d>");
                    escape_string(page, many(sqlite3_column_bytes(q, c), @"byte"));
                    ab_markup(page, "</i>");
                } else {
                    const uint8_t *text = sqlite3_column_text(q, c);
                    ab_escape(page, text, text ? sqlite3_column_bytes(q, c) : 0, MAX_CELL);
                }
            }
        }
        if (rows == 0 && state == SQLITE_DONE) {
            for (int c = 0; c < width; c++) [heads addObject:from_sqlite(sqlite3_column_name(q, c))];
            columns(page, heads, numeric, NO);
        }
        if (heads.count > 0) ab_markup(page, "</table>");
        if (state == SQLITE_ROW) note(page, [NSString stringWithFormat:@"Only the first %d rows are shown.", most]);
        else if (state == SQLITE_INTERRUPT) note(page, @"Reading this table takes too long for a preview.");
        else if (state != SQLITE_DONE) note(page, [NSString stringWithFormat:@"The rest can't be read: %s.", sqlite3_errmsg(db)]);
        else if (rows == 0) note(page, @"This table is empty.");
        sqlite3_finalize(q);
    }
    sqlite3_close(db);
    return page;
}

// Text and bytes ---------------------------------------------------------------------------------

static NSData *source(Input *in, NSString *format, NSString *why) {
    BOOL cut;
    NSData *all = [in lines:TEXT_HEAD cut:&cut];
    const uint8_t *text = all.bytes;
    size_t len = all.length, at = len >= 3 && memcmp(text, "\xef\xbb\xbf", 3) == 0 ? 3 : 0;
    // Lines over the limit are cut before they get their colours.
    NSMutableData *shown = [NSMutableData dataWithCapacity:len];
    int lines = 0;
    while (at < len && lines < MAX_LINES) {
        const uint8_t *nl = memchr(text + at, '\n', len - at);
        size_t end = nl ? nl - text : len, stop = MIN(end, at + MAX_LINE);
        while (stop < end && (text[stop] & 0xc0) == 0x80) stop--;
        [shown appendBytes:text + at length:stop - at];
        if (stop < end) [shown appendBytes:"…" length:3];
        [shown appendBytes:"\n" length:1];
        at = end + 1;
        lines++;
    }
    cut = cut || at < len;
    NSString *about = [NSString stringWithFormat:@"%@%@ · %@", cut ? @"The first " : @"", many(lines, @"line"), size_text(in.size)];
    NSMutableData *page = start([in format:format], about);
    note(page, why);
    ab_markup(page, "<div class=code><pre>");
    char n[16];
    for (int i = 1; i <= lines; i++) { snprintf(n, sizeof n, "%d\n", i); ab_markup(page, n); }
    ab_markup(page, "</pre><pre>");
    ab_colours(page, shown.bytes, shown.length, in.name);
    ab_markup(page, "</pre></div>");
    return page;
}

static NSData *dump(Input *in, NSString *format, NSString *why) {
    NSData *head = [in.data subdataWithRange:NSMakeRange(0, MIN(in.data.length, HEX_HEAD))];
    const uint8_t *file = head.bytes;
    uint64_t doc = ev_open(file, head.length, (const uint8_t *)"", 0, 0, 2);
    NSData *rows = fill(^(uint8_t *out, size_t n) { return ev_rows(doc, file, head.length, 0, HEX_HEAD / 16, out, n); });
    ev_close(doc);
    NSString *size = size_text(in.size);
    BOOL cut = in.cut || head.length < in.data.length;
    NSMutableData *page = start([in format:format], cut ? [NSString stringWithFormat:@"The first %@ bytes of %@", number(head.length), size] : size);
    note(page, why);
    ab_markup(page, "<pre class=hex>");
    Reader r = {rows.bytes, (const uint8_t *)rows.bytes + rows.length};
    while (r.at < r.end) {
        skip(&r, 12); // the row's place and its one field
        Reader f = field(&r);
        size_t n = f.end - f.at, place = MIN(n, 8), letters = MIN(n, 60);
        ab_markup(page, "<i class=d>");
        ab_escape(page, f.at, place, SIZE_MAX);
        ab_markup(page, "</i>");
        ab_escape(page, f.at + place, letters - place, SIZE_MAX);
        ab_markup(page, "<i class=s>");
        ab_escape(page, f.at + letters, n - letters, SIZE_MAX);
        ab_markup(page, "</i>\n");
    }
    ab_markup(page, "</pre>");
    return page;
}

// Trees ------------------------------------------------------------------------------------------

typedef struct {
    const Node *nodes;
    size_t count, text_len, extra_len;
    const uint8_t *text, *extra;
    int left; // how many more nodes the page takes
    BOOL cut; // the lists open at the end of the text go on after it
} Tree;

static void place(NSMutableData *page, const Tree *t, uint32_t at, uint32_t len, size_t most) {
    BOOL own = at < t->text_len || len == 0;
    size_t from = own ? at : at - t->text_len, all = own ? t->text_len : t->extra_len;
    if (from <= all && len <= all - from) ab_escape(page, (own ? t->text : t->extra) + from, len, most);
}

static void node(NSMutableData *page, Tree *t, size_t i, int depth);

static NSString *held(const Tree *t, Node n, uint64_t count) {
    return [number(count) stringByAppendingString:t->cut && n.end == t->count ? @"…" : @""];
}

static void children(NSMutableData *page, Tree *t, size_t i, int depth) {
    uint32_t count = t->nodes[i].value_len, shown = 0;
    // The outer levels are what a file is about, so they get more room.
    uint32_t most = depth < 2 ? 1000 : MAX_ITEMS;
    if (depth < MAX_DEPTH)
        for (size_t c = i + 1; c < t->nodes[i].end && shown < most && t->left > 0; c = MAX(t->nodes[c].end, c + 1), shown++) node(page, t, c, depth + 1);
    if (shown == count) return;
    ab_markup(page, "<p class=d>");
    escape_string(page, [NSString stringWithFormat:@"%@ more", held(t, t->nodes[i], count - shown)]);
    ab_markup(page, "</p>");
}

static void node(NSMutableData *page, Tree *t, size_t i, int depth) {
    static const char *const KINDS[] = {"d", "d", "s", "n", "w", "w", "n", "w", "d"};
    Node n = t->nodes[i];
    int kind = MIN(n.shape & 127, 8);
    BOOL holds = kind < 2 && n.value_len > 0;
    t->left--;
    ab_markup(page, holds ? "<details open><summary>" : "<p>");
    if (n.key_len == UINT32_MAX) {
        char index[32];
        snprintf(index, sizeof index, "<i class=d>%u</i> ", n.key_at);
        ab_markup(page, index);
    } else if (i > 1 || n.key_len > 0) {
        ab_markup(page, "<i class=k>");
        place(page, t, n.key_at, n.key_len, MAX_CELL);
        ab_markup(page, "</i><i class=d>:</i> ");
    }
    if (kind < 2) {
        ab_markup(page, kind == 0 ? "<i class=d>{" : "<i class=d>[");
        if (holds) escape_string(page, held(t, n, n.value_len));
        ab_markup(page, kind == 0 ? "}</i>" : "]</i>");
    } else {
        ab_markup(page, "<i class=");
        ab_markup(page, KINDS[kind]);
        ab_markup(page, ">");
        if (n.value_len == 0) ab_markup(page, kind == 5 ? "null" : "&quot;&quot;");
        else place(page, t, n.value_at, n.value_len, MAX_CELL * 3);
        ab_markup(page, "</i>");
    }
    if (!holds) { ab_markup(page, "</p>"); return; }
    ab_markup(page, "</summary><div>");
    children(page, t, i, depth);
    ab_markup(page, "</div></details>");
}

// The page for a data file, or nil and the reason when it can't be read as one.
static NSData *tree(Input *in, NSData *data, BOOL cut, NSString **why) {
    const uint8_t *name = (const uint8_t *)in.name.UTF8String;
    uint64_t handle = ev_tree(data.bytes, data.length, name, strlen((const char *)name));
    if (blood_last_trap_code() != 0) { *why = @"The file can't be read."; return nil; }
    NSData *info = fill(^(uint8_t *out, size_t n) { return ev_tree_info(handle, out, n); });
    if (!info) { ev_tree_close(handle); *why = @"The file can't be read."; return nil; }
    Reader r = {info.bytes, (const uint8_t *)info.bytes + info.length};
    size_t count = take(&r, 8), marks = take(&r, 8), extra = take(&r, 8);
    skip(&r, 1);
    uint64_t error_at = take(&r, 8);
    NSString *error = string(field(&r)), *format = string(field(&r));
    NSMutableData *nodes = [NSMutableData dataWithLength:count * sizeof(Node)], *more = [NSMutableData dataWithLength:extra];
    NSMutableData *unused = [NSMutableData dataWithLength:marks * sizeof(Mark)];
    ev_tree_take(handle, nodes.mutableBytes, count, unused.mutableBytes, marks, more.mutableBytes, extra);
    if (blood_last_trap_code() != 0) { *why = @"The file can't be read."; return nil; }
    if (error.length > 0 && !cut) {
        uint64_t line = 1;
        const uint8_t *b = data.bytes;
        for (uint64_t i = 0; i < MIN(error_at, data.length); i++) line += b[i] == '\n';
        *why = [NSString stringWithFormat:@"Line %@: %@", number(line), error];
        return nil;
    }
    Tree t = {nodes.bytes, count, data.length, extra, data.bytes, more.bytes, MAX_NODES, cut};
    if (count < 2) { *why = @""; return nil; }
    NSMutableData *body = [NSMutableData data];
    // Node 0 is the list of documents in the file, which is mostly one.
    if (t.nodes[0].value_len > 1) children(body, &t, 0, 0);
    else {
        Node *root = (Node *)nodes.mutableBytes + 1;
        root->key_len = 0;
        node(body, &t, 1, 1);
    }
    NSString *about = size_text(in.size);
    if (cut) about = [NSString stringWithFormat:@"The first %@ of %@", size_text(data.length), about];
    NSMutableData *page = start([in format:format], t.left <= 0 ? [about stringByAppendingFormat:@" · the first %@ values", number(MAX_NODES)] : about);
    ab_markup(page, "<div class=tree>");
    [page appendData:body];
    ab_markup(page, "</div>");
    return page;
}

// Choosing ---------------------------------------------------------------------------------------

static BOOL one_of(NSString *ending, NSString *list) {
    return ending.length > 0 && [[list componentsSeparatedByString:@" "] containsObject:ending];
}

static BOOL is_binary(NSData *data) {
    const uint8_t *b = data.bytes;
    size_t odd = 0, n = MIN(data.length, 8192);
    for (size_t i = 0; i < n; i++) {
        if (b[i] == 0) return YES;
        odd += b[i] < 32 && !strchr("\n\r\t\f\x1b", b[i]);
    }
    return odd * 50 > n;
}

static NSString *text_name(Input *in) {
    static NSDictionary *names;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        names = @{@"js": @"JavaScript", @"mjs": @"JavaScript", @"cjs": @"JavaScript", @"py": @"Python", @"rb": @"Ruby", @"rs": @"Rust", @"go": @"Go",
                  @"c": @"C", @"h": @"C header", @"cpp": @"C++", @"cc": @"C++", @"hpp": @"C++ header", @"m": @"Objective-C", @"mm": @"Objective-C++",
                  @"java": @"Java", @"kt": @"Kotlin", @"kts": @"Kotlin", @"swift": @"Swift", @"lua": @"Lua", @"sh": @"Shell", @"bash": @"Shell",
                  @"zsh": @"Shell", @"pl": @"Perl", @"cs": @"C#", @"dart": @"Dart", @"ex": @"Elixir", @"exs": @"Elixir", @"vue": @"Vue",
                  @"svelte": @"Svelte", @"scala": @"Scala", @"hs": @"Haskell", @"blood": @"Blood", @"zig": @"Zig", @"nix": @"Nix", @"tf": @"Terraform",
                  @"graphql": @"GraphQL", @"proto": @"Protocol Buffers", @"properties": @"Properties", @"diff": @"Changes", @"patch": @"Changes",
                  @"yml": @"YAML", @"conf": @"Settings", @"lock": @"Lock file", @"cmake": @"CMake", @"gradle": @"Gradle", @"ps1": @"PowerShell"};
    });
    NSString *ending = in.ending;
    return ending.length == 0 ? @"Text" : names[ending] ?: ending.uppercaseString;
}

// The start of an xz file's content. The core reads those only as a whole.
static NSData *xz_start(NSData *file, size_t most) {
    NSMutableData *out = [NSMutableData dataWithLength:most];
    compression_stream s;
    if (compression_stream_init(&s, COMPRESSION_STREAM_DECODE, COMPRESSION_LZMA) != COMPRESSION_STATUS_OK) return [NSData data];
    s.src_ptr = file.bytes;
    s.src_size = file.length;
    s.dst_ptr = out.mutableBytes;
    s.dst_size = most;
    while (s.dst_size > 0 && compression_stream_process(&s, COMPRESSION_STREAM_FINALIZE) == COMPRESSION_STATUS_OK) {}
    out.length = most - s.dst_size;
    compression_stream_destroy(&s);
    return out;
}

static NSData *unpack(NSData *file, NSString *packing, size_t most) {
    if ([packing isEqual:@"xz"]) return xz_start(file, most);
    NSMutableData *out = [NSMutableData dataWithLength:most];
    out.length = MIN(ev_unpack_start(file.bytes, file.length, out.mutableBytes, most), most);
    return out;
}

static BOOL is_tar(Input *in) { return [in starts:"ustar" length:5 at:257]; }

static NSData *page_of(Input *in) {
    NSString *packing = [in starts:"\x1f\x8b" length:2 at:0] ? @"gzip" : [in starts:"\x28\xb5\x2f\xfd" length:4 at:0] ? @"zstd" : [in starts:"\xfd" "7zXZ" length:5 at:0] ? @"xz" : nil;
    if (packing && !in.packing) {
        Input *inner = [Input new];
        inner.url = in.url;
        inner.size = in.size;
        inner.packing = packing;
        inner.name = in.name.stringByDeletingPathExtension;
        size_t most = HEAD;
        inner.data = unpack(in.data, packing, most);
        if (is_tar(inner) && inner.data.length == most) inner.data = unpack(in.data, packing, most = TAR_HEAD);
        if (inner.data.length == 0) return dump(in, packing, @"This file can't be unpacked.");
        inner.cut = inner.data.length == most;
        return page_of(inner);
    }
    if (in.packing) in.data = to_utf8(in.data);
    if ([in starts:"SQLite format 3\0" length:16 at:0] && !in.packing) return database(in);
    BOOL zip = [in starts:"PK\3\4" length:4 at:0] || [in starts:"PK\5\6" length:4 at:0], parquet = [in starts:"PAR1" length:4 at:0];
    if (zip || parquet || is_tar(in)) {
        // Their directory is at the end, or spread over the file.
        NSData *page = zip ? zip_list(in) : in.cut && parquet ? nil : table(in, in.data, in.cut);
        if (page) return page;
        return dump(in, zip ? @"ZIP archive" : parquet ? @"Parquet" : @"TAR archive", @"This file can't be read. It may be damaged.");
    }
    NSString *ending = in.ending, *why = nil;
    BOOL cut = NO;
    if ([in starts:"bplist0" length:7 at:0]) {
        if (in.cut || in.data.length > MAX_PLIST) return dump(in, @"Property list", @"This property list is too large for a preview.");
        return tree(in, in.data, NO, &why) ?: dump(in, @"Property list", why);
    }
    if (is_binary(in.data)) {
        // The core knows many formats by their first bytes. It only gets those, so nothing is unpacked here.
        NSData *head = [in.data subdataWithRange:NSMakeRange(0, MIN(in.data.length, HEX_HEAD))];
        uint64_t doc = ev_open(head.bytes, head.length, (const uint8_t *)"", 0, 0, 0);
        if (blood_last_trap_code() != 0) return dump(in, @"Binary", nil);
        NSData *info = fill(^(uint8_t *out, size_t n) { return ev_info(doc, head.bytes, head.length, out, n); });
        ev_close(doc);
        Reader r = {info.bytes, (const uint8_t *)info.bytes + info.length};
        skip(&r, 10); // the kind, the header and the count of rows
        NSString *format = string(field(&r));
        return dump(in, format.length > 0 ? [format stringByReplacingOccurrencesOfString:@", as binary" withString:@""] : @"Binary", nil);
    }
    if (one_of(ending, @"csv tsv tab psv jsonl ndjson")) {
        NSData *head = [in lines:HEAD cut:&cut];
        NSData *page = head.length > 0 ? table(in, head, cut) : nil;
        if (page) return page;
    }
    if (one_of(ending, @"json geojson ipynb har webmanifest jsonl ndjson plist")) {
        NSData *head = [in lines:HEAD cut:&cut];
        NSData *page = tree(in, head, cut, &why);
        if (page) return page;
    }
    return source(in, text_name(in), why);
}

NSData *ab_page(NSURL *url, NSError **error) {
    int file = open(url.fileSystemRepresentation, O_RDONLY | O_CLOEXEC);
    struct stat about;
    if (file < 0 || fstat(file, &about) != 0 || !S_ISREG(about.st_mode)) {
        if (error) *error = [NSError errorWithDomain:NSPOSIXErrorDomain code:file < 0 ? errno : EISDIR userInfo:nil];
        if (file >= 0) close(file);
        return nil;
    }
    Input *in = [Input new];
    in.url = url;
    in.name = url.lastPathComponent;
    in.size = about.st_size;
    if (in.size <= HEAD) {
        // Read, so that a program that saves over the file can't change it under the parser.
        NSMutableData *all = [NSMutableData dataWithLength:in.size];
        ssize_t got = pread(file, all.mutableBytes, all.length, 0);
        all.length = MAX(got, 0);
        in.data = to_utf8(all);
    } else {
        void *map = mmap(NULL, in.size, PROT_READ, MAP_PRIVATE, file, 0);
        if (map == MAP_FAILED) {
            if (error) *error = [NSError errorWithDomain:NSPOSIXErrorDomain code:errno userInfo:nil];
            close(file);
            return nil;
        }
        in.data = [[NSData alloc] initWithBytesNoCopy:map length:in.size deallocator:^(void *b, NSUInteger n) { munmap(b, n); }];
        const uint8_t *b = map;
        if ((b[0] == 0xff && b[1] == 0xfe) || (b[0] == 0xfe && b[1] == 0xff)) {
            in.data = to_utf8([in.data subdataWithRange:NSMakeRange(0, HEAD)]);
            in.cut = YES;
        }
    }
    close(file);
    return page_of(in);
}
