/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * The porting layer's test (docs/storage/zfs.md §4), in C against the headers OpenZFS is
 * compiled with: ktest_spl.ko's load runs spltest_run, which returns 0 or the line that
 * failed, and its unload runs spltest_unload.
 */
#include <sys/zfs_context.h>
#include <sys/rmlock.h>
#include <sys/sbuf.h>

/* The sizes the porting layer's own assertions assume (its lock.rs and queue.rs). */
_Static_assert(sizeof (kmutex_t) == 64, "kmutex_t");
_Static_assert(sizeof (krwlock_t) == 96, "krwlock_t");
_Static_assert(sizeof (kcondvar_t) == 48, "kcondvar_t");
_Static_assert(sizeof (struct rmslock) == 96, "rmslock");
_Static_assert(sizeof (taskq_ent_t) == 64, "taskq_ent_t");

#define	CHECK(c) do {							\
	if (!(c))							\
		return (__LINE__);					\
} while (0)

#define	THREADS	8
#define	ROUNDS	2000

static kmutex_t lock;
static kcondvar_t cv;
static krwlock_t rw;
static int counter, done, inside, release, order[8], ordered;

/* What the threads of a part do before the part returns. */
static void
finished(void)
{
	mutex_enter(&lock);
	done++;
	cv_broadcast(&cv);
	mutex_exit(&lock);
}

static void
wait_for(int *what, int n)
{
	mutex_enter(&lock);
	while (*what < n)
		cv_wait(&cv, &lock);
	mutex_exit(&lock);
}

static void
adds(void *arg __unused)
{
	int i, was;

	for (i = 0; i < ROUNDS; i++) {
		mutex_enter(&lock);
		was = counter;
		if (i % 97 == 0)
			kpreempt(KPREEMPT_SYNC);
		counter = was + 1;
		mutex_exit(&lock);
	}
	finished();
	thread_exit();
}

static volatile int tried, tried_done;

/* Says so without the lock, which its starter keeps for as long as it tries. */
static void
tries(void *arg __unused)
{
	if ((tried = mutex_tryenter(&lock)))
		mutex_exit(&lock);
	tried_done = 1;
	thread_exit();
}

static int
mutexes(void)
{
	int i;

	counter = done = 0;
	tried_done = 0;
	mutex_enter(&lock);
	CHECK(mutex_owned(&lock));
	CHECK(mutex_owner(&lock) == curthread);
	(void) thread_create(NULL, 0, tries, NULL, 0, &p0, TS_RUN, minclsyspri);
	while (!tried_done)
		delay(1);
	CHECK(!tried);
	mutex_exit(&lock);
	CHECK(!mutex_owned(&lock));
	CHECK(mutex_owner(&lock) == NULL);
	CHECK(mutex_tryenter(&lock));
	mutex_exit(&lock);

	done = 0;
	for (i = 0; i < THREADS; i++)
		(void) thread_create(NULL, 0, adds, NULL, 0, &p0, TS_RUN,
		    minclsyspri);
	wait_for(&done, THREADS);
	CHECK(counter == THREADS * ROUNDS);
	return (0);
}

/* Holds a read lock until told, so that two readers can be seen inside at once. */
static void
reads(void *arg __unused)
{
	rw_enter(&rw, RW_READER);
	mutex_enter(&lock);
	inside++;
	cv_broadcast(&cv);
	while (!release)
		cv_wait(&cv, &lock);
	mutex_exit(&lock);
	rw_exit(&rw);
	finished();
	thread_exit();
}

static int written;

static void
writes(void *arg __unused)
{
	rw_enter(&rw, RW_WRITER);
	written = 1;
	rw_exit(&rw);
	finished();
	thread_exit();
}

