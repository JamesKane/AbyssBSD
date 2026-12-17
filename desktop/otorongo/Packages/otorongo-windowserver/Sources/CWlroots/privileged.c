/* SPDX-License-Identifier: BSD-2-Clause
 *
 * The privileged socket, the global filter and otorongo_shell_v1 (PHASE2
 * P2.8, WINDOWSERVER-AND-SHELL §4.2). From ADE's `menus.c` (e329b0c2^,
 * relicensed BSD-2-Clause by the owner), without the menu protocols, the
 * jails or gtk_shell1.
 *
 * libwayland does not record which socket a client it accepted came
 * through, so the WindowServer accepts the privileged socket's connections
 * itself and calls `wl_client_create`: those clients are the privileged
 * ones. A global filter hides the privileged globals from every other
 * client, and otorongo_shell_v1's bind refuses a client that names it
 * anyway. C, because the generated event senders are static inlines around
 * the variadic `wl_resource_post_event`, and the lists are `wl_list`s.
 *
 * Mode 0600 keeps other users out, but not the user's own applications,
 * and any of them could find the socket in XDG_RUNTIME_DIR. So a connection
 * is kept only if the process that made it is the WindowServer's parent
 * (loginwindow, which connects on behalf of each shell process and hands
 * the connection over as WAYLAND_SOCKET) or the WindowServer itself (tests
 * that run it in process). The peer's credentials are the ones it had at
 * connect(2), so a connection loginwindow made stays loginwindow's after it
 * is passed on; an application connecting by path is the application.
 */
#define _GNU_SOURCE   /* accept4 on glibc */
#include "cwlroots.h"
#include "otorongo-shell-v1-protocol.h"

#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>
#if defined(__FreeBSD__)
#include <sys/ucred.h>
#endif

struct privileged_client {
    struct wl_client *client;
    struct wl_listener destroy;
    struct wl_list link;
};

struct tw_privileged {
    struct wl_display *display;
    struct tw_shell_hooks hooks;
    struct wl_global *shell_global;
    /* Globals only privileged clients are offered. Grown at setup only. */
    const struct wl_global **globals;
    int nglobals, capacity;
    struct wl_list shells;          /* otorongo_shell_v1 resources */
    struct wl_list clients;         /* struct privileged_client */
    int fd;
    struct wl_event_source *source;
    char path[108];
    int accepted, refused;
};

/* MARK: - Who is privileged */

bool tw_client_is_privileged(struct tw_privileged *p, const struct wl_client *client) {
    if (!p || !client) return false;
    struct privileged_client *c;
    wl_list_for_each(c, &p->clients, link) {
        if (c->client == client) return true;
    }
    return false;
}

static bool global_filter(const struct wl_client *client, const struct wl_global *global, void *data) {
    struct tw_privileged *p = data;
    if (global == p->shell_global) return tw_client_is_privileged(p, client);
    for (int i = 0; i < p->nglobals; i++)
        if (global == p->globals[i]) return tw_client_is_privileged(p, client);
    return true;
}

bool tw_privileged_add_global(struct tw_privileged *p, const struct wl_global *global) {
    if (!p || !global) return false;
    if (p->nglobals == p->capacity) {
        int cap = p->capacity ? p->capacity * 2 : 8;
        const struct wl_global **g = realloc(p->globals, (size_t)cap * sizeof(*g));
        if (!g) return false;
        p->globals = g;
        p->capacity = cap;
    }
    p->globals[p->nglobals++] = global;
    return true;
}

static void privileged_client_destroyed(struct wl_listener *listener, void *data) {
    (void)data;
    struct privileged_client *c = wl_container_of(listener, c, destroy);
    wl_list_remove(&c->link);
    free(c);
}

/* Make `client` privileged: it came through the privileged socket. */
static bool adopt(struct tw_privileged *p, struct wl_client *client) {
    struct privileged_client *c = calloc(1, sizeof(*c));
    if (!c) return false;
    c->client = client;
    c->destroy.notify = privileged_client_destroyed;
    wl_client_add_destroy_listener(client, &c->destroy);
    wl_list_insert(&p->clients, &c->link);
    p->accepted++;
    return true;
}

/* The pid and uid of the process that connected `fd`; false if the system
 * won't say. */
static bool peer_of(int fd, pid_t *pid, uid_t *uid) {
#if defined(__linux__)
    struct ucred cr;
    socklen_t len = sizeof(cr);
    if (getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &cr, &len) != 0) return false;
    *pid = cr.pid; *uid = cr.uid;
    return true;
