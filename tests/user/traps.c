/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * traps: what each fault of a program's own becomes: the signal, its code,
 * its address and its trap number, as FreeBSD's trap() (amd64) and
 * do_el0_sync() (arm64) choose them, and the traps that are the kernel's to
 * settle without the program knowing.
 *
 * Runs on FreeBSD too. Exits 0 when every check holds; prints what fails.
 */

#include <sys/param.h>
#include <sys/auxv.h>
#include <sys/cpuset.h>
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <sys/wait.h>

#include <machine/cpufunc.h>
#ifdef __amd64__
#include <machine/specialreg.h>
#endif

#include <setjmp.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <ucontext.h>
#include <unistd.h>

static int failures;
static sigjmp_buf jump;
static volatile int got_sig, got_code, got_trapno;
static volatile uintptr_t got_addr;

#define	ANY	((uintptr_t)-1)

static void
on_fault(int sig, siginfo_t *si, void *uc)
{
	(void)uc;
	got_sig = sig;
	got_code = si->si_code;
	got_trapno = si->si_trapno;
	got_addr = (uintptr_t)si->si_addr;
	siglongjmp(jump, 1);
}

/* Runs `fn`, which has to fault as said. */
static void
expect(const char *what, void (*fn)(void), int sig, int code, uintptr_t addr,
    int trapno)
{
	got_sig = got_code = got_trapno = 0;
	got_addr = 0;
	if (sigsetjmp(jump, 1) == 0)
		fn();
#ifdef __amd64__
	/* The flags are as the fault left them. */
	__asm volatile("pushfq; andq $~0x40100, (%%rsp); popfq" ::: "cc", "memory");
#endif
	if (got_sig != sig || got_code != code || got_trapno != trapno ||
	    (addr != ANY && got_addr != addr)) {
		printf("traps: %s: signal %d code %d trap %d address %#lx, "
		    "want %d %d %d %#lx\n", what, got_sig, got_code, got_trapno,
		    (unsigned long)got_addr, sig, code, trapno,
		    (unsigned long)addr);
		failures++;
	}
}

/* An instruction that faults, with a name for where it is. */
#define	AT(name)	".globl at_" #name "\nat_" #name ":\n"
#define	FAULT(name, before, insn, ...)					\
	extern char at_##name[];					\
	static void __attribute__((noinline, used))			\
	do_##name(void)							\
	{								\
		__asm volatile(before "\n" AT(name) insn __VA_ARGS__);	\
	}
#define	PC(name)	((uintptr_t)at_##name)

#ifdef __amd64__
FAULT(int3, "", "int3; nop")
FAULT(ud2, "", "ud2")
FAULT(hlt, "", "hlt")
FAULT(far_load, "movabsq $0x1234567890abcdef, %%rax", "movq (%%rax), %%rax",
    ::: "rax")
FAULT(far_stack, "movq %%rbp, %%rcx; movabsq $0x1234567890abcdef, %%rbp",
    "movq (%%rbp), %%rax; movq %%rcx, %%rbp", ::: "rax", "rcx")
FAULT(divide, "xorl %%ecx, %%ecx; xorl %%edx, %%edx; movl $1, %%eax",
    "divl %%ecx", ::: "rax", "rcx", "rdx", "cc")
FAULT(unaligned, "subq $128, %%rsp; pushfq; orq $0x40000, (%%rsp); popfq",
    "movl 1(%%rsp), %%eax", ::: "rax", "cc", "memory")
FAULT(step, "subq $128, %%rsp; pushfq; orq $0x100, (%%rsp); popfq; nop",
    "nop", ::: "cc", "memory")
FAULT(icebp, ".byte 0xf1", "nop")

/* Sets the x87 control word to `cw` and computes a / b. */
static unsigned short cw;
static unsigned int csr;
static volatile float fa, fb, fr;

static void __attribute__((noinline))
do_x87(void)
{
	__asm volatile("fninit; fldcw %0; flds %1; fdivs %2; fstps %3; fwait"
	    :: "m" (cw), "m" (fa), "m" (fb), "m" (fr));
}