static int
rwlocks(void)
{
	struct rmslock rms;

	done = inside = release = written = 0;
	(void) thread_create(NULL, 0, reads, NULL, 0, &p0, TS_RUN, minclsyspri);
	(void) thread_create(NULL, 0, reads, NULL, 0, &p0, TS_RUN, minclsyspri);
	wait_for(&inside, 2);
	CHECK(RW_READ_HELD(&rw));
	CHECK(!RW_WRITE_HELD(&rw));
	CHECK(rw_owner(&rw) == NULL);
	CHECK(!rw_tryenter(&rw, RW_WRITER));
	(void) thread_create(NULL, 0, writes, NULL, 0, &p0, TS_RUN, minclsyspri);
	delay(20);
	CHECK(!written);
	mutex_enter(&lock);
	release = 1;
	cv_broadcast(&cv);
	mutex_exit(&lock);
	wait_for(&done, 3);
	CHECK(written);
	CHECK(!RW_LOCK_HELD(&rw));

	rw_enter(&rw, RW_WRITER);
	CHECK(RW_WRITE_HELD(&rw));
	CHECK(rw_owner(&rw) == curthread);
	CHECK(!rw_tryupgrade(&rw));
	rw_downgrade(&rw);
	CHECK(!RW_WRITE_HELD(&rw));
	CHECK(RW_READ_HELD(&rw));
	CHECK(!rw_tryenter(&rw, RW_WRITER));
	done = inside = 0;
	release = 1;
	(void) thread_create(NULL, 0, reads, NULL, 0, &p0, TS_RUN, minclsyspri);
	wait_for(&done, 1);
	CHECK(inside == 1);
	rw_exit(&rw);
	CHECK(rw_tryenter(&rw, RW_WRITER));
	rw_exit(&rw);

	rms_init(&rms, "spltest");
	rms_rlock(&rms);
	CHECK(rms_rowned(&rms) && !rms_wowned(&rms) && rms_owned_any(&rms));
	rms_runlock(&rms);
	CHECK(rms_try_rlock(&rms));
	rms_unlock(&rms);
	rms_wlock(&rms);
	CHECK(rms_wowned(&rms) && !rms_try_rlock(&rms));
	rms_wunlock(&rms);
	CHECK(!rms_owned_any(&rms));
	rms_destroy(&rms);
	return (0);
}

static int woken;

static void
sleeps(void *arg __unused)
{
	mutex_enter(&lock);
	inside++;
	cv_broadcast(&cv);
	while (!release)
		cv_wait(&cv, &lock);
	woken++;
	mutex_exit(&lock);
	finished();
	thread_exit();
}

static int
condvars(void)
{
	kcondvar_t quiet;
	hrtime_t before;
	clock_t start;
	int i;

	cv_init(&quiet, NULL, CV_DEFAULT, NULL);
	mutex_enter(&lock);
	start = ddi_get_lbolt();
	CHECK(cv_timedwait(&quiet, &lock, start + 30) == -1);
	CHECK(ddi_get_lbolt() - start >= 30);
	CHECK(mutex_owned(&lock));
	CHECK(cv_timedwait(&quiet, &lock, start) == -1);
	before = gethrtime();
	CHECK(cv_timedwait_hires(&quiet, &lock, MSEC2NSEC(20), 0, 0) == -1);
	CHECK(gethrtime() - before >= MSEC2NSEC(20));
	before = gethrtime();
	CHECK(cv_timedwait_hires(&quiet, &lock, before + MSEC2NSEC(20), 0,
	    CALLOUT_FLAG_ABSOLUTE) == -1);
	CHECK(gethrtime() - before >= MSEC2NSEC(20));
	mutex_exit(&lock);
	cv_destroy(&quiet);

	done = inside = release = woken = 0;
	for (i = 0; i < 4; i++)
		(void) thread_create(NULL, 0, sleeps, NULL, 0, &p0, TS_RUN,
		    minclsyspri);
	wait_for(&inside, 4);
	mutex_enter(&lock);
	release = 1;
	cv_broadcast(&cv);
	mutex_exit(&lock);
	wait_for(&done, 4);
	CHECK(woken == 4);
	return (0);
}

static void
counts(void *arg)
{
	mutex_enter(&lock);
	counter += (int)(uintptr_t)arg;
	mutex_exit(&lock);
}

static void
records(void *arg)
{
	mutex_enter(&lock);
	order[ordered++] = (int)(uintptr_t)arg;
	mutex_exit(&lock);
}

/* Keeps a queue's one thread until released, so that what follows queues up. */
static void
holds(void *arg __unused)
{
	mutex_enter(&lock);
	inside++;
	cv_broadcast(&cv);
	while (!release)
		cv_wait(&cv, &lock);
	mutex_exit(&lock);
}

static void
let_go(void)
{
	mutex_enter(&lock);
	release = 1;
	cv_broadcast(&cv);
	mutex_exit(&lock);
}

