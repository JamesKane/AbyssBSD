/* SPDX-License-Identifier: BSD-2-Clause
 *
 * Otorongo smoke (PHASE6 checklist row 13): a stock GTK 3 window with a button and a label, to see which theme it
 * wears. Prints `theme=NAME icons=NAME cursor=NAME`, then `ready`, and quits by itself after the seconds in
 * argv[1] (default 6). Exit 77 when there is no GTK 3 runtime or no display.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>

typedef void *gp;
static void *gtk;
static void *need(const char *n) {
  void *s = dlsym(gtk, n);
  if (!s) { fprintf(stderr, "no %s\n", n); exit(2); }
  return s;
}
#define F(ret, name, ...) static ret (*name)(__VA_ARGS__)
F(int, gtk_init_check, int *, char ***);
F(gp, gtk_window_new, int);
F(void, gtk_window_set_default_size, gp, int, int);
F(void, gtk_window_set_title, gp, const char *);
F(gp, gtk_box_new, int, int);
F(gp, gtk_button_new_with_label, const char *);
F(gp, gtk_label_new, const char *);
F(void, gtk_box_pack_start, gp, gp, int, int, unsigned);
F(void, gtk_container_add, gp, gp);
F(void, gtk_widget_show_all, gp);
F(gp, gtk_settings_get_default, void);
F(void, g_object_get, gp, const char *, ...);
F(unsigned, g_timeout_add_seconds, unsigned, int (*)(gp), gp);
F(void, gtk_main, void);
F(void, gtk_main_quit, void);
static int quit(gp data) { gtk_main_quit(); return 0; }
int main(int argc, char **argv) {
  gtk = dlopen("libgtk-3.so.0", RTLD_NOW | RTLD_GLOBAL);
  if (!gtk) { printf("no GTK 3: %s\n", dlerror()); return 77; }
#define L(n) *(void **)&n = need(#n)
  L(gtk_init_check); L(gtk_window_new); L(gtk_window_set_default_size); L(gtk_window_set_title);
  L(gtk_box_new); L(gtk_button_new_with_label); L(gtk_label_new); L(gtk_box_pack_start);
  L(gtk_container_add); L(gtk_widget_show_all); L(gtk_settings_get_default); L(g_object_get);
  L(g_timeout_add_seconds); L(gtk_main); L(gtk_main_quit);
  int n = 0;
  if (!gtk_init_check(&n, NULL)) { printf("no display\n"); return 77; }
  char *theme = NULL, *icons = NULL, *cursor = NULL;
  g_object_get(gtk_settings_get_default(), "gtk-theme-name", &theme, "gtk-icon-theme-name", &icons,
               "gtk-cursor-theme-name", &cursor, NULL);
  printf("theme=%s icons=%s cursor=%s\n", theme ? theme : "(none)", icons ? icons : "(none)", cursor ? cursor : "(none)");
  gp w = gtk_window_new(0);
  gtk_window_set_title(w, "GTK Smoke");
  gtk_window_set_default_size(w, 360, 240);
  gp box = gtk_box_new(1, 8);
  gtk_box_pack_start(box, gtk_label_new("A stock GTK 3 window"), 0, 0, 12);
  gtk_box_pack_start(box, gtk_button_new_with_label("Button"), 0, 0, 12);
  gtk_container_add(w, box);
  gtk_widget_show_all(w);
  printf("ready\n"); fflush(stdout);
  g_timeout_add_seconds(argc > 1 ? atoi(argv[1]) : 6, quit, NULL);
  gtk_main();
  return 0;
}
