// Web pages with WebKitGTK, for `linux.rs`, which loads this as a library so that AB+ starts without WebKitGTK too. The functions are
// those of `web.m`, with what X11 and GTK's own event loop need on top. All but `wake` is for the window's thread.
//
// The page is a GTK window of its own inside the X11 window of a `NativeView`. What it may do is the same as on macOS, by other means:
//   - WebKit's sandbox, without which there is no page.
//   - Everything comes from `on_scheme`: the parts, or the files of the page's folder, which `web/serve.rs` opens. `file:` is blocked.
//   - Other sites are blocked by a content filter, by the policy of the view, and by a proxy that nobody answers.
//   - Scripts of a page are taken out while it is read, and its policy forbids them. Ours run in the world `ab`.
#define GDK_DISABLE_DEPRECATION_WARNINGS
#define G_DISABLE_DEPRECATED_WARNINGS
#include <X11/Xlib.h>
#include <gdk/gdkx.h>
#include <gio/gunixinputstream.h>
#include <glib/gstdio.h>
#include <gtk/gtk.h>
#include <gtk/gtkunixprint.h>
#include <locale.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/stat.h>
#include <unistd.h>
#include <webkit2/webkit2.h>

#define SCHEME "abplus-part"
#define HOME SCHEME "://page/"
#define EDITOR "abplus-edit"
#define EDITOR_HOME EDITOR "://picture/"
#define WORLD "ab"

typedef struct {
    const char *url, *mime;
    const uint8_t *bytes;
    size_t length;
} Part;

/// `RawPart` of `edit/picture.rs`.
typedef struct {
    const char *path, *mime;
    const uint8_t *bytes;
    size_t length;
    bool stays;
} EditorPart;

typedef struct {
    double zoom;
    bool loading, can_go_back;
    int found;
    char title[512], error[512];
    int told[3];
} WebState;

/// A key that the page left alone, or that belongs to the app. `mods` is GDK's: 1 Shift, 4 Control, 8 Alt.
typedef struct {
    unsigned keyval, mods;
} WebKey;

typedef void (*Wake)(void *);
typedef bool (*Told)(void *context, const char *what, const uint8_t *body, size_t length);

/// What the app does for a page.
typedef struct {
    /// Opens an address in the browser.
    void (*browse)(const char *uri);
    /// Opens a file of a page's folder and fills in its type. -1 when there is none that the page may have. Without a path it is
    /// the file `folder` itself.
    int (*file)(const char *folder, const char *path, char *mime, size_t room);
} App;
static App app;

void web_app(const App *a) {
    app = *a;
}

// ---------------------------------------------------------------- GTK's events beside another loop

#define MOST_FDS 256
static struct {
    Wake wake;
    void *context;
    int armed; // eventfd: there is a new set to wait for
    pthread_mutex_t lock;
    GPollFD fds[MOST_FDS];
    int count, timeout;
    bool started, pumping;
} loop = { .lock = PTHREAD_MUTEX_INITIALIZER };

/// Waits for what GTK waits for, wakes the window's thread once, and then does nothing until it is armed again.
static void *waiter(void *_) {
    struct pollfd fds[MOST_FDS + 1];
    int count = 0, timeout = -1;
    bool on = false;
    for (;;) {
        fds[0] = (struct pollfd){ .fd = loop.armed, .events = POLLIN };
        int got = poll(fds, (nfds_t)(on ? count + 1 : 1), on ? timeout : -1);
        if (got < 0) continue;
        if (fds[0].revents) {
            uint64_t n;
            if (read(loop.armed, &n, sizeof n) < 0) continue;
            pthread_mutex_lock(&loop.lock);
            count = loop.count;
            timeout = loop.timeout;
            for (int i = 0; i < count; i++) fds[i + 1] = (struct pollfd){ .fd = loop.fds[i].fd, .events = (short)loop.fds[i].events };
            pthread_mutex_unlock(&loop.lock);
            on = true;
            continue;
        }
        on = false;
        loop.wake(loop.context);
    }
    return NULL;
}

/// Hands the waiter what to wait for next.
static void arm(void) {
    GMainContext *main = g_main_context_default();
    int priority, timeout = -1;
    GPollFD fds[MOST_FDS];
    bool ready = g_main_context_prepare(main, &priority);
    int count = g_main_context_query(main, priority, &timeout, fds, MOST_FDS);
    if (ready) timeout = 0;
    if (count > MOST_FDS) count = MOST_FDS, timeout = timeout < 0 ? 10 : MIN(timeout, 10);
    pthread_mutex_lock(&loop.lock);
    memcpy(loop.fds, fds, (size_t)count * sizeof *fds);
    loop.count = count;
    loop.timeout = timeout;
    pthread_mutex_unlock(&loop.lock);
    uint64_t one = 1;
    if (write(loop.armed, &one, sizeof one) < 0) loop.wake(loop.context);
}

bool web_start(Wake wake, void *context) {
    if (loop.started) return true;
    // The page's window goes into one of X11, which is XWayland's under Wayland.
    gdk_set_allowed_backends("x11");
    gtk_disable_setlocale();
    if (!gtk_init_check(NULL, NULL)) return false;
    // Rune's measures are pixels of the screen. `web_scale` does the scaling, in any fraction.
    gdk_x11_display_set_window_scale(gdk_display_get_default(), 1);
    // Owning the context for good makes other threads signal its file when they add work. Without an owner they don't.
    if (!g_main_context_acquire(g_main_context_default())) return false;
    loop.wake = wake;
    loop.context = context;
    loop.armed = eventfd(0, EFD_CLOEXEC);
    pthread_t thread;
    sigset_t all, old;
    sigfillset(&all);
    pthread_sigmask(SIG_BLOCK, &all, &old);
    loop.started = !pthread_create(&thread, NULL, waiter, NULL);
    pthread_sigmask(SIG_SETMASK, &old, NULL);
    if (loop.started) {
        pthread_detach(thread);
        arm();
    }
    return loop.started;
}

/// X11 answers late that a window is gone, and GDK ends the process for it unless the request was made in here.
static void guard(void) {
    gdk_x11_display_error_trap_push(gdk_display_get_default());
}
static void unguard(void) {
    gdk_x11_display_error_trap_pop_ignored(gdk_display_get_default());
}

typedef struct Web Web;

/// The keys that no page wanted, until the app asks.
static struct {
    WebKey all[32];
    int count;
    /// The page that had the last one, while it is there.
    Web *from;
} left;

/// Says whether a key came for the app.
bool web_pump(void) {
    if (!loop.started || loop.pumping) return false;
    int before = left.count;
    loop.pumping = true;
    guard();
    gint64 end = g_get_monotonic_time() + 4000;
    while (g_main_context_iteration(NULL, FALSE)) {
        if (g_get_monotonic_time() > end) break;
    }
    unguard();
    gdk_display_flush(gdk_display_get_default());
    arm();
    loop.pumping = false;
    return left.count > before;
}

/// After calls into GTK from outside `web_pump`: this thread's own additions don't signal the file.
static void kick(void) {
    if (loop.started && !loop.pumping) {
        gdk_display_flush(gdk_display_get_default());
        arm();
    }
}

// ---------------------------------------------------------------- a page

struct Web {
    GtkWidget *window;
    WebKitWebView *view;
    WebKitWebContext *context;
    WebKitUserContentManager *content;
    unsigned long holder;
    /// Paths: the page on disk, and what it may load. Without them it is made of `parts`.
    char *file, *folder;
    char *start;
    GHashTable *parts; // address -> Held
    char *helper;
    bool helper_zooms, scripts, remote, loading, print, built_scripts, built_remote;
    int found, turn;
    double zoom;
    char *error;
    int told[3];
    int tabbed;
    gint64 clicked;
    Wake wake;
    void *context_of_wake;
    int refs;
    bool closed, lost, hidden;
    /// It is the page of the picture editor, which talks to this.
    Told editor;
};

typedef struct {
    char *mime;
    GBytes *bytes;
} Held;

