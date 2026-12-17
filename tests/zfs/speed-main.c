/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * zfs_speed on a directory of FreeBSD's:  speed-main DIR LABEL  (tests/zfs/speed.h).
 */

#include "speed.h"

int
main(int argc, char **argv)
{
	if (argc != 3) {
		fprintf(stderr, "usage: speed-main dir label\n");
		return (2);
	}
	return (zfs_speed(argv[1], argv[2]) == 0 ? 0 : 1);
}
