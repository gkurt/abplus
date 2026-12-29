// A few colours for source and config files. The app's own colours come from Rune, which is far too
// big for an extension, so this knows only comments, strings, numbers, keywords, keys and tags.
#import "preview.h"

enum {
    KEYS = 1,       // `name:` and `name =` start a setting
    MANY_LINES = 2, // plain quotes can go on over lines
    TRIPLE = 4,     // """ and '''
    TICKS = 8,      // `text` over many lines
    CHARS = 16,     // ' holds one character, so 'a alone is a lifetime or a label
    TAGS = 32,      // <name attribute="value">
    CHANGES = 64,   // lines that start with + and -
    ANY_CASE = 128, // keywords in upper and lower case
};

typedef struct {
    const char *names; // endings and whole names, in lower case
    const char *line;  // what starts a comment to the end of the line
    const char *open, *close;
    int flags;
    const char *words;
} Language;

#define C_WORDS " if else for while do switch case default break continue return goto const static extern struct union enum typedef sizeof void int char short long float double unsigned signed bool auto inline volatile register true false null nullptr class public private protected virtual override final namespace using template typename new delete this try catch throw operator friend constexpr explicit export import abstract interface extends implements package throws instanceof synchronized transient native super boolean byte record sealed permits var val fun when object companion data lateinit suspend internal in is as out ref string decimal foreach async await get set yield partial readonly dynamic mixin late required trait def match lazy implicit given "

