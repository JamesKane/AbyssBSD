/* SPDX-License-Identifier: BSD-2-Clause
 *
 * pbs's connection to the WindowServer: the seat's selection through
 * ext-data-control (PHASE4 S4.2, P4.0c), which the privileged socket alone
 * offers. Only what pbs does: hear of the selection, read from its offer,
 * and make it ours. The primary selection is left alone.
 */
#ifndef OTO_PBS_WAYLAND_H
#define OTO_PBS_WAYLAND_H

#include <stdbool.h>
#include <stdint.h>

struct pw;

struct pw_hooks {
    void *ctx;
    /* Another program's selection: `offer` names it until the next. Not
     * called for ours. */
    void (*selection)(void *ctx, uint32_t offer, const char *const *mimes, int n);
    /* The selection is empty. */
    void (*emptied)(void *ctx);
    /* Ours is read: write `mime` to `fd` and close it. */
    void (*send)(void *ctx, const char *mime, int fd);
};

/* Connect (WAYLAND_SOCKET or WAYLAND_DISPLAY, or `display`). NULL when there
 * is no server, no seat or no data control; `why` then says which. No hook
 * runs yet. */
struct pw *pw_new(const char *display, const struct pw_hooks *hooks, const char **why);
/* Watch the first seat's selection, from the one there is now. The hooks run
 * inside this and pw_dispatch, and may call on `p`. False when the server
 * has gone. */
bool pw_start(struct pw *p);
void pw_destroy(struct pw *p);

int pw_fd(struct pw *p);
/* Read what has come and handle it, without waiting. False when the
 * connection is gone. */
bool pw_dispatch(struct pw *p);
/* Send what is queued: 1 done, 0 wait for the socket to take more, -1 gone. */
int pw_flush(struct pw *p);

/* Ask offer `offer` for `mime` into `fd`, which the caller closes after.
 * False when the offer has gone. */
bool pw_receive(struct pw *p, uint32_t offer, const char *mime, int fd);
/* Make the selection ours, offered under these names and `mark`; with no
 * names, empty it. A selection that carries `mark` is ours. */
void pw_set_selection(struct pw *p, const char *const *mimes, int n, const char *mark);

#endif