static void __attribute__((noinline))
do_sse(void)
{
	__asm volatile("ldmxcsr %0; movss %1, %%xmm0; divss %2, %%xmm0; "
	    "movss %%xmm0, %3" :: "m" (csr), "m" (fa), "m" (fb), "m" (fr) :
	    "xmm0");
}

/*
 * QEMU's own emulation of an x86 CPU, not KVM's or bhyve's: it raises no
 * unmasked SSE or x87 stack exception and no alignment check, and takes a
 * bad stack address for any other.
 */
static bool
emulated(void)
{
	u_int r[4];

	do_cpuid(1, r);
	if ((r[2] & CPUID2_HV) == 0)
		return (false);
	do_cpuid(0x40000000, r);
	return (memcmp(&r[1], "TCGTCGTCGTCG", 12) == 0);
}

/* Pops an empty x87 stack: invalid too, but the stack is the better answer. */
static void __attribute__((noinline))
do_x87_stack(void)
{
	cw = 0x037e;
	__asm volatile("fninit; fldcw %0; fstps %1; fwait"
	    :: "m" (cw), "m" (fr));
}

static void
machine(void)
{
	static const struct {
		const char *what;
		float a, b;
		int bit, code;
	} fp[] = {
		{ "invalid", 0.0f, 0.0f, 0, FPE_FLTINV },
		{ "denormal", 1e-40f, 1.0f, 1, FPE_FLTUND },
		{ "by zero", 1.0f, 0.0f, 2, FPE_FLTDIV },
		{ "overflow", 1e38f, 1e-10f, 3, FPE_FLTOVF },
		{ "underflow", 1e-38f, 1e10f, 4, FPE_FLTUND },
		{ "inexact", 1.0f, 3.0f, 5, FPE_FLTRES },
	};
	const bool real = !emulated();
	char what[64];
	unsigned int i;

	expect("int3", do_int3, SIGTRAP, TRAP_BRKPT, PC(int3) + 1, 3);
	expect("ud2", do_ud2, SIGILL, ILL_PRVOPC, PC(ud2), 1);
	expect("hlt", do_hlt, SIGBUS, BUS_OBJERR, PC(hlt), 9);
	expect("a non-canonical load", do_far_load, SIGBUS, BUS_OBJERR,
	    PC(far_load), 9);
	if (!real)
		printf("traps: an emulated CPU: some checks left out\n");
	if (real)
		expect("a non-canonical stack load", do_far_stack, SIGBUS, BUS_ADRERR,
		    PC(far_stack), 27);
	expect("a division by zero", do_divide, SIGFPE, FPE_INTDIV, PC(divide),
	    18);
	if (real)
		expect("an alignment check", do_unaligned, SIGBUS, BUS_ADRALN,
		    PC(unaligned), 14);
	expect("a step of its own", do_step, SIGTRAP, TRAP_TRACE, PC(step), 10);
	expect("icebp", do_icebp, SIGTRAP, TRAP_TRACE, PC(icebp), 10);
	if (real)
		expect("an empty x87 stack", do_x87_stack, SIGFPE, FPE_FLTSUB,
		    ANY, 6);
	for (i = 0; real && i < nitems(fp); i++) {
		fa = fp[i].a;
		fb = fp[i].b;
		csr = 0x1f80 & ~(1u << (7 + fp[i].bit));
		snprintf(what, sizeof(what), "SSE %s", fp[i].what);
		expect(what, do_sse, SIGFPE, fp[i].code, ANY, 29);
		/* Single precision, for overflow and underflow in fstps. */
		cw = 0x007f & ~(1u << fp[i].bit);
		snprintf(what, sizeof(what), "x87 %s", fp[i].what);
		expect(what, do_x87, SIGFPE, fp[i].code, ANY, 6);
	}
}
#endif