static const Language LANGUAGES[] = {
    {" rs blood ", "//", "/*", "*/", CHARS | MANY_LINES, " as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while namespace priv fails needs try catch defer and or not is bool char str String u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 Option Result Some None Ok Err Vec Box "},
    {" go ", "//", "/*", "*/", TICKS, " break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var nil true false iota string int int8 int16 int32 int64 uint uint8 uint16 uint32 uint64 byte rune bool error any float32 float64 "},
    {" js mjs cjs jsx tsx vue-script ", "//", "/*", "*/", TICKS, " abstract any as async await boolean break case catch class const constructor continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface is keyof let namespace new null number of private protected public readonly return satisfies set static string super switch this throw true try type typeof undefined unknown var void while yield never "},
    {" swift ", "//", "/*", "*/", TRIPLE, " actor any as associatedtype async await break case catch class continue default defer deinit do else enum extension fallthrough false fileprivate final for func get guard if import in indirect infix init inout internal is lazy let mutating nil nonisolated open operator override private protocol public repeat required rethrows return self Self set some static struct subscript super switch throw throws true try typealias unowned var weak where while Int String Bool Double Float Void Any "},
    {" c h cc cpp cxx hpp hh m mm java kt kts cs dart scala proto gradle groovy zig glsl metal ", "//", "/*", "*/", TRIPLE | CHARS, C_WORDS "@interface @implementation @end @property @class @protocol @selector @autoreleasepool @import id nil YES NO self message service rpc returns repeated optional oneof syntax option fn pub comptime usize u8 u32 u64 i32 i64 "},
    {" php ", "// #", "/*", "*/", MANY_LINES, " abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty enum extends false final finally fn for foreach function global if implements include include_once instanceof insteadof interface isset list match namespace new null or print private protected public readonly require require_once return self static switch this throw trait true try unset use var void while yield int string bool float mixed "},
    {" css scss sass less ", "//", "/*", "*/", KEYS, " @media @import @use @include @mixin @extend @function @return @if @else @each @for @font-face @keyframes @supports @layer @container @forward @charset important "},
    {" py pyi pyw ", "#", 0, 0, TRIPLE, " and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None nonlocal not or pass raise return self True try while with yield int str bool float list dict set tuple "},
    {" rb rake gemspec gemfile rakefile podfile brewfile vagrantfile ", "#", 0, 0, MANY_LINES, " alias and begin break case class def do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield require require_relative attr_accessor attr_reader attr_writer private protected public raise lambda proc "},
    {" ex exs jl ", "#", 0, 0, TRIPLE, " after and begin case catch cond def defmacro defmodule defp defstruct do else end false fn for if import in nil not or quote raise receive require rescue struct true try unless use when with alias function module using const let macro return while elseif mutable nothing "},
    {" sh bash zsh ksh fish command bashrc zshrc profile bash_profile zprofile zshenv ", "#", 0, 0, MANY_LINES, " if then else elif fi for in do done while until case esac function return exit break continue local export readonly declare typeset unset shift set source alias eval exec trap cd echo printf read test true false end switch begin "},
    {" dockerfile containerfile ", "#", 0, 0, 0, " FROM RUN CMD LABEL EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG ONBUILD STOPSIGNAL HEALTHCHECK SHELL AS "},
    {" makefile gnumakefile mk cmake cmakelists.txt justfile ", "#", 0, 0, KEYS, " ifeq ifneq ifdef ifndef else endif include define endef export unexport override if elseif endif() foreach endforeach function endfunction set add_executable add_library target_link_libraries find_package project "},
    {" pl pm r ps1 psm1 nix graphql gql ", "#", 0, 0, MANY_LINES, " my our sub use package if elsif elseif else unless while until for foreach return last next and or not function library require TRUE FALSE NULL NA in repeat param begin process end try catch finally let rec with inherit import then type query mutation subscription input enum interface union scalar fragment on implements true false null extend schema directive "},
    {" tf hcl tfvars ", "# //", "/*", "*/", KEYS, " resource variable output provider module data locals terraform for_each for in if true false null dynamic string number bool list map object "},
    {" yaml yml ", "#", 0, 0, KEYS, " true false null yes no on off "},
    {" toml lock ", "#", 0, 0, KEYS | TRIPLE, " true false inf nan "},
    {" ini conf cfg cnf config editorconfig gitconfig gitmodules npmrc env properties service desktop gitignore dockerignore gitattributes ", "# ;", 0, 0, KEYS, " true false yes no on off null export "},
    {" json jsonc json5 jsonl ndjson geojson ipynb har webmanifest ", "//", "/*", "*/", KEYS, " true false null "},
    {" sql ", "--", "/*", "*/", MANY_LINES | ANY_CASE, " select from where and or not in is null as on join left right inner outer full cross group by order having limit offset insert into values update set delete create table view index trigger function procedure drop alter add column primary key foreign references unique default check constraint if exists begin commit rollback transaction case when then else end union all distinct between like asc desc with recursive returning grant revoke integer int bigint text varchar char boolean timestamp date numeric real float serial true false using cascade language returns return declare replace temporary temp "},
    {" lua ", "--", "--[[", "]]", 0, " and break do else elseif end false for function goto if in local nil not or repeat return then true until while self "},
    {" hs elm ", "--", "{-", "-}", CHARS, " case class data default deriving do else if import in infix infixl infixr instance let module newtype of then type where exposing as port alias qualified forall "},
    {" clj cljs edn lisp el scm ", ";", 0, 0, MANY_LINES, " def defn defmacro defn- let fn if when cond do loop recur ns require import true false nil for doseq map filter reduce defun setq lambda progn define quote "},
    {" xml xsd xsl xslt rss atom plist svg html xhtml vue svelte csproj storyboard xib kml gpx opml entitlements ", 0, "<!--", "-->", TAGS, ""},
    {" diff patch ", 0, 0, 0, CHANGES, ""},
};

static bool listed(const char *list, const char *word) {
    char key[64];
    return snprintf(key, sizeof key, " %s ", word) < (int)sizeof key && strstr(list, key);
}

static const Language *language(NSString *name, const uint8_t *text, size_t len) {
    NSString *lower = name.lowercaseString;
    if ([lower hasPrefix:@"."]) lower = [lower substringFromIndex:1];
    if ([lower hasPrefix:@"env."]) lower = @"env";
    if ([lower hasPrefix:@"dockerfile."]) lower = @"dockerfile";
    for (NSString *key in @[ lower, lower.pathExtension ]) {
        if (key.length == 0 || [key containsString:@" "]) continue;
        for (size_t i = 0; i < sizeof LANGUAGES / sizeof *LANGUAGES; i++)
            if (listed(LANGUAGES[i].names, key.UTF8String)) return &LANGUAGES[i];
    }
    // A script without an ending names its program: `#!/usr/bin/env python3`.
    if (len < 3 || memcmp(text, "#!", 2) != 0) return NULL;
    const uint8_t *end = memchr(text, '\n', MIN(len, 200));
    NSString *first = [[NSString alloc] initWithBytes:text length:end ? end - text : MIN(len, 200) encoding:NSISOLatin1StringEncoding];
    static const char *PROGRAMS[][2] = {{"python", "a.py"}, {"ruby", "a.rb"}, {"node", "a.js"}, {"deno", "a.js"}, {"bun", "a.js"},
                                        {"perl", "a.pl"},   {"php", "a.php"}, {"lua", "a.lua"}, {"swift", "a.swift"}, {"sh", "a.sh"}};
    for (size_t i = 0; i < sizeof PROGRAMS / sizeof *PROGRAMS; i++)
        if ([first containsString:@(PROGRAMS[i][0])]) return language(@(PROGRAMS[i][1]), NULL, 0);
    return NULL;
}