#elif defined(__FreeBSD__)
    struct xucred cr;
    socklen_t len = sizeof(cr);
    if (getsockopt(fd, SOL_LOCAL, LOCAL_PEERCRED, &cr, &len) != 0 || cr.cr_version != XUCRED_VERSION) return false;
    *pid = cr.cr_pid; *uid = cr.cr_uid;     /* cr_pid: FreeBSD 13 and later */
    return true;
#else
    (void)fd; (void)pid; (void)uid;
    return false;
#endif
}

/* Whether the process behind `fd` may be a privileged client: this user,
 * and loginwindow (our parent) or this process. */
static bool peer_may_connect(int fd) {
    pid_t pid; uid_t uid;
    if (!peer_of(fd, &pid, &uid)) return false;
    if (uid != getuid()) return false;
    return pid == getppid() || pid == getpid();
}

static int privileged_accept(int fd, uint32_t mask, void *data) {
    struct tw_privileged *p = data;
    (void)mask;
    int c = accept4(fd, NULL, NULL, SOCK_CLOEXEC);
    if (c < 0) return 0;
    if (!peer_may_connect(c)) { close(c); p->refused++; return 0; }
    struct wl_client *client = wl_client_create(p->display, c);   /* takes the fd */
    if (!client) { close(c); return 0; }
    if (!adopt(p, client)) wl_client_destroy(client);
    return 0;
}

int tw_privileged_socket_add(struct tw_privileged *p, const char *path) {
    if (p->fd >= 0) return -EEXIST;
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    if (strlen(path) >= sizeof(addr.sun_path)) return -ENAMETOOLONG;
    strcpy(addr.sun_path, path);
    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0) return -errno;
    /* A live WindowServer on this path keeps it: connect first, and take the
     * path only from nobody (ENOENT) or a socket left by a crash. */
    int probe = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (probe >= 0) {
        int r = connect(probe, (struct sockaddr *)&addr, sizeof(addr));
        int e = errno;
        close(probe);
        if (r == 0) { close(fd); return -EADDRINUSE; }
        if (e == ECONNREFUSED) unlink(path);
    }
    /* Mode 0600 from the start: a umask, not a chmod after the bind, so no
     * other user can connect in between. */
    mode_t old = umask(0177);
    int b = bind(fd, (struct sockaddr *)&addr, sizeof(addr));
    umask(old);
    if (b != 0 || listen(fd, 16) != 0) {
        int e = errno;
        close(fd);
        if (b == 0) unlink(path);
        return -e;
    }
    struct wl_event_loop *loop = wl_display_get_event_loop(p->display);
    p->source = wl_event_loop_add_fd(loop, fd, WL_EVENT_READABLE, privileged_accept, p);
    if (!p->source) { close(fd); unlink(path); return -ENOMEM; }
    p->fd = fd;
    strcpy(p->path, path);
    return 0;
}

int tw_privileged_accepted(struct tw_privileged *p) { return p ? p->accepted : 0; }
int tw_privileged_refused(struct tw_privileged *p) { return p ? p->refused : 0; }

/* MARK: - otorongo_shell_v1 */

/* One binding of otorongo_shell_v1: whether it asked for the listing to be
 * pushed. Freed with its resource. */
struct shell_binding {
    struct tw_privileged *p;
    bool watching, switching, keys;
};

static struct tw_privileged *shell_of(struct wl_resource *r) {
    struct shell_binding *b = wl_resource_get_user_data(r);
    return b->p;
}

static void shell_watch(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    struct shell_binding *b = wl_resource_get_user_data(resource);
    b->watching = true;
    if (b->p && b->p->hooks.watch) b->p->hooks.watch(b->p->hooks.ctx, resource);
}

static void shell_destroy(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static void shell_list(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    struct tw_privileged *p = shell_of(resource);
    if (p && p->hooks.list) p->hooks.list(p->hooks.ctx, resource);
    else otorongo_shell_v1_send_done(resource);
}

#define SHELL_APP_REQUEST(name)                                                              \
    static void shell_##name(struct wl_client *client, struct wl_resource *resource,         \
                             uint32_t app) {                                                 \
        (void)client;                                                                        \
        struct tw_privileged *p = shell_of(resource);                                        \
        if (p && p->hooks.name) p->hooks.name(p->hooks.ctx, app);                            \
    }