#ifdef __aarch64__
#define	EC_UNKNOWN	0x00
#define	EC_SVC		0x15
#define	EC_MSR		0x18
#define	EC_PC_ALIGN	0x22
#define	EC_DATA_ABORT	0x24
#define	EC_SP_ALIGN	0x26
#define	EC_BRK		0x3c
#define	SPSR_IL		(1ul << 20)

FAULT(brk, "", "brk #1")
FAULT(svc, "", "svc #1")
FAULT(udf, "", ".inst 0")
/* Across 16 bytes: within them, FEAT_LSE2 allows it. */
FAULT(unaligned, "sub x9, sp, #55", "ldxr x10, [x9]", ::: "x9", "x10")
FAULT(sp, "mov x9, sp; sub x10, sp, #72; mov sp, x10",
    "ldr x10, [sp]; mov sp, x9", ::: "x9", "x10", "memory")
FAULT(daif, "", "msr daifset, #2")

static void __attribute__((noinline))
do_pc(void)
{
	((void (*)(void))(PC(brk) + 2))();
}

static void
make_illegal(int sig, siginfo_t *si, void *ucp)
{
	ucontext_t *uc = ucp;

	(void)sig;
	(void)si;
	uc->uc_mcontext.mc_gpregs.gp_spsr |= SPSR_IL;
}

/*
 * An illegal state stays in the flags the handler starts with, so that it
 * faults as well: the process dies of the signal, caught or not.
 */
static void
illegal_state(void)
{
	pid_t pid;
	int st = 0;

	pid = fork();
	if (pid == 0) {
		raise(SIGUSR1);
		_exit(0);
	}
	if (pid == -1 || waitpid(pid, &st, 0) != pid || !WIFSIGNALED(st) ||
	    WTERMSIG(st) != SIGBUS) {
		printf("traps: an illegal state: status %#x, want signal %d\n",
		    st, SIGBUS);
		failures++;
	}
}

/*
 * Cleaning the cache for a page that may only be read and is not there yet
 * is a read of it, though the syndrome says write (its CM bit says why).
 * QEMU's own emulation does not fault for it: this shows on a real CPU.
 */
static void
cache_clean(void)
{
	char *p;

	p = mmap(NULL, getpagesize(), PROT_READ, MAP_ANON | MAP_PRIVATE, -1, 0);
	got_sig = 0;
	if (p == MAP_FAILED)
		failures++;
	else if (sigsetjmp(jump, 1) == 0)
		__asm volatile("dc cvau, %0; dsb ish" :: "r" (p) : "memory");
	if (got_sig != 0) {
		printf("traps: cache clean of a read-only page: signal %d code %d\n",
		    got_sig, got_code);
		failures++;
	}
	munmap(p, getpagesize());
}

/*
 * The memory copy and set instructions come in threes, and the second and
 * third depend on the form the first left the registers in, which is the
 * CPU's choice. On a CPU of the other form they trap, and the kernel puts
 * the registers back and starts at the first again. Here a program says
 * itself which form they are in, as the first instruction would have left
 * them, so that one of the two is wrong on any CPU.
 *
 * FreeBSD 15.2 gets the copy backward in option B wrong, on a CPU that uses
 * option A (QEMU's does): handle_moe() adds the size to the source's end
 * where it has to be subtracted. That one only counts on AbyssBSD.
 */
static int
on_abyssbsd(void)
{
	char ident[64];
	size_t n = sizeof(ident);

	return (sysctlbyname("kern.ident", ident, &n, NULL, 0) == 0 &&
	    strcmp(ident, "ABYSSBSD") == 0);
}

#define	CARRY		0x20000000ul	/* option B */
#define	NEGATIVE	0x80000000ul	/* option B, backward */