static void held_free(void *p) {
    Held *h = p;
    g_free(h->mime);
    g_bytes_unref(h->bytes);
    g_free(h);
}

static void unref(Web *w) {
    if (--w->refs) return;
    g_hash_table_unref(w->parts);
    g_free(w->file);
    g_free(w->folder);
    g_free(w->start);
    g_free(w->helper);
    g_free(w->error);
    g_free(w);
}

static void changed(Web *w) {
    if (w->closed) return;
    if (w->wake) w->wake(w->context_of_wake);
    else if (w->editor) loop.wake(loop.context);
}

static void failed(Web *w, const char *why) {
    w->loading = false;
    g_free(w->error);
    w->error = why ? g_strdup(why) : NULL;
    changed(w);
}

static void add_rule(GString *to, const char *filter, const char *action) {
    if (to->len > 1) g_string_append_c(to, ',');
    g_string_append(to, "{\"trigger\":{\"url-filter\":\"");
    g_string_append(to, filter);
    g_string_append_printf(to, "\",\"url-filter-is-case-sensitive\":true},\"action\":{\"type\":\"%s\"}}", action);
}

/// The rules of web.m, for pages that never load a `file:`.
static char *rules(bool remote) {
    GString *all = g_string_new("[");
    add_rule(all, remote ? "^file:" : ".*", "block");
    const char *own[] = { "^data:", "^blob:", "^about:", "^" SCHEME ":" };
    for (int i = 0; i < 4; i++) add_rule(all, own[i], "ignore-previous-rules");
    g_string_append_c(all, ']');
    return g_string_free(all, FALSE);
}

static char *known(const char *address) {
    char *whole = g_strndup(address, strcspn(address, "#"));
    char *plain = g_uri_unescape_string(whole, NULL);
    char *same = plain ? g_utf8_normalize(plain, -1, G_NORMALIZE_NFC) : NULL;
    if (!same) same = g_strdup(whole);
    g_free(whole);
    g_free(plain);
    return same;
}

static void answer(WebKitURISchemeRequest *request, GInputStream *in, gint64 length, int status, const char *mime, SoupMessageHeaders *headers) {
    WebKitURISchemeResponse *response = webkit_uri_scheme_response_new(in, length);
    webkit_uri_scheme_response_set_status(response, status, NULL);
    webkit_uri_scheme_response_set_content_type(response, mime);
    // The file can have changed by the next time.
    soup_message_headers_append(headers, "Cache-Control", "no-store");
    webkit_uri_scheme_response_set_http_headers(response, headers); // takes them
    webkit_uri_scheme_request_finish_with_response(request, response);
    g_object_unref(response);
    g_object_unref(in);
}

/// The path that `uri` asks for in the page's folder, without the slash at the start.
static char *path_in_folder(const char *uri) {
    if (!g_str_has_prefix(uri, HOME)) return NULL;
    const char *from = uri + strlen(HOME);
    char *path = g_strndup(from, strcspn(from, "?#")), *plain = g_uri_unescape_string(path, NULL);
    g_free(path);
    return plain;
}

/// Opens a file for the page at `w->file`, whose own name always leads to it.
static int open_file(Web *w, const char *uri, char *mime, size_t room) {
    char *path = path_in_folder(uri), *own = g_path_get_basename(w->file);
    int file = !path ? -1 : strcmp(path, own) ? app.file(w->folder, path, mime, room) : app.file(w->file, NULL, mime, room);
    g_free(own);
    g_free(path);
    return file;
}

/// Players ask for a file in pieces: `bytes=FROM-` or `bytes=FROM-TO`. Returns whether this is one that the file has.
static bool wants_piece(WebKitURISchemeRequest *request, gint64 size, gint64 *from, gint64 *to) {
    SoupMessageHeaders *asked = webkit_uri_scheme_request_get_http_headers(request);
    const char *range = asked ? soup_message_headers_get_one(asked, "Range") : NULL;
    if (!range || !g_str_has_prefix(range, "bytes=") || !g_ascii_isdigit(range[6])) return false;
    char *end;
    *from = g_ascii_strtoll(range + 6, &end, 10);
    if (*end++ != '-') return false;
    *to = g_ascii_isdigit(*end) ? g_ascii_strtoll(end, NULL, 10) : size - 1;
    if (*to >= size) *to = size - 1;
    return *from <= *to;
}

static void send_file(Web *w, WebKitURISchemeRequest *request) {
    char mime[128] = "";
    int file = open_file(w, webkit_uri_scheme_request_get_uri(request), mime, sizeof mime);
    struct stat about;
    if (file < 0 || fstat(file, &about)) {
        if (file >= 0) close(file);
        GError *why = g_error_new_literal(G_IO_ERROR, G_IO_ERROR_NOT_FOUND, "This page isn't there, or is outside the folder of the first one");
        webkit_uri_scheme_request_finish_error(request, why);
        g_error_free(why);
        return;
    }
    gint64 from = 0, to = about.st_size - 1;
    bool piece = wants_piece(request, about.st_size, &from, &to);
    if (piece) lseek(file, from, SEEK_SET);
    SoupMessageHeaders *headers = soup_message_headers_new(SOUP_MESSAGE_HEADERS_RESPONSE);
    soup_message_headers_append(headers, "Accept-Ranges", "bytes");
    // Fonts are only taken from another site when it says so.
    if (g_str_has_prefix(mime, "font/")) soup_message_headers_append(headers, "Access-Control-Allow-Origin", "*");
    if (piece) {
        char *which = g_strdup_printf("bytes %" G_GINT64_FORMAT "-%" G_GINT64_FORMAT "/%" G_GINT64_FORMAT, from, to, (gint64)about.st_size);
        soup_message_headers_append(headers, "Content-Range", which);
        g_free(which);
    }
    answer(request, g_unix_input_stream_new(file, TRUE), to - from + 1, piece ? 206 : 200, mime, headers);
}

static void on_scheme(WebKitURISchemeRequest *request, void *data) {
    Web *w = data;
    if (w->file) return send_file(w, request);
    char *name = known(webkit_uri_scheme_request_get_uri(request));
    Held *part = g_hash_table_lookup(w->parts, name);
    g_free(name);
    SoupMessageHeaders *headers = soup_message_headers_new(SOUP_MESSAGE_HEADERS_RESPONSE);
    soup_message_headers_append(headers, "Access-Control-Allow-Origin", "*");
    GInputStream *in = part ? g_memory_input_stream_new_from_bytes(part->bytes) : g_memory_input_stream_new();
    answer(request, in, part ? (gint64)g_bytes_get_size(part->bytes) : 0, part ? 200 : 404, part ? part->mime : "text/plain", headers);
}

static bool is_web(const char *uri) {
    return g_str_has_prefix(uri, "http:") || g_str_has_prefix(uri, "https:");
}

static bool is_ours(Web *w, const char *uri) {
    if (g_str_has_prefix(uri, "about:")) return true;
    return g_str_has_prefix(uri, w->file ? HOME : SCHEME ":");
}

/// Opens a link in the browser, but only when the person has just clicked: a page could otherwise send out what it likes in an address.
static void open_outside(Web *w, WebKitNavigationAction *action, const char *uri) {
    bool clicked = webkit_navigation_action_is_user_gesture(action) && g_get_monotonic_time() - w->clicked < G_USEC_PER_SEC;
    if (clicked && (is_web(uri) || g_str_has_prefix(uri, "mailto:"))) app.browse(uri);
}