static taskq_t *own;
static taskq_ent_t again;
static int belongs;

static void
requeues(void *arg)
{
	int n = (int)(uintptr_t)arg;

	belongs = taskq_member(own, curthread) && taskq_of_curthread() == own;
	counter++;
	if (n > 1)
		taskq_dispatch_ent(own, requeues, (void *)(uintptr_t)(n - 1), 0,
		    &again);
}

static void
releases(void *arg __unused)
{
	let_go();
}

static int
taskqs(void)
{
	kthread_t **threads;
	taskqid_t a, b;
	taskq_t *tq;
	clock_t start;
	int i;

	tq = taskq_create("spltest", 4, maxclsyspri, 4, INT_MAX, TASKQ_PREPOPULATE);
	counter = 0;
	for (i = 0; i < 1000; i++)
		CHECK(taskq_dispatch(tq, counts, (void *)1, TQ_SLEEP) !=
		    TASKQID_INVALID);
	taskq_wait(tq);
	CHECK(counter == 1000);
	CHECK(!taskq_member(tq, curthread));
	CHECK(taskq_of_curthread() == NULL);
	taskq_destroy(tq);

	/* One thread: first in, first out, but for what is put in front. */
	tq = taskq_create("spltest1", 1, maxclsyspri, 1, INT_MAX, 0);
	inside = release = ordered = 0;
	a = taskq_dispatch(tq, holds, NULL, TQ_SLEEP);
	wait_for(&inside, 1);
	(void) taskq_dispatch(tq, records, (void *)1, TQ_SLEEP);
	b = taskq_dispatch(tq, records, (void *)2, TQ_SLEEP);
	(void) taskq_dispatch(tq, records, (void *)3, TQ_FRONT);
	CHECK(taskq_cancel_id(tq, b, B_FALSE) == 0);
	CHECK(taskq_cancel_id(tq, b, B_FALSE) == ENOENT);
	CHECK(taskq_cancel_id(tq, a, B_FALSE) == EBUSY);
	let_go();
	taskq_wait_id(tq, a);
	taskq_wait(tq);
	CHECK(ordered == 2 && order[0] == 3 && order[1] == 1);

	/* A delayed task runs when due, and taskq_wait does not wait for it. */
	counter = 0;
	start = ddi_get_lbolt();
	a = taskq_dispatch_delay(tq, counts, (void *)1, TQ_SLEEP, start + 60);
	b = taskq_dispatch_delay(tq, counts, (void *)100, TQ_SLEEP, start + 60000);
	taskq_wait(tq);
	CHECK(counter == 0);
	mutex_enter(&lock);
	while (counter == 0)
		(void) cv_timedwait(&cv, &lock, ddi_get_lbolt() + 1);
	mutex_exit(&lock);
	CHECK(counter == 1 && ddi_get_lbolt() - start >= 60);
	/* Waiting for one not yet due takes it off, as FreeBSD's drain does. */
	taskq_wait_id(tq, b);
	CHECK(counter == 1 && ddi_get_lbolt() - start < 60000);
	CHECK(taskq_cancel_id(tq, b, B_TRUE) == ENOENT);

	/* One that is due, behind a busy thread, is waited for. */
	counter = 0;
	inside = release = 0;
	(void) taskq_dispatch(tq, holds, NULL, TQ_SLEEP);
	wait_for(&inside, 1);
	start = ddi_get_lbolt();
	a = taskq_dispatch_delay(tq, counts, (void *)1, TQ_SLEEP, start + 1);
	mutex_enter(&lock);
	while (ddi_get_lbolt() - start < 5)
		(void) cv_timedwait(&cv, &lock, start + 5);
	mutex_exit(&lock);
	(void) taskq_dispatch_delay(system_taskq, releases, NULL, TQ_SLEEP,
	    ddi_get_lbolt() + 20);
	taskq_wait_id(tq, a);
	CHECK(release && counter == 1);

	/* A task of the caller's, which queues itself again. */
	own = tq;
	counter = 0;
	taskq_init_ent(&again);
	CHECK(taskq_empty_ent(&again));
	taskq_dispatch_ent(tq, requeues, (void *)5, 0, &again);
	taskq_wait(tq);
	CHECK(counter == 5 && belongs && taskq_empty_ent(&again));
	a = taskq_dispatch(tq, counts, (void *)1, TQ_NOSLEEP);
	CHECK(a != TASKQID_INVALID);
	taskq_wait_outstanding(tq, a);
	CHECK(counter == 6);

	/* Cancelling a running task waits for it, if asked to. */
	inside = release = 0;
	a = taskq_dispatch(tq, holds, NULL, TQ_SLEEP);
	wait_for(&inside, 1);
	(void) taskq_dispatch_delay(system_taskq, releases, NULL, TQ_SLEEP,
	    ddi_get_lbolt() + 20);
	CHECK(taskq_cancel_id(tq, a, B_TRUE) == ENOENT);
	CHECK(release);

	/* Destroying runs what is queued and forgets what is not due. */
	counter = 0;
	inside = release = 0;
	(void) taskq_dispatch(tq, holds, NULL, TQ_SLEEP);
	wait_for(&inside, 1);
	(void) taskq_dispatch(tq, counts, (void *)1, TQ_SLEEP);
	(void) taskq_dispatch_delay(tq, counts, (void *)100, TQ_SLEEP,
	    ddi_get_lbolt() + 60000);
	let_go();
	taskq_destroy(tq);
	CHECK(counter == 1);

	tq = taskq_create_synced("spltest_synced", 3, maxclsyspri, 3, INT_MAX, 0,
	    &threads);
	for (i = 0; i < 3; i++)
		CHECK(taskq_member(tq, threads[i]));
	kmem_free(threads, 3 * sizeof (kthread_t *));
	taskq_destroy(tq);

	counter = 0;
	CHECK(taskq_dispatch(system_taskq, counts, (void *)7, TQ_SLEEP) != 0);
	taskq_wait(system_taskq);
	CHECK(counter == 7);
	return (0);
}