SHELL_APP_REQUEST(activate_app)
static void shell_activate_app_keeping_desktop(struct wl_client *client, struct wl_resource *resource,
                                               uint32_t app) {
    struct tw_privileged *p = shell_of(resource);
    if (p && p->hooks.activate_app_keeping_desktop)
        p->hooks.activate_app_keeping_desktop(p->hooks.ctx, client, app);
}
static void shell_set_minimize_effect(struct wl_client *client, struct wl_resource *resource,
                                      uint32_t effect) {
    (void)client;
    struct tw_privileged *p = shell_of(resource);
    if (p && p->hooks.set_minimize_effect) p->hooks.set_minimize_effect(p->hooks.ctx, effect);
}
SHELL_APP_REQUEST(hide_app)
SHELL_APP_REQUEST(hide_others)
SHELL_APP_REQUEST(activate_window)
SHELL_APP_REQUEST(force_quit)

static void shell_show_all(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    struct tw_privileged *p = shell_of(resource);
    if (p && p->hooks.show_all) p->hooks.show_all(p->hooks.ctx);
}

/* Every request of the version gets a slot: a NULL one crashes the server
 * the first time a client sends it (ADE HANDOFF §2.3). */
static void shell_take_switching(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    struct shell_binding *b = wl_resource_get_user_data(resource);
    b->switching = true;
}

static void shell_take_key_equivalents(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    struct shell_binding *b = wl_resource_get_user_data(resource);
    if (b->keys) return;
    b->keys = true;
    if (b->p && b->p->hooks.menu_bar_changed) b->p->hooks.menu_bar_changed(b->p->hooks.ctx);
}

static const struct otorongo_shell_v1_interface shell_impl = {
    .destroy = shell_destroy,
    .list = shell_list,
    .activate_app = shell_activate_app,
    .hide_app = shell_hide_app,
    .hide_others = shell_hide_others,
    .show_all = shell_show_all,
    .activate_window = shell_activate_window,
    .force_quit = shell_force_quit,
    .watch = shell_watch,
    .take_switching = shell_take_switching,
    .take_key_equivalents = shell_take_key_equivalents,
    .activate_app_keeping_desktop = shell_activate_app_keeping_desktop,
    .set_minimize_effect = shell_set_minimize_effect,
};

static void shell_resource_destroyed(struct wl_resource *resource) {
    /* Safe after tw_privileged_destroy too: it re-initialises every link,
     * and leaves no `p` to call. */
    wl_list_remove(wl_resource_get_link(resource));
    struct shell_binding *b = wl_resource_get_user_data(resource);
    struct tw_privileged *p = b->p;
    bool was_menu_bar = b->keys;
    free(b);
    if (was_menu_bar && p && p->hooks.menu_bar_changed) p->hooks.menu_bar_changed(p->hooks.ctx);
}

static void shell_bind(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct tw_privileged *p = data;
    /* The filter already hid it; this is the second lock on the same door,
     * for a client that guesses the name. */
    if (!tw_client_is_privileged(p, client)) {
        wl_client_post_implementation_error(client, "otorongo_shell_v1 is not offered to you");
        return;
    }
    struct wl_resource *r = wl_resource_create(client, &otorongo_shell_v1_interface, (int)version, id);
    struct shell_binding *b = r ? calloc(1, sizeof *b) : NULL;
    if (!b) {
        if (r) wl_resource_destroy(r);
        wl_client_post_no_memory(client);
        return;
    }
    b->p = p;
    wl_resource_set_implementation(r, &shell_impl, b, shell_resource_destroyed);
    wl_list_insert(&p->shells, wl_resource_get_link(r));
    if (p->hooks.bound) p->hooks.bound(p->hooks.ctx, r);
}

static const char *nz(const char *s) { return s ? s : ""; }

void tw_shell_send_focused(struct wl_resource *shell, uint32_t app, const char *app_id, const char *address) {
    otorongo_shell_v1_send_focused(shell, app, nz(app_id), nz(address));
}

void tw_shell_send_focused_all(struct tw_privileged *p, uint32_t app, const char *app_id, const char *address) {
    struct wl_resource *r;
    wl_resource_for_each(r, &p->shells) tw_shell_send_focused(r, app, app_id, address);
}

void tw_shell_send_application(struct wl_resource *shell, uint32_t app, const char *app_id, int32_t pid,
                               bool hidden) {
    otorongo_shell_v1_send_application(shell, app, nz(app_id), pid, hidden ? 1 : 0);
}

void tw_shell_send_window(struct wl_resource *shell, uint32_t app, uint32_t window, const char *title,
                          bool minimized) {
    otorongo_shell_v1_send_window(shell, app, window, nz(title), minimized ? 1 : 0);
}

void tw_shell_send_done(struct wl_resource *shell) { otorongo_shell_v1_send_done(shell); }

