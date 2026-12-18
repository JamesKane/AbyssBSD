// SPDX-License-Identifier: BSD-2-Clause
// A C client of the option-B facade (stands in for a generated ObjC class).
#include <stdbool.h>
void *oto_window_create(double, double, double, double);
void oto_window_close(void *);
bool oto_window_is_visible(void *);
void oto_window_release(void *);
int main(void) {
  void *w = oto_window_create(0, 0, 400, 300);
  oto_window_close(w);
  int r = oto_window_is_visible(w) ? 1 : 0;
  oto_window_release(w);
  return r;
}