static gboolean on_policy(WebKitWebView *view, WebKitPolicyDecision *decision, WebKitPolicyDecisionType type, Web *w) {
    if (type == WEBKIT_POLICY_DECISION_TYPE_RESPONSE) {
        WebKitResponsePolicyDecision *r = WEBKIT_RESPONSE_POLICY_DECISION(decision);
        const char *uri = webkit_uri_request_get_uri(webkit_response_policy_decision_get_request(r));
        // Anything else would become a download. The page itself may only be ours, which the action can't tell from a frame.
        if (!webkit_response_policy_decision_is_mime_type_supported(r) ||
            (webkit_response_policy_decision_is_main_frame_main_resource(r) && !is_ours(w, uri)))
            webkit_policy_decision_ignore(decision);
        else webkit_policy_decision_use(decision);
        return TRUE;
    }
    WebKitNavigationAction *action = webkit_navigation_policy_decision_get_navigation_action(WEBKIT_NAVIGATION_POLICY_DECISION(decision));
    const char *uri = webkit_uri_request_get_uri(webkit_navigation_action_get_request(action));
    bool ours = is_ours(w, uri), link = webkit_navigation_action_get_navigation_type(action) == WEBKIT_NAVIGATION_TYPE_LINK_CLICKED;
    char *outside = NULL;
    if (ours && link && !w->file && !g_str_has_prefix(uri, "about:")) {
        char *name = known(uri);
        // A link to a page that was not saved with this one.
        if (!g_hash_table_contains(w->parts, name)) ours = false, uri = outside = g_strconcat("https", uri + strlen(SCHEME), NULL);
        g_free(name);
    }
    if (type == WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION) {
        webkit_policy_decision_ignore(decision);
        // A link that wants a new window gets this one.
        if (ours) webkit_web_view_load_uri(view, uri);
        else if (link) open_outside(w, action, uri);
    } else if (ours || (!link && (g_str_has_prefix(uri, "data:") || g_str_has_prefix(uri, "blob:") || (w->remote && is_web(uri))))) {
        webkit_policy_decision_use(decision);
    } else {
        webkit_policy_decision_ignore(decision);
        if (link) open_outside(w, action, uri);
    }
    g_free(outside);
    return TRUE;
}

static void on_message(WebKitUserContentManager *content, WebKitJavascriptResult *result, Web *w) {
    JSCValue *all = webkit_javascript_result_get_js_value(result);
    if (!jsc_value_is_array(all)) return;
    for (unsigned i = 0; i < 3; i++) {
        JSCValue *one = jsc_value_object_get_property_at_index(all, i);
        w->told[i] = jsc_value_is_number(one) ? jsc_value_to_int32(one) : 0;
        g_object_unref(one);
    }
    changed(w);
}

static void on_load(WebKitWebView *view, WebKitLoadEvent event, Web *w) {
    if (event == WEBKIT_LOAD_STARTED) {
        w->loading = true;
        g_clear_pointer(&w->error, g_free);
    }
    if (event == WEBKIT_LOAD_FINISHED) w->loading = false;
    changed(w);
}

static gboolean on_failed(WebKitWebView *view, WebKitLoadEvent event, const char *uri, GError *why, Web *w) {
    // A link that went to the browser, or a load that another one replaced.
    bool ordinary = g_error_matches(why, WEBKIT_NETWORK_ERROR, WEBKIT_NETWORK_ERROR_CANCELLED) || why->domain == WEBKIT_POLICY_ERROR;
    failed(w, ordinary ? NULL : why->message);
    return TRUE;
}

static void on_dead(WebKitWebView *view, WebKitWebProcessTerminationReason why, Web *w) {
    failed(w, "The page stopped working. Reload it.");
}

static void on_title(WebKitWebView *view, GParamSpec *spec, Web *w) {
    changed(w);
}

static gboolean yes(void) {
    return TRUE;
}

static WebKitWebView *no_window(void) {
    return NULL;
}

static gboolean on_permission(WebKitWebView *view, WebKitPermissionRequest *request, Web *w) {
    webkit_permission_request_deny(request);
    return TRUE;
}

static void on_download(WebKitWebContext *context, WebKitDownload *download, Web *w) {
    webkit_download_cancel(download);
}

static gboolean on_menu(WebKitWebView *view, WebKitContextMenu *menu, GdkEvent *event, WebKitHitTestResult *hit, Web *w) {
    for (guint i = webkit_context_menu_get_n_items(menu); i-- > 0;) {
        WebKitContextMenuItem *item = webkit_context_menu_get_item_at_position(menu, i);
        switch (webkit_context_menu_item_get_stock_action(item)) {
            case WEBKIT_CONTEXT_MENU_ACTION_OPEN_LINK_IN_NEW_WINDOW:
            case WEBKIT_CONTEXT_MENU_ACTION_OPEN_IMAGE_IN_NEW_WINDOW:
            case WEBKIT_CONTEXT_MENU_ACTION_OPEN_FRAME_IN_NEW_WINDOW:
            case WEBKIT_CONTEXT_MENU_ACTION_OPEN_VIDEO_IN_NEW_WINDOW:
            case WEBKIT_CONTEXT_MENU_ACTION_OPEN_AUDIO_IN_NEW_WINDOW:
            case WEBKIT_CONTEXT_MENU_ACTION_DOWNLOAD_LINK_TO_DISK:
            case WEBKIT_CONTEXT_MENU_ACTION_DOWNLOAD_IMAGE_TO_DISK:
            case WEBKIT_CONTEXT_MENU_ACTION_DOWNLOAD_VIDEO_TO_DISK:
            case WEBKIT_CONTEXT_MENU_ACTION_DOWNLOAD_AUDIO_TO_DISK:
                webkit_context_menu_remove(menu, item);
            default: break;
        }
    }
    return FALSE;
}

/// Takes keys only while the page has the keyboard. X11 gives them to the window under the pointer when one around it has the keyboard, so
/// what is typed in a field of the app would go to the page.
static void hear_keys(Web *w) {
    GdkWindow *own = gtk_widget_get_window(w->window);
    Window now = 0;
    int back;
    XGetInputFocus(gdk_x11_get_default_xdisplay(), &now, &back);
    const int keys = GDK_KEY_PRESS_MASK | GDK_KEY_RELEASE_MASK;
    int events = gdk_window_get_events(own);
    gdk_window_set_events(own, now == gdk_x11_window_get_xid(own) ? events | keys : events & ~keys);
}

static gboolean on_focus(GtkWidget *widget, GdkEventFocus *event, Web *w) {
    hear_keys(w);
    return FALSE;
}

/// GTK draws the page in a window that no window manager knows, so nobody gives it the keyboard.
static void take_keyboard(Web *w, guint32 time) {
    if (!w->holder || !gtk_widget_get_mapped(w->window)) return;
    XSetInputFocus(gdk_x11_get_default_xdisplay(), gdk_x11_window_get_xid(gtk_widget_get_window(w->window)), RevertToParent, time);
    hear_keys(w);
}

static gboolean on_press(GtkWidget *widget, GdkEventButton *event, Web *w) {
    w->clicked = g_get_monotonic_time();
    if (event->type == GDK_BUTTON_PRESS) take_keyboard(w, event->time);
    return FALSE;
}

/// The key without Shift, and for a layout without Latin letters the one that types them.
static unsigned base_key(GdkEventKey *event) {
    GdkKeymap *map = gdk_keymap_get_for_display(gdk_display_get_default());
    guint first = event->keyval;
    gdk_keymap_translate_keyboard_state(map, event->hardware_keycode, 0, event->group, &first, NULL, NULL, NULL);
    if (first < 128 || first >= 0xfe00) return first;
    GdkKeymapKey *keys = NULL;
    guint *values = NULL;
    int count = 0;
    gdk_keymap_get_entries_for_keycode(map, event->hardware_keycode, &keys, &values, &count);
    for (int i = count - 1; i >= 0; i--)
        if (!keys[i].level && values[i] < 128) first = values[i];
    g_free(keys);
    g_free(values);
    return first;
}

static void keep(Web *w, GdkEventKey *event) {
    if (left.count == G_N_ELEMENTS(left.all)) return;
    unsigned held = event->state & (GDK_SHIFT_MASK | GDK_CONTROL_MASK | GDK_MOD1_MASK);
    left.from = w;
    left.all[left.count++] = (WebKey){ held & GDK_CONTROL_MASK ? base_key(event) : event->keyval, held };
    changed(w);
}

