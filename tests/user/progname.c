/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * progname: checks what a program run through a symbolic link is called.
 * Its command name is the file's, not the link's; kern.proc.pathname is the
 * file's whole path; AT_EXECPATH is the path as given if absolute, and the
 * file's whole path if not. Also that a boolean setting reads as an int into
 * an int's room, and as a byte into a byte's.
 *
 * Runs on FreeBSD too. Exits 0 on success; prints what failed otherwise.
 */

#include <sys/param.h>
#include <sys/auxv.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <sys/wait.h>

#include <err.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("progname: line %d: %s: ", __LINE__, #cond);	\
		printf(__VA_ARGS__);					\
		printf("\n");						\
		failed = 1;						\
	}								\
} while (0)

/* Run through a link: `file` is the program's own path. */
static int
linked(const char *how, const char *file)
{
	char path[PATH_MAX], exec[PATH_MAX];
	int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid() };
	struct kinfo_proc kp;
	size_t len = sizeof(kp);

	CHECK(sysctl(mib, 4, &kp, &len, NULL, 0) == 0 &&
	    strcmp(kp.ki_comm, strrchr(file, '/') + 1) == 0, "%s", kp.ki_comm);
	mib[2] = KERN_PROC_PATHNAME;
	mib[3] = -1;
	len = sizeof(path);
	CHECK(sysctl(mib, 4, path, &len, NULL, 0) == 0 &&
	    strcmp(path, file) == 0, "%s, not %s", path, file);
	CHECK(elf_aux_info(AT_EXECPATH, exec, sizeof(exec)) == 0 &&
	    strcmp(exec, how[0] == '/' ? how : file) == 0, "%s", exec);
	return (failed);
}

static void
run(const char *how, const char *file)
{
	int status;
	pid_t pid;

	fflush(stdout);
	if ((pid = fork()) == -1)
		err(1, "fork");
	if (pid == 0) {
		execl(how, "a name", "linked", how, file, (char *)NULL);
		err(1, "exec %s", how);
	}
	CHECK(waitpid(pid, &status, 0) == pid && status == 0, "%s: status %#x",
	    how, status);
}

static void
booleans(void)
{
	int n = -1;
	bool b = false;
	size_t len = sizeof(n);

	CHECK(sysctlbyname("debug.ptrace_attach_transparent", &n, &len, NULL,
	    0) == 0 && len == sizeof(n) && n == 1, "%d, %zu bytes", n, len);
	len = sizeof(b);
	CHECK(sysctlbyname("debug.ptrace_attach_transparent", &b, &len, NULL,
	    0) == 0 && len == sizeof(b) && b, "%d, %zu bytes", b, len);
}

int
main(int argc, char *argv[])
{
	char dir[] = "/tmp/progname.XXXXXX", link[64], self[PATH_MAX], real[PATH_MAX];

	if (argc == 4 && strcmp(argv[1], "linked") == 0)
		return (linked(argv[2], argv[3]));
	if (elf_aux_info(AT_EXECPATH, self, sizeof(self)) != 0 ||
	    realpath(self, real) == NULL)
		errx(1, "where am I?");
	if (mkdtemp(dir) == NULL)
		err(1, "mkdtemp");
	snprintf(link, sizeof(link), "%s/other.txt", dir);
	if (symlink(real, link) != 0 || chdir(dir) != 0)
		err(1, "symlink");
	run(link, real);
	run("./other.txt", real);
	run("other.txt", real);
	booleans();
	(void)unlink(link);
	(void)rmdir(dir);
	if (failed == 0)
		printf("progname: ok\n");
	return (failed);
}
