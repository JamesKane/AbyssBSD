/* SPDX-License-Identifier: BSD-2-Clause */
/* Reads AbyssBSD's RAM through /dev/mem: "s HEX" finds a 2 MiB aligned page starting with those
 * bytes; "p ADDR LEN" reads physical memory. Read-only. */
#include <sys/types.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(void) {
	static char line[4096]; static unsigned char b[65536];
	int fd = open("/dev/mem", O_RDONLY);
	if (fd < 0) { perror("mem"); return 1; }
	while (fgets(line, sizeof line, stdin)) {
		if (line[0] == 's') {
			unsigned char sig[256]; int n = 0; char *h = line + 2; unsigned v;
			while (n < 256 && sscanf(h, "%2x", &v) == 1) { sig[n++] = v; h += 2; }
			for (off_t pa = 0; pa < 0x1900000000LL; pa += 2 << 20)
				if (pread(fd, b, n, pa) == n && !memcmp(b, sig, n)) printf("%jx ", (intmax_t)pa);
			printf("\n");
		} else {
			unsigned long pa, len; if (sscanf(line, "p %lx %lx", &pa, &len) != 2 || len > sizeof b) { printf("bad\n"); fflush(stdout); continue; }
			ssize_t r = pread(fd, b, len, pa);
			if (r < 0) printf("fault"); else for (ssize_t i = 0; i < r; i++) printf("%02x", b[i]);
			printf("\n");
		}
		fflush(stdout);
	}
}