static void
copies(void)
{
	static char from[5000], to[5000];
	static const struct {
		const char *what;
		int ends;		/* the addresses are the ends */
		int minus;		/* the size counts up */
		unsigned long flags;
	} forms[] = {
		{ "option B, forward", 0, 0, CARRY },
		{ "option B, backward", 1, 0, CARRY | NEGATIVE },
		{ "option A, forward", 1, 1, 0 },
		{ "option A, backward", 0, 0, 0 },
	};
	unsigned long hwcap2 = 0;
	register char *d __asm("x0");
	register const char *s __asm("x1");
	register size_t n __asm("x2");
	register unsigned long flags __asm("x3");
	unsigned int i, form;

	elf_aux_info(AT_HWCAP2, &hwcap2, sizeof(hwcap2));
	if ((hwcap2 & HWCAP2_MOPS) == 0)
		return;
	for (form = 0; form < nitems(forms); form++) {
		size_t past = forms[form].ends ? sizeof(to) : 0;

		for (i = 0; i < sizeof(from); i++)
			from[i] = (char)(i * 7 + form);
		memset(to, 0, sizeof(to));
		got_sig = 0;
		if (sigsetjmp(jump, 1) == 0) {
			d = to + past;
			s = from + past;
			n = forms[form].minus ? -sizeof(to) : sizeof(to);
			flags = forms[form].flags;
			__asm volatile(
			    "	msr	nzcv, x3\n"
			    "	b	1f\n"
			    "	.inst	0x1d010440\n"	/* cpyp [x0]!, [x1]!, x2! */
			    "1:	.inst	0x1d410440\n"	/* cpym */
			    "	.inst	0x1d810440\n"	/* cpye */
			    : "+r" (d), "+r" (s), "+r" (n), "+r" (flags) ::
			    "cc", "memory");
		}
		if ((got_sig != 0 || memcmp(from, to, sizeof(to)) != 0) &&
		    (form != 1 || on_abyssbsd())) {
			printf("traps: a copy in %s: signal %d code %d trap %d, %s\n",
			    forms[form].what, got_sig, got_code, got_trapno,
			    memcmp(from, to, sizeof(to)) == 0 ? "copied" :
			    "not copied");
			failures++;
		}
	}
	/* A set only goes forward. */
	for (form = 0; form < 2; form++) {
		memset(to, 0, sizeof(to));
		got_sig = 0;
		if (sigsetjmp(jump, 1) == 0) {
			d = form == 0 ? to : to + sizeof(to);
			s = (const char *)(uintptr_t)0x5a;
			n = form == 0 ? sizeof(to) : -sizeof(to);
			flags = form == 0 ? CARRY : 0;
			__asm volatile(
			    "	msr	nzcv, x3\n"
			    "	b	1f\n"
			    "	.inst	0x19c10440\n"	/* setp [x0]!, x2!, x1 */
			    "1:	.inst	0x19c14440\n"	/* setm */
			    "	.inst	0x19c18440\n"	/* sete */
			    : "+r" (d), "+r" (s), "+r" (n), "+r" (flags) ::
			    "cc", "memory");
		}
		for (i = 0; i < sizeof(to) && to[i] == 0x5a; i++)
			;
		if (got_sig != 0 || i != sizeof(to)) {
			printf("traps: a set in option %c: signal %d code %d trap %d, "
			    "%u bytes set\n", form == 0 ? 'B' : 'A', got_sig,
			    got_code, got_trapno, i);
			failures++;
		}
	}
}

static void
machine(void)
{
	struct sigaction sa;

	expect("brk", do_brk, SIGTRAP, TRAP_BRKPT, PC(brk), EC_BRK);
	expect("svc #1", do_svc, SIGILL, ILL_ILLOPN, PC(svc) + 4, EC_SVC);
	expect("udf", do_udf, SIGILL, ILL_ILLTRP, ANY, EC_UNKNOWN);
	expect("an unaligned ldxr", do_unaligned, SIGBUS, BUS_ADRALN,
	    PC(unaligned), EC_DATA_ABORT);
	expect("an unaligned pc", do_pc, SIGBUS, BUS_ADRALN, PC(brk) + 2,
	    EC_PC_ALIGN);
	/* QEMU's own emulation does not check the stack pointer. */
	if (sigsetjmp(jump, 1) == 0) {
		do_sp();
		printf("traps: an unaligned sp does not trap here\n");
	} else
		expect("an unaligned sp", do_sp, SIGBUS, BUS_ADRALN, ANY,
		    EC_SP_ALIGN);
	expect("msr daifset", do_daif, SIGILL, ILL_PRVOPC, PC(daif), EC_MSR);
	memset(&sa, 0, sizeof(sa));
	sa.sa_sigaction = make_illegal;
	sa.sa_flags = SA_SIGINFO;
	sigaction(SIGUSR1, &sa, NULL);
	illegal_state();
	cache_clean();
	copies();
}
#endif

