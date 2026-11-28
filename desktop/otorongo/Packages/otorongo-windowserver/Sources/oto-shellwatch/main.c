/* SPDX-License-Identifier: BSD-2-Clause
 *
 * oto-shellwatch: a stand-in for the Phase 4 menu bar, for tests (PHASE3
 * exit criterion 6). It binds otorongo_shell_v1 on a privileged connection
 * and prints one line per `focused` event:
 *
 *     focused <app number> <menu address>
 *
 * The privileged socket accepts only connections its WindowServer's parent
 * made (P2.8), so the parent connects and hands the connected socket over:
 * `oto-shellwatch --fd 0` with it as standard input, as loginwindow hands
 * shell processes theirs. A path also works, for a WindowServer this
 * process's parent started. Not part of the product.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "tc.h"

static int usage(FILE *f) {
    fprintf(f, "usage: oto-shellwatch --fd N | <privileged socket path>\n"
               "  prints `focused <app> <menu address>` for each focus change\n");
    return f == stdout ? 0 : 2;
}

int main(int argc, char **argv) {
    if (argc < 2) return usage(stderr);
    if (strcmp(argv[1], "--help") == 0) return usage(stdout);
    struct tc_client *c = NULL;
    if (strcmp(argv[1], "--fd") == 0) {
        if (argc < 3) return usage(stderr);
        c = tc_connect_fd(atoi(argv[2]));
    } else {
        c = tc_connect(argv[1]);
    }
    if (!c) { fprintf(stderr, "oto-shellwatch: cannot connect\n"); return 1; }

    uint32_t name = 0;
    for (int i = 0; i < 500 && !name; i++) {
        if (!tc_pump(c)) break;
        name = tc_global_name(c, "otorongo_shell_v1");
        if (!name) usleep(2000);
    }
    if (!name || !tc_shell_bind(c, name)) {
        fprintf(stderr, "oto-shellwatch: no otorongo_shell_v1 (not a privileged connection?)\n");
        return 1;
    }
    printf("bound\n");
    fflush(stdout);

    int seen = 0;
    while (tc_pump(c)) {
        int n = tc_shell_focus_events(c);
        if (n != seen) {
            seen = n;
            const char *a = tc_shell_focused_address(c);
            printf("focused %u %s\n", tc_shell_focused(c), a ? a : "");
            fflush(stdout);
        }
        usleep(2000);
    }
    tc_disconnect(c);
    return 0;
}