bool web_key(WebKey *out) {
    if (!left.count) return false;
    *out = left.all[0];
    memmove(left.all, left.all + 1, (size_t)--left.count * sizeof *left.all);
    return true;
}

/// Gives the keyboard back to the window around the page of the last key.
void web_release(void) {
    if (!left.from) return;
    Display *x = gdk_x11_get_default_xdisplay();
    Window at = left.from->holder, root, *children;
    unsigned count;
    guard();
    // Rune has two windows around each page.
    for (int i = 0; at && i < 2; i++) {
        Window parent = 0;
        if (XQueryTree(x, at, &root, &parent, &children, &count) && children) XFree(children);
        at = parent;
    }
    if (at) XSetInputFocus(x, at, RevertToParent, CurrentTime);
    hear_keys(left.from);
    unguard();
    kick();
}

/// Before the page: what it may not have. The editor's page hears of its shortcuts from the app, as Cmd.
static gboolean on_key_first(GtkWidget *widget, GdkEventKey *event, Web *w) {
    w->clicked = g_get_monotonic_time();
    unsigned held = event->state & (GDK_CONTROL_MASK | GDK_MOD1_MASK), key = base_key(event);
    if (held == GDK_CONTROL_MASK && key < 128 && strchr(w->editor ? "=+-09lrz" : "fg=+-0r", (int)key)) {
        keep(w, event);
        return TRUE;
    }
    return FALSE;
}

/// After the page: WebKit gives back the keys that neither the page nor its editing used.
static gboolean on_key_last(GtkWidget *widget, GdkEventKey *event, Web *w) {
    if (!event->is_modifier) keep(w, event);
    return FALSE;
}

/// WebKit asks its window for the next widget after the last thing in the page. There is none, and GTK would start over.
static gboolean on_tab(GtkWidget *window, GtkDirectionType way, Web *w) {
    if (!gtk_window_has_toplevel_focus(GTK_WINDOW(window)) || !gtk_widget_has_focus(GTK_WIDGET(w->view))) return FALSE;
    w->tabbed = way == GTK_DIR_TAB_BACKWARD ? -1 : 1;
    changed(w);
    return TRUE;
}

static void run(Web *w, const char *script) {
    if (w->view) webkit_web_view_evaluate_javascript(w->view, script, -1, w->editor ? NULL : WORLD, NULL, NULL, NULL, NULL);
}

static void zoomed(Web *w) {
    if (!w->view) return;
    if (!w->helper_zooms) return webkit_web_view_set_zoom_level(w->view, w->zoom);
    char number[G_ASCII_DTOSTR_BUF_SIZE], *script = g_strdup_printf("ab.zoom(%s)", g_ascii_dtostr(number, sizeof number, w->zoom));
    run(w, script);
    g_free(script);
}

/// Puts the view into its window.
static void put(Web *w) {
    // Files that are dropped belong to the panels under the page.
    gtk_drag_dest_unset(GTK_WIDGET(w->view));
    gtk_container_add(GTK_CONTAINER(w->window), GTK_WIDGET(w->view));
    gtk_widget_set_visible(GTK_WIDGET(w->view), !w->hidden);
    gtk_widget_grab_focus(GTK_WIDGET(w->view));
}

/// The view itself. What it may do is partly fixed when it is made, so other permissions need another one.
static void build(Web *w) {
    if (w->view) gtk_widget_destroy(GTK_WIDGET(w->view));
    w->built_scripts = w->scripts;
    w->built_remote = w->remote;
    WebKitSettings *settings = webkit_settings_new_with_settings(
        // Ours run in a world of their own. This takes the page's out of it while it is read.
        "enable-javascript", TRUE, "enable-javascript-markup", w->scripts, //
        "enable-webrtc", FALSE, "enable-media-stream", FALSE, "enable-fullscreen", FALSE, "enable-developer-extras", FALSE, //
        "enable-html5-local-storage", FALSE, "enable-html5-database", FALSE, "enable-page-cache", FALSE, "enable-dns-prefetching", FALSE,
        "javascript-can-open-windows-automatically", FALSE, "allow-file-access-from-file-urls", FALSE,
        "allow-universal-access-from-file-urls", FALSE, "allow-modal-dialogs", FALSE, "media-playback-requires-user-gesture", TRUE, //
        "enable-webgl", TRUE, NULL);
    GString *policy = g_string_new(NULL);
    if (!w->scripts) g_string_append(policy, "script-src 'none'; ");
    if (!w->remote) g_string_append(policy, "default-src " SCHEME ": data: blob: 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval'; ");
    // Each file is a site of its own, as with `file:`. Otherwise a page with scripts could read the other files of its folder. WebKit
    // doesn't listen to this in the headers of an answer.
    if (w->file) g_string_append(policy, "sandbox allow-scripts allow-forms allow-popups allow-top-navigation; ");
    g_clear_object(&w->content);
    w->content = webkit_user_content_manager_new();
    g_signal_connect(w->content, "script-message-received::ab", G_CALLBACK(on_message), w);
    webkit_user_content_manager_register_script_message_handler_in_world(w->content, "ab", WORLD);
    w->view = g_object_new(WEBKIT_TYPE_WEB_VIEW, "web-context", w->context, "user-content-manager", w->content, "settings", settings,
                           "default-content-security-policy", !policy->len ? NULL : policy->str, NULL);
    g_string_free(policy, TRUE);
    g_object_unref(settings);
    g_signal_connect(w->view, "decide-policy", G_CALLBACK(on_policy), w);
    g_signal_connect(w->view, "load-changed", G_CALLBACK(on_load), w);
    g_signal_connect(w->view, "load-failed", G_CALLBACK(on_failed), w);
    g_signal_connect(w->view, "web-process-terminated", G_CALLBACK(on_dead), w);
    g_signal_connect(w->view, "notify::title", G_CALLBACK(on_title), w);
    g_signal_connect(w->view, "create", G_CALLBACK(no_window), w);
    g_signal_connect(w->view, "permission-request", G_CALLBACK(on_permission), w);
    g_signal_connect(w->view, "context-menu", G_CALLBACK(on_menu), w);
    g_signal_connect(w->view, "button-press-event", G_CALLBACK(on_press), w);
    // These would open windows of their own.
    const char *refused[] = { "print", "run-file-chooser", "script-dialog", "enter-fullscreen", "show-notification", "authenticate" };
    for (unsigned i = 0; i < G_N_ELEMENTS(refused); i++) g_signal_connect(w->view, refused[i], G_CALLBACK(yes), w);
    zoomed(w);
    put(w);
}

static GdkFilterReturn on_event(GdkXEvent *event, GdkEvent *_, void *data);

/// The window of GTK's that goes into the slot.
static void frame(Web *w) {
    w->window = gtk_window_new(GTK_WINDOW_POPUP);
    g_signal_connect(w->window, "key-press-event", G_CALLBACK(on_key_first), w);
    g_signal_connect_after(w->window, "key-press-event", G_CALLBACK(on_key_last), w);
    g_signal_connect(w->window, "focus", G_CALLBACK(on_tab), w);
    g_signal_connect(w->window, "focus-in-event", G_CALLBACK(on_focus), w);
    g_signal_connect(w->window, "focus-out-event", G_CALLBACK(on_focus), w);
    gtk_window_set_default_size(GTK_WINDOW(w->window), 800, 600);
    gtk_widget_realize(w->window);
    gdk_window_add_filter(gtk_widget_get_window(w->window), on_event, w);
}

/// Puts the page into another window, because X11 destroyed the old one with the slot around it.
static void rescue(Web *w) {
    GtkWidget *old = w->window;
    g_signal_handlers_disconnect_by_data(old, w);
    gdk_window_remove_filter(gtk_widget_get_window(old), on_event, w);
    if (w->view) {
        g_object_ref(w->view);
        gtk_container_remove(GTK_CONTAINER(old), GTK_WIDGET(w->view));
    }
    frame(w);
    if (w->view) {
        gtk_container_add(GTK_CONTAINER(w->window), GTK_WIDGET(w->view));
        gtk_widget_grab_focus(GTK_WIDGET(w->view));
        g_object_unref(w->view);
    }
    gtk_widget_destroy(old);
    w->holder = 0;
    w->lost = false;
}