#ifdef __riscv
/* The trap number is scause's; the address is the instruction's but for a page fault. */
#define	SCAUSE_ILLEGAL		2
#define	SCAUSE_BREAKPOINT	3
#define	SCAUSE_LOAD_MISALIGNED	4
#define	SCAUSE_STORE_MISALIGNED	6
#define	SCAUSE_LOAD_PAGE_FAULT	13
#define	SCAUSE_STORE_PAGE_FAULT	15
#define	FAR	0x1234567890abcde8ul	/* in no half, in any paging mode */

FAULT(ebreak, "", "ebreak")
FAULT(unimp, "", ".word 0")
FAULT(csr, "", "csrr t0, sstatus", ::: "t0")
FAULT(lr, "addi t0, sp, -63", "lr.d t1, (t0)", ::: "t0", "t1")
FAULT(amo, "addi t0, sp, -63", "amoadd.d t1, zero, (t0)", ::: "t0", "t1", "memory")
FAULT(far_load, "li t0, 0x1234567890abcde8", "ld t1, 0(t0)", ::: "t0", "t1")
FAULT(far_store, "li t0, 0x1234567890abcde8", "sd zero, 0(t0)", ::: "t0", "memory")

static void
machine(void)
{
	expect("ebreak", do_ebreak, SIGTRAP, TRAP_BRKPT, PC(ebreak),
	    SCAUSE_BREAKPOINT);
	expect("an illegal instruction", do_unimp, SIGILL, ILL_ILLTRP,
	    PC(unimp), SCAUSE_ILLEGAL);
	expect("a supervisor register", do_csr, SIGILL, ILL_ILLTRP, PC(csr),
	    SCAUSE_ILLEGAL);
	expect("an unaligned lr", do_lr, SIGBUS, BUS_ADRALN, PC(lr),
	    SCAUSE_LOAD_MISALIGNED);
	expect("an unaligned amoadd", do_amo, SIGBUS, BUS_ADRALN, PC(amo),
	    SCAUSE_STORE_MISALIGNED);
	expect("a load from no address", do_far_load, SIGSEGV, SEGV_MAPERR, FAR,
	    SCAUSE_LOAD_PAGE_FAULT);
	expect("a store to no address", do_far_store, SIGSEGV, SEGV_MAPERR, FAR,
	    SCAUSE_STORE_PAGE_FAULT);
}
#endif

int
main(void)
{
	static const int sigs[] = { SIGILL, SIGTRAP, SIGFPE, SIGBUS, SIGSEGV };
	struct sigaction sa;
	cpuset_t one;
	unsigned int i;
	int before, cpu;

	memset(&sa, 0, sizeof(sa));
	sa.sa_sigaction = on_fault;
	sa.sa_flags = SA_SIGINFO;
	for (i = 0; i < nitems(sigs); i++)
		sigaction(sigs[i], &sa, NULL);
	/* On every CPU: each has its own control registers. */
	/* AbyssBSD's boot test starts this bound to one CPU: ask for each. */
	for (cpu = 0; cpu < sysconf(_SC_NPROCESSORS_ONLN); cpu++) {
		CPU_ZERO(&one);
		CPU_SET(cpu, &one);
		if (cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_TID, -1,
		    sizeof(one), &one) != 0) {
			perror("traps: cpuset_setaffinity");
			failures++;
			continue;
		}
		before = failures;
		machine();
		if (failures != before)
			printf("traps: the above on CPU %d\n", cpu);
	}
	printf("traps: %s\n", failures == 0 ? "ok" : "FAILED");
	return (failures != 0);
}
