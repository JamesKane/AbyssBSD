/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * PAM through dlopen (PHASE6 S3). PAM's structures and the handful of calls
 * used here are the Sun specification's, which Linux-PAM and FreeBSD's OpenPAM
 * both follow, so they are declared here instead of included: the headers are
 * not installed on every development system, and the library is looked for
 * only when somebody logs in.
 */
#include "oto_platform.h"

#include <dlfcn.h>
#include <sys/socket.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct oto_pam_message { int msg_style; const char *msg; };
struct oto_pam_response { char *resp; int resp_retcode; };
struct oto_pam_conv {
    int (*conv)(int, const struct oto_pam_message **, struct oto_pam_response **, void *);
    void *appdata_ptr;
};

enum { OTO_PAM_SUCCESS = 0, OTO_PAM_PROMPT_ECHO_OFF = 1, OTO_PAM_PROMPT_ECHO_ON = 2 };

typedef int (*pam_start_t)(const char *, const char *, const struct oto_pam_conv *, void **);
typedef int (*pam_call_t)(void *, int);

/* Answers every password prompt with the password; refuses what it cannot answer. */
static int conversation(int n, const struct oto_pam_message **msg, struct oto_pam_response **resp, void *data)
{
    const char *password = data;
    if (n <= 0) return 1;
    struct oto_pam_response *r = calloc((size_t)n, sizeof *r);
    if (!r) return 1;
    for (int i = 0; i < n; i++) {
        if (msg[i]->msg_style == OTO_PAM_PROMPT_ECHO_OFF || msg[i]->msg_style == OTO_PAM_PROMPT_ECHO_ON) {
            r[i].resp = strdup(password);
            if (!r[i].resp) {
                for (int j = 0; j < i; j++) free(r[j].resp);
                free(r);
                return 1;
            }
        }
    }
    *resp = r;
    return OTO_PAM_SUCCESS;
}

static void say(char *why, size_t len, const char *text)
{
    if (why && len) snprintf(why, len, "%s", text);
}

int oto_pam_authenticate(const char *library, const char *service, const char *user,
                         const char *password, char *why, size_t why_len)
{
    static const char *const names[] = { "libpam.so.0", "libpam.so.6", "libpam.so", NULL };
    void *lib = NULL;
    if (library) {
        lib = dlopen(library, RTLD_NOW);
    } else {
        for (int i = 0; names[i] && !lib; i++) lib = dlopen(names[i], RTLD_NOW);
    }
    if (!lib) { say(why, why_len, "PAM is not available"); return 2; }
    pam_start_t start = (pam_start_t)dlsym(lib, "pam_start");
    pam_call_t authenticate = (pam_call_t)dlsym(lib, "pam_authenticate");
    pam_call_t account = (pam_call_t)dlsym(lib, "pam_acct_mgmt");
    pam_call_t end = (pam_call_t)dlsym(lib, "pam_end");
    if (!start || !authenticate || !account || !end) {
        say(why, why_len, "PAM is not complete");
        dlclose(lib);
        return 2;
    }
    /* The conversation reads this copy; it is wiped below. */
    size_t n = strlen(password);
    char *copy = malloc(n + 1);
    if (!copy) { dlclose(lib); say(why, why_len, "out of memory"); return 2; }
    memcpy(copy, password, n + 1);
    struct oto_pam_conv conv = { conversation, copy };
    void *handle = NULL;
    int rc = start(service, user, &conv, &handle);
    int result;
    if (rc != OTO_PAM_SUCCESS || !handle) {
        say(why, why_len, "PAM could not start");
        result = 2;
    } else {
        rc = authenticate(handle, 0);
        if (rc == OTO_PAM_SUCCESS) rc = account(handle, 0);
        result = rc == OTO_PAM_SUCCESS ? 0 : 1;
        end(handle, rc);
    }
    /* volatile so that the compiler does not drop the wipe */
    volatile char *w = copy;
    for (size_t i = 0; i < n; i++) w[i] = 0;
    free(copy);
    dlclose(lib);
    return result;
}

void oto_wipe(void *p, size_t len)
{
    /* volatile so that the compiler does not drop the wipe */
    volatile unsigned char *w = p;
    for (size_t i = 0; i < len; i++) w[i] = 0;
}

int oto_seqpacket_socket(void)
{
    return socket(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
}

int oto_seqpacket_pair(int fds[2])
{
    return socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC | SOCK_NONBLOCK, 0, fds);
}