static bool at_text(const uint8_t *text, size_t len, size_t i, const char *what) {
    size_t n = what ? strlen(what) : 0;
    return n > 0 && i + n <= len && memcmp(text + i, what, n) == 0;
}

static size_t find(const uint8_t *text, size_t len, size_t i, const char *what) {
    const void *at = i < len ? memmem(text + i, len - i, what, strlen(what)) : NULL;
    return at ? (const uint8_t *)at - text + strlen(what) : len;
}

static size_t line_end(const uint8_t *text, size_t len, size_t i) {
    const void *at = i < len ? memchr(text + i, '\n', len - i) : NULL;
    return at ? (const uint8_t *)at - text : len;
}

static bool is_word(uint8_t c) { return isalnum(c) || c == '_' || c == '$' || c >= 128; }

static bool starts_comment(const Language *l, const uint8_t *text, size_t len, size_t i) {
    if (!l->line) return false;
    // `#` and `;` count only after a space: `a#b` and `$#` are no comments.
    bool after_space = i == 0 || isspace(text[i - 1]);
    char starts[16];
    strlcpy(starts, l->line, sizeof starts);
    for (char *rest = starts, *s; (s = strsep(&rest, " "));) {
        if (!at_text(text, len, i, s)) continue;
        if (s[1] ? !(i > 0 && text[i - 1] == ':') : after_space) return true;
    }
    return false;
}

// Where the string that starts at `i` ends, or `i` when the quote starts none.
static size_t string_end(const Language *l, const uint8_t *text, size_t len, size_t i) {
    uint8_t q = text[i];
    if (q == '`' && !(l->flags & TICKS)) return i;
    if ((l->flags & TRIPLE) && i + 2 < len && text[i + 1] == q && text[i + 2] == q)
        return find(text, len, i + 3, q == '"' ? "\"\"\"" : "'''");
    bool lines = q == '`' || (l->flags & MANY_LINES);
    bool one = q == '\'' && (l->flags & CHARS);
    for (size_t e = i + 1; e < len; e++) {
        if (text[e] == '\\') { e++; continue; }
        if (text[e] == q) return one && e - i > 5 && text[i + 1] != '\\' ? i : e + 1;
        if (text[e] == '\n' && (!lines || one)) return i;
    }
    return i;
}

static void put(NSMutableData *page, const char *kind, const uint8_t *text, size_t len) {
    if (len == 0) return;
    char tag[16];
    snprintf(tag, sizeof tag, "<i class=%s>", kind);
    ab_markup(page, tag);
    ab_escape(page, text, len, SIZE_MAX);
    ab_markup(page, "</i>");
}

static void tags(NSMutableData *page, const Language *l, const uint8_t *text, size_t len) {
    size_t i = 0;
    while (i < len) {
        const void *lt = memchr(text + i, '<', len - i);
        size_t at = lt ? (const uint8_t *)lt - text : len;
        ab_escape(page, text + i, at - i, SIZE_MAX);
        i = at;
        if (i == len) return;
        if (at_text(text, len, i, l->open)) {
            size_t e = find(text, len, i + 4, l->close);
            put(page, "c", text + i, e - i);
            i = e;
            continue;
        }
        size_t e = i + 1;
        while (e < len && (is_word(text[e]) || strchr("/?!:-.", text[e]))) e++;
        put(page, "w", text + i, e - i);
        i = e;
        while (i < len && text[i] != '>' && text[i] != '<') {
            e = i + 1;
            if (text[i] == '"' || text[i] == '\'') {
                const void *q = memchr(text + e, text[i], len - e);
                e = q ? (const uint8_t *)q - text + 1 : len;
                put(page, "s", text + i, e - i);
            } else if (is_word(text[i])) {
                while (e < len && (is_word(text[e]) || text[e] == ':' || text[e] == '-')) e++;
                put(page, "k", text + i, e - i);
            } else {
                ab_escape(page, text + i, 1, SIZE_MAX);
            }
            i = e;
        }
        if (i < len && text[i] == '>') put(page, "w", text + i++, 1);
    }
}