/// GTK would destroy the page together with its window. This keeps the news from it.
static GdkFilterReturn on_event(GdkXEvent *event, GdkEvent *_, void *data) {
    Web *w = data;
    XEvent *x = event;
    if (x->type != DestroyNotify || x->xdestroywindow.window != gdk_x11_window_get_xid(gtk_widget_get_window(w->window))) return GDK_FILTER_CONTINUE;
    w->lost = true;
    changed(w); // `web_attach` comes with the next poll
    return GDK_FILTER_REMOVE;
}

/// WebKit ends the whole app when its sandbox can't start, so this finds out first, in the same way. Some systems forbid the user
/// namespaces that it needs.
static const char *no_sandbox(void) {
    static int known_as; // 1 works, 2 doesn't
    if (!known_as) {
        char *tools[] = { "/usr/bin/bwrap", "/usr/bin/xdg-dbus-proxy" };
        known_as = 1;
        for (int i = 0; i < 2; i++)
            if (access(tools[i], X_OK)) known_as = 2;
        char *ask[] = { tools[0], "--ro-bind", "/", "/", "--unshare-all", "--proc", "/proc", "--dev", "/dev", "--", "/bin/true", NULL };
        int status = 1;
        if (known_as == 1 && (!g_spawn_sync(NULL, ask, NULL, G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, &status, NULL) || status))
            known_as = 2;
    }
    return known_as == 1 ? NULL : "Pages can't be shown safely on this system, because it doesn't let WebKit shut them in. It needs bubblewrap, xdg-dbus-proxy and user namespaces.";
}

static Web *blank(bool print) {
    Web *w = g_new0(Web, 1);
    w->refs = 1;
    w->zoom = 1;
    w->print = print;
    w->parts = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, held_free);
    return w;
}

/// Gives a page its own processes, which keep nothing.
static void open_context(Web *w, const char *scheme, WebKitURISchemeRequestCallback serve) {
    WebKitWebsiteDataManager *data = webkit_website_data_manager_new_ephemeral();
    w->context = g_object_new(WEBKIT_TYPE_WEB_CONTEXT, "website-data-manager", data, NULL);
    g_object_unref(data);
    webkit_web_context_set_sandbox_enabled(w->context, TRUE);
    webkit_web_context_set_cache_model(w->context, WEBKIT_CACHE_MODEL_DOCUMENT_VIEWER);
    webkit_web_context_register_uri_scheme(w->context, scheme, serve, w, NULL);
    webkit_security_manager_register_uri_scheme_as_cors_enabled(webkit_web_context_get_security_manager(w->context), scheme);
    g_signal_connect(w->context, "download-started", G_CALLBACK(on_download), w);
    if (w->print) w->window = gtk_offscreen_window_new();
    else frame(w);
}

static Web *make(const char *file, const Part *parts, size_t count, bool print) {
    Web *w = blank(print);
    if (file) {
        w->file = g_canonicalize_filename(file, NULL);
        w->folder = g_path_get_dirname(w->file);
        char *name = g_path_get_basename(w->file), *safe = g_uri_escape_string(name, NULL, FALSE);
        w->start = g_strconcat(HOME, safe, NULL);
        g_free(safe);
        g_free(name);
    }
    for (size_t i = 0; i < count; i++) {
        if (!w->start) w->start = g_strdup(parts[i].url);
        Held *h = g_new(Held, 1);
        h->mime = g_strdup(parts[i].mime);
        h->bytes = g_bytes_new(parts[i].bytes, parts[i].length);
        g_hash_table_insert(w->parts, known(parts[i].url), h);
    }
    open_context(w, SCHEME, on_scheme);
    return w;
}

Web *web_new(const char *file, const Part *parts, size_t count, Wake wake, void *context) {
    if (!loop.started) return NULL;
    guard();
    Web *w = make(file, parts, count, false);
    w->wake = wake;
    w->context_of_wake = context;
    unguard();
    kick();
    return w;
}

void web_attach(Web *w, unsigned long holder) {
    if (w->closed || (holder == w->holder && !w->lost)) return;
    GdkDisplay *display = gdk_display_get_default();
    Display *x = gdk_x11_get_default_xdisplay();
    guard();
    if (w->lost) rescue(w);
    if (!holder) gtk_widget_hide(w->window);
    // Rune destroys the old holder with its window, and ours in it, which GDK may not have heard of yet. Then it takes a second turn.
    for (int turn = 0; holder && turn < 2; turn++) {
        gtk_widget_realize(w->window);
        unsigned long own = gdk_x11_window_get_xid(gtk_widget_get_window(w->window));
        Window root;
        int left, top;
        unsigned width = 1, height = 1, border, depth;
        gdk_x11_display_error_trap_push(display);
        XGetGeometry(x, holder, &root, &left, &top, &width, &height, &border, &depth);
        XReparentWindow(x, own, holder, 0, 0);
        if (gdk_x11_display_error_trap_pop(display)) {
            rescue(w);
            continue;
        }
        gtk_window_resize(GTK_WINDOW(w->window), (int)MAX(width, 1), (int)MAX(height, 1));
        gtk_widget_show(w->window);
        hear_keys(w);
        break;
    }
    w->holder = holder;
    unguard();
    kick();
}

/// Gives the page a script of our own, which runs even with the page's scripts off. It can post `told` to the handler `ab`.
/// With `zooms` it does the zooming too, in `ab.zoom`. Call it before the first `web_load`.
void web_help(Web *w, const char *script, bool zooms) {
    w->helper_zooms = zooms;
    g_free(w->helper);
    w->helper = g_strdup(script);
}

/// The rules, once WebKit has compiled them: with other sites and without.
static WebKitUserContentFilter *compiled[2];

static void loaded(Web *w) {
    WebKitUserContentFilter *filter = compiled[w->remote];
    webkit_user_content_manager_remove_all_filters(w->content);
    webkit_user_content_manager_remove_all_scripts(w->content);
    webkit_user_content_manager_add_filter(w->content, filter);
    // A proxy that nobody answers. Names are not looked up either: SOCKS 5 with the name in it.
    WebKitNetworkProxySettings *nowhere = webkit_network_proxy_settings_new("socks5h://127.0.0.1:1", NULL);
    bool open = w->remote;
    webkit_website_data_manager_set_network_proxy_settings(webkit_web_context_get_website_data_manager(w->context),
                                                          open ? WEBKIT_NETWORK_PROXY_MODE_DEFAULT : WEBKIT_NETWORK_PROXY_MODE_CUSTOM, open ? NULL : nowhere);
    webkit_network_proxy_settings_free(nowhere);
    if (w->helper) {
        WebKitUserScript *s = webkit_user_script_new_for_world(w->helper, WEBKIT_USER_CONTENT_INJECT_TOP_FRAME, WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_END, WORLD, NULL, NULL);
        webkit_user_content_manager_add_script(w->content, s);
        webkit_user_script_unref(s);
    }
    const char *now = webkit_web_view_get_uri(w->view), *start = w->start ? w->start : "about:blank";
    // This keeps the place in the page.
    if (!g_strcmp0(now, start)) webkit_web_view_reload_bypass_cache(w->view);
    else webkit_web_view_load_uri(w->view, start);
}

typedef struct {
    Web *web;
    int turn;
    bool remote;
    char *folder;
} Asked;

/// WebKit keeps the rules mapped, so their files can go as soon as they are read.
static void forget(const char *folder) {
    GDir *all = g_dir_open(folder, 0, NULL);
    for (const char *name; all && (name = g_dir_read_name(all));) {
        char *path = g_build_filename(folder, name, NULL);
        g_unlink(path);
        g_free(path);
    }
    if (all) g_dir_close(all);
    g_rmdir(folder);
}