int tw_shell_send_switch(struct tw_privileged *p, bool forward) {
    if (!p) return 0;
    int n = 0;
    struct wl_resource *r;
    wl_resource_for_each(r, &p->shells) {
        struct shell_binding *b = wl_resource_get_user_data(r);
        if (!b->switching) continue;
        otorongo_shell_v1_send_switch_applications(r, forward ? 1 : 0);
        n++;
    }
    return n;
}

struct wl_client *tw_shell_switch_client(struct tw_privileged *p) {
    if (!p) return NULL;
    struct wl_resource *r;
    wl_resource_for_each(r, &p->shells) {
        struct shell_binding *b = wl_resource_get_user_data(r);
        if (b->switching) return wl_resource_get_client(r);
    }
    return NULL;
}

int tw_shell_send_key_equivalent(struct tw_privileged *p, uint32_t keysym, uint32_t modifiers) {
    if (!p) return 0;
    int n = 0;
    struct wl_resource *r;
    wl_resource_for_each(r, &p->shells) {
        struct shell_binding *b = wl_resource_get_user_data(r);
        if (!b->keys) continue;
        otorongo_shell_v1_send_key_equivalent(r, keysym, modifiers);
        n++;
    }
    return n;
}

void tw_shell_send_switch_ended(struct tw_privileged *p, bool cancelled) {
    if (!p) return;
    struct wl_resource *r;
    wl_resource_for_each(r, &p->shells) {
        struct shell_binding *b = wl_resource_get_user_data(r);
        if (b->switching) otorongo_shell_v1_send_switch_ended(r, cancelled ? 1 : 0);
    }
}

void tw_shell_send_force_quit_requested_all(struct tw_privileged *p, uint32_t app) {
    struct wl_resource *r;
    wl_resource_for_each(r, &p->shells) otorongo_shell_v1_send_force_quit_requested(r, app);
}

void tw_shell_send_changed(struct wl_resource *shell) { otorongo_shell_v1_send_changed(shell); }

int tw_shell_each_watcher(struct tw_privileged *p, void (*each)(void *ctx, struct wl_resource *shell), void *ctx) {
    if (!p) return 0;
    int n = 0;
    struct wl_resource *r;
    wl_resource_for_each(r, &p->shells) {
        struct shell_binding *b = wl_resource_get_user_data(r);
        if (!b->watching) continue;
        n++;
        if (each) each(ctx, r);
    }
    return n;
}

pid_t tw_client_process(struct wl_client *client) {
    pid_t pid = 0;
    if (client) wl_client_get_credentials(client, &pid, NULL, NULL);
    return pid;
}

int tw_shell_count(struct tw_privileged *p) { return p ? wl_list_length(&p->shells) : 0; }

bool tw_shell_has_menu_bar(struct tw_privileged *p) {
    if (!p) return false;
    struct wl_resource *r;
    wl_resource_for_each(r, &p->shells) {
        struct shell_binding *b = wl_resource_get_user_data(r);
        if (b->keys) return true;
    }
    return false;
}

/* MARK: - Setup */

struct tw_privileged *tw_privileged_create(struct wl_display *display, const struct tw_shell_hooks *hooks) {
    struct tw_privileged *p = calloc(1, sizeof(*p));
    if (!p) return NULL;
    p->display = display;
    if (hooks) p->hooks = *hooks;
    p->fd = -1;
    wl_list_init(&p->shells);
    wl_list_init(&p->clients);
    p->shell_global = wl_global_create(display, &otorongo_shell_v1_interface, 4, p, shell_bind);
    if (!p->shell_global) { free(p); return NULL; }
    wl_display_set_global_filter(display, global_filter, p);
    return p;
}

void tw_privileged_destroy(struct tw_privileged *p) {
    if (!p) return;
    wl_display_set_global_filter(p->display, NULL, NULL);
    if (p->shell_global) wl_global_destroy(p->shell_global);
    if (p->source) wl_event_source_remove(p->source);
    if (p->fd >= 0) { close(p->fd); unlink(p->path); }
    /* Detach whatever outlives us: resources and clients free their own
     * entries later, and must not write into this struct when they do. */
    struct wl_resource *r, *rt;
    wl_resource_for_each_safe(r, rt, &p->shells) {
        wl_list_init(wl_resource_get_link(r));
        struct shell_binding *b = wl_resource_get_user_data(r);
        b->p = NULL;            /* still freed with its resource */
    }
    struct privileged_client *c, *ct;
    wl_list_for_each_safe(c, ct, &p->clients, link) wl_list_init(&c->link);
    free(p->globals);
    free(p);
}
