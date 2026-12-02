/* SPDX-License-Identifier: BSD-2-Clause
 *
 * Otorongo smoke (PHASE5 T3): a stock GTK 3 application asks for a file with a
 * GtkFileChooserNative. With GTK_USE_PORTAL=1 GTK sends that to
 * org.freedesktop.portal.Desktop on the session "bus", which dbus-bridge
 * answers with Otorongo's own panel. Prints `chose=<path>` or `cancelled`.
 * Exit 77 when there is no GTK 3 runtime.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>

typedef void *gp;
int main(void) {
  void *gtk = dlopen("libgtk-3.so.0", RTLD_NOW | RTLD_GLOBAL);
  if (!gtk) { printf("no GTK 3: %s\n", dlerror()); return 77; }
#define NEED(name) void *name = dlsym(gtk, #name); if (!name) { printf("no %s\n", #name); return 2; }
  NEED(gtk_init_check) NEED(gtk_file_chooser_native_new) NEED(gtk_native_dialog_run)
  NEED(gtk_file_chooser_get_filename) NEED(g_free)
  int argc = 0;
  if (!((int (*)(int *, char ***))gtk_init_check)(&argc, NULL)) { printf("no display\n"); return 77; }
  gp d = ((gp (*)(const char *, gp, int, const char *, const char *))gtk_file_chooser_native_new)("Open", NULL, 0, "Open", "Cancel");
  printf("ready\n"); fflush(stdout);
  int r = ((int (*)(gp))gtk_native_dialog_run)(d);
  if (r == -3) {   /* GTK_RESPONSE_ACCEPT */
    char *f = ((char *(*)(gp))gtk_file_chooser_get_filename)(d);
    printf("chose=%s\n", f ? f : "(null)");
  } else printf("cancelled (%d)\n", r);
  fflush(stdout);
  return 0;
}