static void on_rules(GObject *store, GAsyncResult *result, void *data) {
    Asked *a = data;
    Web *w = a->web;
    GError *why = NULL;
    WebKitUserContentFilter *filter = webkit_user_content_filter_store_save_finish(WEBKIT_USER_CONTENT_FILTER_STORE(store), result, &why);
    if (filter && !compiled[a->remote]) compiled[a->remote] = webkit_user_content_filter_ref(filter);
    if (!w->closed && a->turn == w->turn) {
        if (filter) loaded(w);
        else {
            char *say = g_strdup_printf("The page isn't shown, because its access to other files and sites can't be limited: %s", why->message);
            failed(w, say);
            g_free(say);
        }
    }
    g_clear_error(&why);
    if (filter) webkit_user_content_filter_unref(filter);
    forget(a->folder);
    g_free(a->folder);
    g_free(a);
    unref(w);
}

static void load(Web *w) {
    const char *open = no_sandbox();
    if (open) return failed(w, open);
    w->loading = true;
    g_clear_pointer(&w->error, g_free);
    if (!w->view || w->built_scripts != w->scripts || w->built_remote != w->remote) build(w);
    int turn = ++w->turn;
    if (compiled[w->remote]) return loaded(w);
    char *folder = g_dir_make_tmp("abplus-rules-XXXXXX", NULL);
    if (!folder) return failed(w, "The page isn't shown, because there is no room for the rules that limit its access");
    WebKitUserContentFilterStore *store = webkit_user_content_filter_store_new(folder);
    char *json = rules(w->remote);
    GBytes *bytes = g_bytes_new_take(json, strlen(json));
    Asked *a = g_new(Asked, 1);
    *a = (Asked){ w, turn, w->remote, folder };
    w->refs++;
    webkit_user_content_filter_store_save(store, "page", bytes, NULL, on_rules, a);
    g_object_unref(store);
    g_bytes_unref(bytes);
}

void web_load(Web *w, bool scripts, bool remote) {
    guard();
    w->scripts = scripts;
    w->remote = remote;
    load(w);
    unguard();
    changed(w);
    kick();
}

void web_run(Web *w, const char *script) {
    run(w, script);
    kick();
}

/// The keys of the page: `+`, `-` and `0` zoom, `r` reloads.
void web_command(Web *w, char key) {
    if (key == 'r') return web_load(w, w->scripts, w->remote);
    double to = key == '0' ? 1 : key == '-' ? w->zoom / 1.1 : w->zoom * 1.1;
    w->zoom = CLAMP(to, 0.3, 5);
    zoomed(w);
    changed(w);
    kick();
}

void web_back(Web *w) {
    if (w->view) webkit_web_view_go_back(w->view);
    kick();
}

/// Rune's scale. WebKit takes its own from this setting of GTK's, in any fraction, and so do its menus. It is for the whole app.
void web_scale(double scale) {
    g_object_set(gtk_settings_get_default(), "gtk-xft-dpi", (int)(96 * 1024 * scale + 0.5), NULL);
    kick();
}

/// A page that is hidden draws and plays nothing, and its timers slow down.
void web_shown(Web *w, bool on) {
    if (w->hidden == !on) return;
    w->hidden = !on;
    guard();
    if (!on && !w->editor) run(w, "for (const m of document.querySelectorAll('video,audio')) m.pause()");
    if (w->view) gtk_widget_set_visible(GTK_WIDGET(w->view), on);
    unguard();
    kick();
}

static void on_found(WebKitFindController *find, guint count, Web *w) {
    w->found = 1;
    changed(w);
}

static void on_not_found(WebKitFindController *find, Web *w) {
    w->found = 2;
    changed(w);
}

void web_find(Web *w, const char *text, bool backwards) {
    if (!w->view) return;
    WebKitFindController *find = webkit_web_view_get_find_controller(w->view);
    if (!g_object_get_data(G_OBJECT(find), "ab")) {
        g_object_set_data(G_OBJECT(find), "ab", w);
        g_signal_connect(find, "found-text", G_CALLBACK(on_found), w);
        g_signal_connect(find, "failed-to-find-text", G_CALLBACK(on_not_found), w);
    }
    w->found = 0;
    if (!*text) webkit_find_controller_search_finish(find);
    else webkit_find_controller_search(find, text, WEBKIT_FIND_OPTIONS_CASE_INSENSITIVE | WEBKIT_FIND_OPTIONS_WRAP_AROUND | (backwards ? WEBKIT_FIND_OPTIONS_BACKWARDS : 0), 10000);
    kick();
}

void web_state(Web *w, WebState *out) {
    memset(out, 0, sizeof *out);
    out->zoom = w->zoom;
    out->loading = w->loading;
    out->can_go_back = w->view && webkit_web_view_can_go_back(w->view);
    out->found = w->found;
    const char *title = w->view ? webkit_web_view_get_title(w->view) : NULL;
    g_strlcpy(out->title, title ? title : "", sizeof out->title);
    g_strlcpy(out->error, w->error ? w->error : "", sizeof out->error);
    memcpy(out->told, w->told, sizeof out->told);
}

/// What the page shows now, as RGBA that the caller frees. For the moments when Rune hides the page, as behind a menu.
uint8_t *web_shot(Web *w, int *width, int *height) {
    GdkWindow *window = gtk_widget_get_window(w->window);
    if (!window || !w->holder || !gdk_window_is_viewable(window)) return NULL;
    guard();
    *width = gdk_window_get_width(window), *height = gdk_window_get_height(window);
    GdkPixbuf *all = gdk_pixbuf_get_from_window(window, 0, 0, *width, *height);
    unguard();
    if (!all) return NULL;
    int each = gdk_pixbuf_get_n_channels(all), stride = gdk_pixbuf_get_rowstride(all);
    const uint8_t *from = gdk_pixbuf_read_pixels(all);
    uint8_t *out = malloc((size_t)*width * (size_t)*height * 4), *to = out;
    for (int y = 0; out && y < *height; y++)
        for (int x = 0; x < *width; x++, to += 4) memcpy(to, from + y * stride + x * each, 3), to[3] = 255;
    g_object_unref(all);
    return out;
}

/// 1 or -1 once after Tab went past the end or the start of the page. For `NativeView::tabbed_out`.
int web_tabbed(Web *w) {
    int way = w->tabbed;
    w->tabbed = 0;
    return way;
}

void web_close(Web *w) {
    guard();
    if (left.from == w) left.from = NULL;
    w->closed = true;
    w->wake = NULL;
    if (w->view) {
        g_signal_handlers_disconnect_by_data(w->view, w);
        webkit_web_view_stop_loading(w->view);
    }
    if (w->content) g_signal_handlers_disconnect_by_data(w->content, w);
    g_signal_handlers_disconnect_by_data(w->context, w);
    g_signal_handlers_disconnect_by_data(w->window, w);
    if (!w->print) gdk_window_remove_filter(gtk_widget_get_window(w->window), on_event, w);
    gtk_widget_destroy(w->window);
    w->view = NULL;
    g_clear_object(&w->content);
    // Its processes end with it.
    g_clear_object(&w->context);
    unref(w);
    unguard();
    kick();
}

// ---------------------------------------------------------------- printing, in a process of its own

typedef struct {
    bool over;
    char *why;
    /// How many slides there are. For a document also its paper and edges, in points.
    double said[7];
} Asking;

typedef struct {
    bool over;
    char *why;
} Printing;