static uint_t key;
static int destroyed;

static void
destroys(void *value)
{
	destroyed += (int)(uintptr_t)value;
}

static void
keeps(void *arg)
{
	(void) tsd_set(key, arg);
	if (tsd_get(key) == arg)
		finished();
	thread_exit();
}

static int
thread_data(void)
{
	int i;

	destroyed = done = 0;
	tsd_create(&key, destroys);
	CHECK(key != 0);
	CHECK(tsd_get(key) == NULL);
	(void) thread_create(NULL, 0, keeps, (void *)5, 0, &p0, TS_RUN,
	    minclsyspri);
	wait_for(&done, 1);
	for (i = 0; i < 100 && destroyed == 0; i++)
		delay(10);
	CHECK(destroyed == 5);
	CHECK(tsd_get(key) == NULL);

	CHECK(tsd_set(key, (void *)2) == 0);
	CHECK(tsd_get(key) == (void *)2);
	tsd_destroy(&key);
	CHECK(key == 0 && destroyed == 7);
	return (0);
}

static int constructed, destructed;

static int
constructs(void *object, void *private, int flags __unused)
{
	*(uint64_t *)object = (uintptr_t)private;
	constructed++;
	return (0);
}

static void
destructs(void *object __unused, void *private __unused)
{
	destructed++;
}