static void changes(NSMutableData *page, const uint8_t *text, size_t len) {
    for (size_t i = 0; i < len;) {
        size_t e = MIN(line_end(text, len, i) + 1, len);
        const char *kind = text[i] == '+' ? "s" : text[i] == '-' ? "w" : text[i] == '@' ? "k" : NULL;
        if (kind) put(page, kind, text + i, e - i); else ab_escape(page, text + i, e - i, SIZE_MAX);
        i = e;
    }
}

// Where the key of a setting at `i` ends, or `i` when the line has none.
static size_t key_end(const uint8_t *text, size_t len, size_t i) {
    size_t e = i, stop = line_end(text, len, i);
    if (e < stop && (text[e] == '"' || text[e] == '\'')) {
        uint8_t q = text[e++];
        while (e < stop && text[e] != q) e += text[e] == '\\' ? 2 : 1;
        if (e >= stop) return i;
        e++;
    } else {
        while (e < stop && (is_word(text[e]) || strchr("-./@*", text[e]))) e++;
    }
    size_t after = e;
    while (after < stop && (text[after] == ' ' || text[after] == '\t')) after++;
    if (e == i || after >= stop) return i;
    if (text[after] == '=') return e;
    return text[after] == ':' && (after + 1 >= len || isspace(text[after + 1]) || text[i] == '"') ? e : i;
}

void ab_colours(NSMutableData *page, const uint8_t *text, size_t len, NSString *name) {
    const Language *l = language(name, text, len);
    if (!l) return ab_escape(page, text, len, SIZE_MAX);
    if (l->flags & TAGS) return tags(page, l, text, len);
    if (l->flags & CHANGES) return changes(page, text, len);
    size_t i = 0, plain = 0;
    bool fresh = true; // nothing but spaces, brackets and dashes on this line so far
    while (i < len) {
        uint8_t c = text[i];
        const char *kind = NULL;
        size_t e = i + 1;
        if (at_text(text, len, i, l->open)) {
            kind = "c";
            e = find(text, len, i + strlen(l->open), l->close);
        } else if (starts_comment(l, text, len, i)) {
            kind = "c";
            e = line_end(text, len, i);
        } else if (fresh && (l->flags & KEYS) && (e = key_end(text, len, i)) > i) {
            kind = "k";
        } else if (fresh && (l->flags & KEYS) && c == '[' && !l->open && isalpha(i + 1 < len ? (text[i + 1] == '[' && i + 2 < len ? text[i + 2] : text[i + 1]) : 0)) {
            // A section of a settings file.
            kind = "w";
            e = line_end(text, len, i);
        } else if (c == '"' || c == '\'' || c == '`') {
            e = string_end(l, text, len, i);
            if (e > i) kind = "s"; else e = i + 1;
        } else if (isdigit(c)) {
            kind = "n";
            e = i + 1;
            while (e < len && (isalnum(text[e]) || text[e] == '_' || (text[e] == '.' && e + 1 < len && isdigit(text[e + 1])))) e++;
        } else if (is_word(c) || (c == '@' && i + 1 < len && isalpha(text[i + 1]))) {
            e = i + 1;
            while (e < len && (is_word(text[e]) || (c == '@' && text[e] == '-'))) e++;
            char word[32];
            if (e - i < sizeof word) {
                for (size_t j = 0; j < e - i; j++) word[j] = l->flags & ANY_CASE ? tolower(text[i + j]) : text[i + j];
                word[e - i] = 0;
                if (listed(l->words, word)) kind = "w";
            }
        } else {
            e = i + 1;
        }
        e = MIN(e, len);
        if (kind) {
            ab_escape(page, text + plain, i - plain, SIZE_MAX);
            put(page, kind, text + i, e - i);
            plain = e;
        }
        if (text[e - 1] == '\n') fresh = true;
        else if (c == ',' || c == '{' || c == '-') fresh = fresh || c != '-';
        else if (!isspace(c) && c != '[') fresh = false;
        i = e;
    }
    ab_escape(page, text + plain, len - plain, SIZE_MAX);
}