static bool until(double seconds, bool *over) {
    gint64 end = g_get_monotonic_time() + (gint64)(seconds * G_USEC_PER_SEC);
    guint tick = g_timeout_add(50, (GSourceFunc)yes, NULL);
    while (!*over && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    g_source_remove(tick);
    return *over;
}

static void on_asked(GObject *view, GAsyncResult *result, void *data) {
    Asking *a = data;
    GError *why = NULL;
    JSCValue *all = webkit_web_view_call_async_javascript_function_finish(WEBKIT_WEB_VIEW(view), result, &why);
    if (why) a->why = strdup(why->message), g_error_free(why);
    for (unsigned i = 0; all && i < G_N_ELEMENTS(a->said); i++) {
        JSCValue *one = jsc_value_object_get_property_at_index(all, i);
        a->said[i] = jsc_value_is_number(one) ? jsc_value_to_double(one) : 0;
        g_object_unref(one);
    }
    if (all) g_object_unref(all);
    a->over = true;
}

static void on_printed(WebKitPrintOperation *o, Printing *p) {
    p->over = true;
}

static void on_print_failed(WebKitPrintOperation *o, GError *why, Printing *p) {
    p->why = strdup(why->message);
}

static gboolean pick_file(GtkPrinter *printer, void *out) {
    if (!gtk_printer_is_virtual(printer) || !gtk_printer_accepts_pdf(printer)) return FALSE;
    *(char **)out = g_strdup(gtk_printer_get_name(printer));
    return TRUE;
}

/// Writes a page as a PDF. The same as in web.m, for a process of its own.
char *web_print(const char *file, const Part *parts, size_t count, const char *css, double width, double height, const double *edges,
                bool slides, const char *out) {
    gtk_disable_setlocale();
    // WebKitGTK prints only with GTK, which wants a display even if nothing shows there.
    if (!gtk_init_check(NULL, NULL)) return strdup("Pages can only be laid out where there is a display, and none was found");
    if (width <= 0) {
        // The paper that people use here.
        setlocale(LC_PAPER, "");
        GtkPaperSize *own = gtk_paper_size_new(NULL);
        double a = gtk_paper_size_get_width(own, GTK_UNIT_POINTS), b = gtk_paper_size_get_height(own, GTK_UNIT_POINTS);
        gtk_paper_size_free(own);
        bool side = width < 0;
        width = side ? MAX(a, b) : MIN(a, b), height = side ? MIN(a, b) : MAX(a, b);
    }
    Web *w = make(file, parts, count, true);
    gtk_window_set_default_size(GTK_WINDOW(w->window), (int)width, (int)height);
    load(w);
    gtk_widget_show(w->window);
    gint64 end = g_get_monotonic_time() + 90 * G_USEC_PER_SEC;
    guint tick = g_timeout_add(50, (GSourceFunc)yes, NULL);
    while (w->loading && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    g_source_remove(tick);
    if (w->loading) return strdup("The page took too long to lay out");
    if (w->error) return strdup(w->error);
    Asking asked = { 0 };
    GVariantDict arguments;
    g_variant_dict_init(&arguments, NULL);
    g_variant_dict_insert(&arguments, "css", "s", css);
    // WebKit lays a page out 1.25 times as wide as its paper, and makes it smaller.
    g_variant_dict_insert(&arguments, "width", "d", slides ? width * 1.25 : 0);
    g_variant_dict_insert(&arguments, "height", "d", height * 1.25);
    webkit_web_view_call_async_javascript_function(w->view,
        "const s = new CSSStyleSheet(); s.replaceSync(css + (width ? `main .slide{width:${width}px!important;height:${Math.floor(height) - 1}px!important;break-after:page;break-inside:avoid}main .slide:last-child{break-after:auto}` : ''));"
        " document.adoptedStyleSheets = [...document.adoptedStyleSheets, s];"
        " for (const i of document.images) i.loading = 'eager';"
        " await Promise.all([document.fonts.ready, ...[...document.images].map((i) => i.decode().catch(() => {}))]);"
        " const sheet = document.querySelector('.sheet'), root = getComputedStyle(document.documentElement), out = [document.querySelectorAll('main .slide').length];"
        " if (sheet && !sheet.classList.contains('old')) { const c = getComputedStyle(sheet);"
        " out.push(parseFloat(root.getPropertyValue('--w')), parseFloat(root.getPropertyValue('--h')),"
        " ...[c.paddingTop, c.paddingRight, c.paddingBottom, c.paddingLeft].map((v) => parseFloat(v) * 0.75)); }"
        " for (const e of document.querySelectorAll('.sheet')) e.style.cssText += ';padding:0!important;margin:0!important;width:auto!important;max-width:none!important;min-height:0!important;box-shadow:none!important';"
        " return out;",
        -1, g_variant_dict_end(&arguments), WORLD, NULL, NULL, on_asked, &asked);
    if (!until(60, &asked.over)) return strdup("The page took too long to lay out");
    if (asked.why) return asked.why;
    const double *said = asked.said;
    if (slides && said[0] < 1) return strdup("There are no slides to write");
    bool has = said[1] > 100 && said[2] > 100 && said[1] < 5000 && said[2] < 5000;
    if (has) width = said[1], height = said[2];
    double edge[4];
    for (int i = 0; i < 4; i++) edge[i] = slides ? 0 : has ? CLAMP(said[3 + i], 0, width / 3) : edges[i];
    // Its name is in the person's language.
    char *printer = NULL;
    gtk_enumerate_printers(pick_file, &printer, NULL, TRUE);
    if (!printer) return strdup("GTK can't write PDFs here, because its printer for files is missing");
    WebKitPrintOperation *operation = webkit_print_operation_new(w->view);
    GtkPrintSettings *settings = gtk_print_settings_new();
    gtk_print_settings_set_printer(settings, printer);
    gtk_print_settings_set(settings, GTK_PRINT_SETTINGS_OUTPUT_FILE_FORMAT, "pdf");
    char *whole = g_canonicalize_filename(out, NULL), *uri = g_filename_to_uri(whole, NULL, NULL);
    gtk_print_settings_set(settings, GTK_PRINT_SETTINGS_OUTPUT_URI, uri);
    GtkPageSetup *setup = gtk_page_setup_new();
    GtkPaperSize *paper = gtk_paper_size_new_custom("abplus", "abplus", width, height, GTK_UNIT_POINTS);
    gtk_page_setup_set_paper_size(setup, paper);
    gtk_page_setup_set_top_margin(setup, edge[0], GTK_UNIT_POINTS);
    gtk_page_setup_set_right_margin(setup, edge[1], GTK_UNIT_POINTS);
    gtk_page_setup_set_bottom_margin(setup, edge[2], GTK_UNIT_POINTS);
    gtk_page_setup_set_left_margin(setup, edge[3], GTK_UNIT_POINTS);
    gtk_print_settings_set_paper_size(settings, paper);
    webkit_print_operation_set_print_settings(operation, settings);
    webkit_print_operation_set_page_setup(operation, setup);
    Printing printed = { 0 };
    g_signal_connect(operation, "finished", G_CALLBACK(on_printed), &printed);
    g_signal_connect(operation, "failed", G_CALLBACK(on_print_failed), &printed);
    webkit_print_operation_print(operation);
    if (!until(300, &printed.over)) return strdup("Printing took too long");
    if (printed.why) return printed.why;
    web_close(w);
    bool gone = false;
    until(0.2, &gone);
    return NULL;
}

// ---------------------------------------------------------------- the picture editor

/// The policy in `edit/picture.m`.
#define EDITOR_POLICY "default-src 'none'; script-src " EDITOR ": 'wasm-unsafe-eval'; style-src " EDITOR ": 'unsafe-inline'; img-src " EDITOR \
    ": blob: data:; font-src " EDITOR ":; connect-src " EDITOR ": data:; form-action 'none'; base-uri 'none'"

static void editor_answer(WebKitURISchemeRequest *request, Held *part, bool good) {
    SoupMessageHeaders *headers = soup_message_headers_new(SOUP_MESSAGE_HEADERS_RESPONSE);
    soup_message_headers_append(headers, "Access-Control-Allow-Origin", "*");
    GInputStream *in = part ? g_memory_input_stream_new_from_bytes(part->bytes) : g_memory_input_stream_new();
    answer(request, in, part ? (gint64)g_bytes_get_size(part->bytes) : 0, good ? 200 : 400, part ? part->mime : "text/plain", headers);
}

typedef struct {
    Web *web;
    WebKitURISchemeRequest *request;
} Heard;

/// Hands what the page sent to the app.
static void on_heard(GObject *stream, GAsyncResult *result, void *data) {
    Heard *h = data;
    Web *w = h->web;
    bool good = g_output_stream_splice_finish(G_OUTPUT_STREAM(stream), result, NULL) >= 0;
    if (!w->closed) {
        GMemoryOutputStream *all = G_MEMORY_OUTPUT_STREAM(stream);
        char *path = g_uri_unescape_string(webkit_uri_scheme_request_get_path(h->request), NULL);
        good = good && path && w->editor(w->context_of_wake, path + strlen("/app/"), g_memory_output_stream_get_data(all), g_memory_output_stream_get_data_size(all));
        g_free(path);
        editor_answer(h->request, NULL, good);
    }
    g_object_unref(h->request);
    g_object_unref(stream);
    g_free(h);
    unref(w);
}

static void on_editor_scheme(WebKitURISchemeRequest *request, void *data) {
    Web *w = data;
    const char *path = webkit_uri_scheme_request_get_path(request);
    if (!g_strcmp0(webkit_uri_scheme_request_get_http_method(request), "POST") && g_str_has_prefix(path, "/app/")) {
        GInputStream *body = webkit_uri_scheme_request_get_http_body(request);
        if (!body) body = g_memory_input_stream_new();
        GOutputStream *all = g_memory_output_stream_new_resizable();
        Heard *h = g_new(Heard, 1);
        *h = (Heard){ w, g_object_ref(request) };
        w->refs++;
        g_output_stream_splice_async(all, body, G_OUTPUT_STREAM_SPLICE_CLOSE_SOURCE | G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET, 0, NULL, on_heard, h);
        g_object_unref(body);
        return;
    }
    Held *part = g_hash_table_lookup(w->parts, path);
    editor_answer(request, part, part);
}

static void say(Web *w, const char *why) {
    if (!w->closed) w->editor(w->context_of_wake, "error", (const uint8_t *)why, strlen(why));
}

static gboolean on_editor_policy(WebKitWebView *view, WebKitPolicyDecision *decision, WebKitPolicyDecisionType type, Web *w) {
    if (type == WEBKIT_POLICY_DECISION_TYPE_RESPONSE) {
        webkit_policy_decision_use(decision);
        return TRUE;
    }
    WebKitNavigationAction *action = webkit_navigation_policy_decision_get_navigation_action(WEBKIT_NAVIGATION_POLICY_DECISION(decision));
    bool ours = type == WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION && !strcmp(webkit_uri_request_get_uri(webkit_navigation_action_get_request(action)), EDITOR_HOME);
    if (ours) webkit_policy_decision_use(decision);
    else webkit_policy_decision_ignore(decision);
    return TRUE;
}

static gboolean on_editor_failed(WebKitWebView *view, WebKitLoadEvent event, const char *uri, GError *why, Web *w) {
    say(w, why->message);
    return TRUE;
}

static void on_editor_dead(WebKitWebView *view, WebKitWebProcessTerminationReason why, Web *w) {
    say(w, "The editor has stopped, and the edits that were not saved are lost. The picture may need more memory than there is");
}

static gboolean on_editor_menu(WebKitWebView *view, WebKitContextMenu *menu, GdkEvent *event, WebKitHitTestResult *hit, Web *w) {
    for (guint i = webkit_context_menu_get_n_items(menu); i-- > 0;) {
        WebKitContextMenuItem *item = webkit_context_menu_get_item_at_position(menu, i);
        WebKitContextMenuAction what = webkit_context_menu_item_get_stock_action(item);
        // Loading the page again would lose the edits.
        bool goes = what == WEBKIT_CONTEXT_MENU_ACTION_RELOAD || what == WEBKIT_CONTEXT_MENU_ACTION_GO_BACK || what == WEBKIT_CONTEXT_MENU_ACTION_GO_FORWARD || what == WEBKIT_CONTEXT_MENU_ACTION_STOP;
        if (goes) webkit_context_menu_remove(menu, item);
    }
    return FALSE;
}

static void on_chosen(GtkNativeDialog *dialog, int answer, WebKitFileChooserRequest *request) {
    char *file = answer == GTK_RESPONSE_ACCEPT ? gtk_file_chooser_get_filename(GTK_FILE_CHOOSER(dialog)) : NULL;
    const char *files[] = { file, NULL };
    if (file) webkit_file_chooser_request_select_files(request, files);
    else webkit_file_chooser_request_cancel(request);
    g_free(file);
    g_object_unref(request);
    gtk_native_dialog_destroy(dialog);
    g_object_unref(dialog);
}

static gboolean on_choose(WebKitWebView *view, WebKitFileChooserRequest *request, Web *w) {
    GtkFileChooserNative *dialog = gtk_file_chooser_native_new("Choose a picture to place on this one", NULL, GTK_FILE_CHOOSER_ACTION_OPEN, NULL, NULL);
    GtkFileFilter *pictures = gtk_file_filter_new();
    gtk_file_filter_set_name(pictures, "Pictures");
    gtk_file_filter_add_mime_type(pictures, "image/*");
    gtk_file_chooser_add_filter(GTK_FILE_CHOOSER(dialog), pictures);
    g_signal_connect(dialog, "response", G_CALLBACK(on_chosen), g_object_ref(request));
    gtk_native_dialog_show(GTK_NATIVE_DIALOG(dialog));
    return TRUE;
}

/// The page of the picture editor. It is our own, so its scripts run. It can load nothing but `parts`. `told` hears what it sends.
Web *draw_new(const EditorPart *parts, size_t count, Told told, void *context) {
    if (!loop.started) return NULL;
    guard();
    Web *w = blank(false);
    w->editor = told;
    w->context_of_wake = context;
    for (size_t i = 0; i < count; i++) {
        Held *h = g_new(Held, 1);
        h->mime = g_strdup(parts[i].mime);
        h->bytes = parts[i].stays ? g_bytes_new_static(parts[i].bytes, parts[i].length) : g_bytes_new(parts[i].bytes, parts[i].length);
        g_hash_table_insert(w->parts, g_strdup(parts[i].path), h);
    }
    open_context(w, EDITOR, on_editor_scheme);
    WebKitSettings *settings = webkit_settings_new_with_settings("enable-webrtc", FALSE, "enable-media-stream", FALSE, "enable-fullscreen", FALSE, //
        "enable-developer-extras", FALSE, "enable-page-cache", FALSE, "enable-dns-prefetching", FALSE, //
        "javascript-can-open-windows-automatically", FALSE, NULL);
    w->view = g_object_new(WEBKIT_TYPE_WEB_VIEW, "web-context", w->context, "settings", settings, "default-content-security-policy", EDITOR_POLICY, NULL);
    g_object_unref(settings);
    g_signal_connect(w->view, "decide-policy", G_CALLBACK(on_editor_policy), w);
    g_signal_connect(w->view, "load-failed", G_CALLBACK(on_editor_failed), w);
    g_signal_connect(w->view, "web-process-terminated", G_CALLBACK(on_editor_dead), w);
    g_signal_connect(w->view, "create", G_CALLBACK(no_window), w);
    g_signal_connect(w->view, "permission-request", G_CALLBACK(on_permission), w);
    g_signal_connect(w->view, "context-menu", G_CALLBACK(on_editor_menu), w);
    g_signal_connect(w->view, "button-press-event", G_CALLBACK(on_press), w);
    g_signal_connect(w->view, "run-file-chooser", G_CALLBACK(on_choose), w);
    const char *refused[] = { "print", "enter-fullscreen", "show-notification", "authenticate" };
    for (unsigned i = 0; i < G_N_ELEMENTS(refused); i++) g_signal_connect(w->view, refused[i], G_CALLBACK(yes), w);
    put(w);
    const char *open = no_sandbox();
    if (open) say(w, open);
    else webkit_web_view_load_uri(w->view, EDITOR_HOME);
    unguard();
    kick();
    return w;
}

/// Gives the page the keyboard.
void draw_focus(Web *w) {
    guard();
    take_keyboard(w, CurrentTime);
    unguard();
    kick();
}