static int
memory(void)
{
	kmem_cache_t *cache;
	uint64_t *object;
	char *p, *s, buf[32];
	list_t list;
	struct item {
		int value;
		list_node_t node;
	} items[3], *it;
	int i;

	p = kmem_alloc(100, KM_SLEEP);
	memset(p, 0xa5, 100);
	kmem_free(p, 100);
	p = kmem_zalloc(100, KM_SLEEP);
	for (i = 0; i < 100; i++)
		CHECK(p[i] == 0);
	kmem_free(p, 100);
	p = kmem_alloc(3 * PAGESIZE, KM_NOSLEEP);
	CHECK(p != NULL && IS_P2ALIGNED(p, PAGESIZE));
	kmem_free(p, 3 * PAGESIZE);

	cache = kmem_cache_create("spltest", 64, 64, constructs, destructs, NULL,
	    (void *)(uintptr_t)42, NULL, 0);
	object = kmem_cache_alloc(cache, KM_SLEEP);
	CHECK(constructed == 1 && *object == 42);
	CHECK(IS_P2ALIGNED(object, 64));
	kmem_cache_free(cache, object);
	CHECK(destructed == 1);
	kmem_cache_destroy(cache);

	s = kmem_asprintf("%s/%llu %#x", "pool", (u_longlong_t)12, 255);
	CHECK(strcmp(s, "pool/12 0xff") == 0);
	kmem_strfree(s);
	s = kmem_strdup("name");
	CHECK(strcmp(s, "name") == 0);
	kmem_strfree(s);
	CHECK(snprintf(buf, 8, "%d:%s", 12345, "abcdef") == 12);
	CHECK(strcmp(buf, "12345:a") == 0);
	CHECK(kmem_scnprintf(buf, 4, "%s", "abcdef") == 3);

	{
		struct sbuf *sb = sbuf_new_auto();

		CHECK(sb != NULL);
		for (i = 0; i < 100; i++)
			(void) sbuf_printf(sb, "%03d,", i);
		CHECK(sbuf_finish(sb) == 0);
		CHECK(sbuf_len(sb) == 400);
		CHECK(strncmp(sbuf_data(sb) + 396, "099,", 4) == 0);
		sbuf_delete(sb);
	}
	CHECK(zfs_physmem() >= zfs_freemem() && zfs_freemem() > 0);

	list_create(&list, sizeof (struct item), offsetof(struct item, node));
	for (i = 0; i < 3; i++) {
		items[i].value = i;
		list_link_init(&items[i].node);
		list_insert_tail(&list, &items[i]);
	}
	list_remove(&list, &items[1]);
	it = list_head(&list);
	CHECK(it->value == 0);
	it = list_next(&list, it);
	CHECK(it->value == 2 && list_next(&list, it) == NULL);
	while (list_remove_head(&list) != NULL)
		;
	list_destroy(&list);
	return (0);
}

static int
clocks(void)
{
	timestruc_t now;
	hrtime_t before = gethrtime();
	clock_t ticks = ddi_get_lbolt();

	delay(20);
	CHECK(gethrtime() - before >= MSEC2NSEC(20));
	CHECK(ddi_get_lbolt() - ticks >= 20);
	gethrestime(&now);
	CHECK(now.tv_sec > 1700000000 && now.tv_nsec < NANOSEC);
	CHECK(gethrestime_sec() >= now.tv_sec);
	CHECK(CPU_SEQID < (uint_t)boot_ncpus);
	CHECK(random_in_range(10) < 10);
	return (0);
}

/* A thread that waits for the unload, which it ends by. */
static int leaving, left;
static kcondvar_t leave_cv;

static void
stays(void *arg __unused)
{
	mutex_enter(&lock);
	while (!leaving)
		cv_wait(&leave_cv, &lock);
	left = 1;
	cv_broadcast(&leave_cv);
	mutex_exit(&lock);
	thread_exit();
}

/* A value the loading thread still keeps at the unload. */
static uint_t loader_key;
static int loader_left;

static void
loader_leaves(void *value __unused)
{
	loader_left = 1;
}

int
spltest_run(void)
{
	static int (*const parts[])(void) = {
		mutexes, rwlocks, condvars, taskqs, thread_data, memory, clocks,
	};
	int i, line;

	mutex_init(&lock, NULL, MUTEX_DEFAULT, NULL);
	cv_init(&cv, NULL, CV_DEFAULT, NULL);
	cv_init(&leave_cv, NULL, CV_DEFAULT, NULL);
	rw_init(&rw, NULL, RW_DEFAULT, NULL);
	for (i = 0; i < ARRAY_SIZE(parts); i++) {
		if ((line = parts[i]()) != 0)
			return (line);
	}
	(void) thread_create(NULL, 0, stays, NULL, 0, &p0, TS_RUN, minclsyspri);
	tsd_create(&loader_key, loader_leaves);
	(void) tsd_set(loader_key, (void *)1);
	return (0);
}

/* 0, or the line that failed. */
int
spltest_unload(void)
{
	mutex_enter(&lock);
	leaving = 1;
	cv_broadcast(&leave_cv);
	while (!left)
		cv_wait(&leave_cv, &lock);
	mutex_exit(&lock);
	/* Destroying a key destroys what the loading thread still keeps under it. */
	tsd_destroy(&loader_key);
	CHECK(loader_left);
	mutex_destroy(&lock);
	cv_destroy(&cv);
	cv_destroy(&leave_cv);
	rw_destroy(&rw);
	return (0);
}
