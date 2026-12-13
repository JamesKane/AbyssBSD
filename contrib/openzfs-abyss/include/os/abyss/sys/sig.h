/* SPDX-License-Identifier: BSD-2-Clause */
#pragma once
#define FORREAL 0
#define JUSTLOOKING 1
int spl_sigpending(void *);
#define SIGPENDING(td) spl_sigpending(td)
