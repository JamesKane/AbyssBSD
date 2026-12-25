/* SPDX-License-Identifier: CDDL-1.0 */
/*
 * Volumes as providers (docs/storage/zfs.md §10).
 *
 * The portable zvol.c keeps the volumes' names, locks and lifetimes; this file is the
 * platform half, as FreeBSD's module/os/freebsd/zfs/zvol_os.c is, with the provider made by
 * the Rust side (modules/zfs/src/os/zvol.rs) over `sys/storage` instead of GEOM and devfs
 * calls. A volume's objset is owned while something holds its disk: the Rust side tells this
 * file when the first hold is taken (an open, which may fail) and the last is given up
 * (zvol_abyss_reconcile), where FreeBSD's zvol_geom_open and zvol_geom_close are told by GEOM's
 * access counts.
 *
 * Behavior reference: OpenZFS module/os/freebsd/zfs/zvol_os.c (zvol_geom_open, zvol_geom_close,
 * zvol_strategy_impl, zvol_os_create_minor, zvol_os_remove_minor, zvol_os_rename_minor,
 * zvol_os_update_volsize), whose copyright and licence this file's functions carry.
 */
#include <sys/zfs_context.h>
#include <sys/dmu_objset.h>
#include <sys/dsl_prop.h>
#include <sys/dsl_dataset.h>
#include <sys/spa.h>
#include <sys/zap.h>
#include <sys/zil.h>
#include <sys/zil_impl.h>
#include <sys/zfs_rlock.h>
#include <sys/dataset_kstats.h>
#include <sys/zvol.h>
#include <sys/zvol_impl.h>
#include <sys/fs/zfs.h>

/* The most one pass through the DMU carries, as zvol_os.c's zvol_maxphys. */
#define	ZVOL_MAXPHYS	(128 * 1024)

/* Request commands, those of zvol.rs. */
#define	ZV_READ		0
#define	ZV_WRITE	1
#define	ZV_FLUSH	2
#define	ZV_DELETE	3

/* The platform state of a volume. */
struct zvol_state_os {
	/* The Rust side's provider (zvol.rs), or NULL for volmode=none. */
	void *zso_provider;
	/* Reconciles of holds and requests under way: the provider goes when it is zero. */
	volatile uint32_t zso_busy;
	/* Requests being served, and whether one opened the volume for want of a hold. */
	volatile uint32_t zso_inuse;
	volatile uint32_t zso_implicit;
	boolean_t zso_dying;
};

/* The Rust side. */
extern void *abyss_zvol_provider_new(const char *name, zvol_state_t *zv, uint64_t volsize,
    uint64_t volblocksize, int readonly, int taste);
extern void abyss_zvol_provider_withdraw(void *provider);
extern void abyss_zvol_provider_remove(void *provider);
extern int abyss_zvol_provider_rename(void *provider, const char *name);
extern void abyss_zvol_provider_resize(void *provider, uint64_t volsize);
extern int abyss_zvol_provider_held(void *provider);
extern void abyss_zvol_provider_taste(void *provider);
extern void abyss_zvol_request_done(void *request, int error);
extern uint8_t *abyss_zvol_request_data(void *request);

static uint32_t zvol_minors;
static boolean_t zpool_on_zvol = B_FALSE;

static void zvol_ensure_zilog(zvol_state_t *zv);

/*
 * Whether anything holds the volume's provider, as the Rust side reads it (`held`), and the
 * objset owned for as long as it is: zvol_geom_open's first open and zvol_geom_close's last
 * close. Called by a holder, which a failed first open refuses, and by a worker for the last
 * hold given up. A call arrives at any time after the change: it settles the state to what
 * `held` says.
 */
int
zvol_abyss_reconcile(zvol_state_t *zv, int held)
{
	int err = 0;

	for (;;) {
		mutex_enter(&zv->zv_state_lock);
		if (held == (zv->zv_open_count != 0)) {
			mutex_exit(&zv->zv_state_lock);
			return (0);
		}
		if (!held && zv->zv_zso != NULL && zv->zv_zso->zso_inuse != 0) {
			/* A request is under way: the last of them settles the close. */
			zv->zv_zso->zso_implicit = 1;
			mutex_exit(&zv->zv_state_lock);
			return (0);
		}
		if (held && ((zv->zv_flags & ZVOL_REMOVING) ||
		    zv->zv_zso == NULL || zv->zv_zso->zso_dying)) {
			mutex_exit(&zv->zv_state_lock);
			return (SET_ERROR(ENXIO));
		}
		/* zv_suspend_lock comes before zv_state_lock. */
		if (!rw_tryenter(&zv->zv_suspend_lock, RW_READER)) {
			mutex_exit(&zv->zv_state_lock);
			rw_enter(&zv->zv_suspend_lock, RW_READER);
			rw_exit(&zv->zv_suspend_lock);
			continue;
		}
		if (held) {
			boolean_t drop_namespace = B_FALSE;

			/*
			 * spa_namespace_lock comes before the others for a volume of one
			 * pool opened as a vdev of another.
			 */
			if (!spa_namespace_held()) {
				if (!spa_namespace_tryenter(FTAG)) {
					mutex_exit(&zv->zv_state_lock);
					rw_exit(&zv->zv_suspend_lock);
					delay(1);
					continue;
				}
				drop_namespace = B_TRUE;
			}
			err = zvol_first_open(zv,
			    (zv->zv_flags & ZVOL_RDONLY) ? B_TRUE : B_FALSE);
			if (drop_namespace)
				spa_namespace_exit(FTAG);
			if (err == 0)
				zv->zv_open_count = 1;
		} else {
			zv->zv_flags &= ~ZVOL_EXCL;
			zv->zv_open_count = 0;
			zvol_last_close(zv);
		}
		mutex_exit(&zv->zv_state_lock);
		rw_exit(&zv->zv_suspend_lock);
		return (err);
	}
}

/* The last close, where the one who gave up the hold may not sleep: a worker settles it. */
static void
zvol_abyss_close_task(void *arg)
{
	zvol_state_t *zv = arg;
	struct zvol_state_os *zso = zv->zv_zso;
	void *provider = zso != NULL ? zso->zso_provider : NULL;

	if (provider != NULL)
		(void) zvol_abyss_reconcile(zv, abyss_zvol_provider_held(provider));
	atomic_dec_32(&zso->zso_busy);
}

/* The partition table of a provider, looked for where its volume can be read. */
static void
zvol_abyss_taste_task(void *arg)
{
	zvol_state_t *zv = arg;
	struct zvol_state_os *zso = zv->zv_zso;

	if (zso->zso_provider != NULL)
		abyss_zvol_provider_taste(zso->zso_provider);
	atomic_dec_32(&zso->zso_busy);
}

static void
zvol_abyss_taste_later(zvol_state_t *zv)
{
	struct zvol_state_os *zso = zv->zv_zso;

	atomic_inc_32(&zso->zso_busy);
	if (taskq_dispatch(system_taskq, zvol_abyss_taste_task, zv, TQ_SLEEP) ==
	    TASKQID_INVALID)
		atomic_dec_32(&zso->zso_busy);
}

void
zvol_abyss_closed(zvol_state_t *zv)
{
	struct zvol_state_os *zso = zv->zv_zso;

	if (zso == NULL)
		return;
	atomic_inc_32(&zso->zso_busy);
	/* The last hold may be let go where nothing may sleep. */
	if (taskq_dispatch(system_taskq, zvol_abyss_close_task, zv, TQ_NOSLEEP) ==
	    TASKQID_INVALID)
		atomic_dec_32(&zso->zso_busy);
}

/* One request, as zvol_strategy_impl does it. */
static void
zvol_abyss_strategy_impl(zvol_state_t *zv, void *request, int cmd, uint64_t off,
    uint64_t length)
{
	uint64_t volsize;
	size_t resid;
	uint8_t *addr = NULL;
	objset_t *os;
	zfs_locked_range_t *lr;
	int error = 0;
	boolean_t doread = B_FALSE;
	boolean_t commit;
	boolean_t opened;
	struct zvol_state_os *zso = zv->zv_zso;

	/*
	 * Requests of the kernel's own, made with no hold (a partition table read or written), find
	 * the volume closed: it is opened for them, and closed again after, unless something holds
	 * it by then.
	 */
	atomic_inc_32(&zso->zso_inuse);
	mutex_enter(&zv->zv_state_lock);
	opened = zv->zv_open_count != 0;
	mutex_exit(&zv->zv_state_lock);
	if (!opened) {
		error = zvol_abyss_reconcile(zv, 1);
		if (error != 0) {
			atomic_dec_32(&zso->zso_inuse);
			abyss_zvol_request_done(request, error);
			return;
		}
		zso->zso_implicit = 1;
	}

	rw_enter(&zv->zv_suspend_lock, RW_READER);

	if (zv->zv_flags & ZVOL_REMOVING) {
		error = SET_ERROR(ENXIO);
		goto resume;
	}

	switch (cmd) {
	case ZV_READ:
		doread = B_TRUE;
		break;
	case ZV_WRITE:
	case ZV_FLUSH:
	case ZV_DELETE:
		if (zv->zv_flags & ZVOL_RDONLY) {
			error = SET_ERROR(EROFS);
			goto resume;
		}
		zvol_ensure_zilog(zv);
		if (cmd == ZV_FLUSH)
			goto commit;
		break;
	default:
		error = SET_ERROR(EOPNOTSUPP);
		goto resume;
	}

	volsize = zv->zv_volsize;
	os = zv->zv_objset;
	if (cmd != ZV_DELETE)
		addr = abyss_zvol_request_data(request);
	resid = length;

	if (resid > 0 && off >= volsize) {
		error = SET_ERROR(EIO);
		goto resume;
	}

	commit = !doread && zv->zv_objset->os_sync == ZFS_SYNC_ALWAYS;

	/* No buffer changes while a dmu_sync() works out its checksum. */
	lr = zfs_rangelock_enter(&zv->zv_rangelock, off, resid,
	    doread ? RL_READER : RL_WRITER);

	if (cmd == ZV_DELETE) {
		dmu_tx_t *tx = dmu_tx_create(zv->zv_objset);

		error = dmu_tx_assign(tx, DMU_TX_WAIT);
		if (error != 0) {
			dmu_tx_abort(tx);
		} else {
			zvol_log_truncate(zv, tx, off, resid);
			dmu_tx_commit(tx);
			error = dmu_free_long_range(zv->zv_objset, ZVOL_OBJ, off, resid);
			resid = 0;
		}
		goto unlock;
	}
	while (resid != 0 && off < volsize) {
		size_t size = MIN(resid, ZVOL_MAXPHYS);

		if (doread) {
			error = dmu_read_by_dnode(zv->zv_dn, off, size, addr,
			    DMU_READ_PREFETCH);
		} else {
			dmu_tx_t *tx = dmu_tx_create(os);

			dmu_tx_hold_write_by_dnode(tx, zv->zv_dn, off, size);
			error = dmu_tx_assign(tx, DMU_TX_WAIT);
			if (error) {
				dmu_tx_abort(tx);
			} else {
				dmu_write_by_dnode(zv->zv_dn, off, size, addr, tx,
				    DMU_READ_PREFETCH);
				zvol_log_write(zv, tx, off, size, commit);
				dmu_tx_commit(tx);
			}
		}
		if (error) {
			/* A checksum error is an input or output error. */
			if (error == ECKSUM)
				error = SET_ERROR(EIO);
			break;
		}
		off += size;
		addr += size;
		resid -= size;
	}
unlock:
	zfs_rangelock_exit(lr);

	if (resid != 0 && error == 0 && off > volsize)
		error = SET_ERROR(EINVAL);

	if (error == 0) {
		if (cmd == ZV_READ)
			dataset_kstats_update_read_kstats(&zv->zv_kstat, length - resid);
		else if (cmd == ZV_WRITE)
			dataset_kstats_update_write_kstats(&zv->zv_kstat, length - resid);
	}

	if (error == 0 && commit) {
commit:
		error = zil_commit(zv->zv_zilog, ZVOL_OBJ);
	}
resume:
	rw_exit(&zv->zv_suspend_lock);
	if (atomic_dec_32_nv(&zso->zso_inuse) == 0 && zso->zso_implicit != 0) {
		zso->zso_implicit = 0;
		zvol_abyss_closed(zv);
	}
	abyss_zvol_request_done(request, error);
}

struct zvol_abyss_task {
	zvol_state_t *zv;
	void *request;
	int cmd;
	uint64_t off;
	uint64_t length;
};

static void
zvol_abyss_strategy_task(void *arg)
{
	struct zvol_abyss_task *t = arg;
	struct zvol_abyss_task task = *t;
	struct zvol_state_os *zso = task.zv->zv_zso;

	kmem_free(t, sizeof (*t));
	zvol_abyss_strategy_impl(task.zv, task.request, task.cmd, task.off, task.length);
	atomic_dec_32(&zso->zso_busy);
}

/*
 * A request of the provider (zvol_geom_bio_strategy): done by one of the volumes' own taskqs,
 * as the portable code sets them up, or in the caller's thread with zvol_request_sync.
 */
void
zvol_abyss_request(zvol_state_t *zv, void *request, int cmd, uint64_t off, uint64_t length)
{
	zv_taskq_t *ztqs = &zvol_taskqs;
	struct zvol_state_os *zso = zv->zv_zso;
	struct zvol_abyss_task *t;
	uint_t idx;

	atomic_inc_32(&zso->zso_busy);
	if (zvol_request_sync) {
		zvol_abyss_strategy_impl(zv, request, cmd, off, length);
		atomic_dec_32(&zso->zso_busy);
		return;
	}
	t = kmem_alloc(sizeof (*t), KM_SLEEP);
	t->zv = zv;
	t->request = request;
	t->cmd = cmd;
	t->off = off;
	t->length = length;
	idx = (uint_t)((((uintptr_t)zv >> 6) + (off >> ZVOL_TASKQ_OFFSET_SHIFT)) %
	    ztqs->tqs_cnt);
	if (taskq_dispatch(ztqs->tqs_taskq[idx], zvol_abyss_strategy_task, t, TQ_SLEEP) ==
	    TASKQID_INVALID) {
		kmem_free(t, sizeof (*t));
		zvol_abyss_strategy_impl(zv, request, cmd, off, length);
		atomic_dec_32(&zso->zso_busy);
	}
}

static void
zvol_ensure_zilog(zvol_state_t *zv)
{
	/*
	 * Open a ZIL if this is the first time we have written to this volume. It is kept with
	 * zv_suspend_lock rather than zv_state_lock, so that this path takes no other lock.
	 */
	if (zv->zv_zilog == NULL) {
		if (!rw_tryupgrade(&zv->zv_suspend_lock)) {
			rw_exit(&zv->zv_suspend_lock);
			rw_enter(&zv->zv_suspend_lock, RW_WRITER);
		}
		if (zv->zv_zilog == NULL) {
			zv->zv_zilog = zil_open(zv->zv_objset, zvol_get_data,
			    &zv->zv_kstat.dk_zil_sums);
			zv->zv_flags |= ZVOL_WRITTEN_TO;
			/* Replay and destroy were done in zvol_os_create_minor(). */
			VERIFY0(zv->zv_zilog->zl_header->zh_flags & ZIL_REPLAY_NEEDED);
		}
		rw_downgrade(&zv->zv_suspend_lock);
	}
}

/* Waits for the opens that hold the volume to end, for at most ten seconds. */
void
zvol_wait_close(zvol_state_t *zv)
{
	int waited = 0;

	if (zv->zv_zso == NULL || zv->zv_zso->zso_provider == NULL)
		return;
	mutex_enter(&zv->zv_state_lock);
	zv->zv_zso->zso_dying = B_TRUE;
	while (zv->zv_open_count != 0 && waited < 100) {
		mutex_exit(&zv->zv_state_lock);
		delay(hz / 10);
		waited++;
		mutex_enter(&zv->zv_state_lock);
	}
	mutex_exit(&zv->zv_state_lock);
}

boolean_t
zvol_os_is_zvol(const char *device)
{
	return (device && strncmp(device, ZVOL_DIR, strlen(ZVOL_DIR)) == 0);
}

int
zvol_os_rename_minor(zvol_state_t *zv, const char *newname)
{
	int error = 0;
	struct zvol_state_os *zso = zv->zv_zso;

	ASSERT(RW_WRITE_HELD(&zvol_state_lock));
	ASSERT(MUTEX_HELD(&zv->zv_state_lock));

	/* Move to a new hashtable entry. */
	zv->zv_hash = zvol_name_hash(newname);
	hlist_del(&zv->zv_hlink);
	hlist_add_head(&zv->zv_hlink, ZVOL_HT_HEAD(zv->zv_hash));
	strlcpy(zv->zv_name, newname, sizeof (zv->zv_name));
	dataset_kstats_rename(&zv->zv_kstat, newname);

	if (zso != NULL && zso->zso_provider != NULL) {
		/* A new provider under the new name; the old one is withered. */
		/* Not under the volume's lock: a hold being taken waits for it, and this for the hold. */
		mutex_exit(&zv->zv_state_lock);
		error = abyss_zvol_provider_rename(zso->zso_provider, newname);
		mutex_enter(&zv->zv_state_lock);
		if (error == 0 && zv->zv_volmode == ZFS_VOLMODE_GEOM)
			zvol_abyss_taste_later(zv);
		if (error == 0 && zv->zv_open_count > 0 &&
		    rw_tryenter(&zv->zv_suspend_lock, RW_READER)) {
			/* Its holders are gone with it. */
			zv->zv_flags &= ~ZVOL_EXCL;
			zv->zv_open_count = 0;
			zvol_last_close(zv);
			rw_exit(&zv->zv_suspend_lock);
		}
	}
	return (error);
}

/*
 * Allocates a volume's state, unless its volmode is none. Its provider is made when the volume
 * is ready for requests (zvol_os_create_minor).
 */
static int
zvol_alloc(const char *name, uint64_t volsize, uint64_t volblocksize, boolean_t readonly,
    zvol_state_t **zvp)
{
	zvol_state_t *zv;
	uint64_t volmode;
	int error;

	error = dsl_prop_get_integer(name, zfs_prop_to_name(ZFS_PROP_VOLMODE), &volmode, NULL);
	if (error)
		return (error);

	if (volmode == ZFS_VOLMODE_DEFAULT)
		volmode = zvol_volmode;

	if (volmode == ZFS_VOLMODE_NONE)
		return (0);

	zv = kmem_zalloc(sizeof (*zv), KM_SLEEP);
	mutex_init(&zv->zv_state_lock, NULL, MUTEX_DEFAULT, NULL);
	cv_init(&zv->zv_removing_cv, NULL, CV_DEFAULT, NULL);
	zv->zv_zso = kmem_zalloc(sizeof (struct zvol_state_os), KM_SLEEP);
	zv->zv_volmode = volmode;
	zv->zv_volsize = volsize;
	zv->zv_volblocksize = volblocksize;
	(void) strlcpy(zv->zv_name, name, MAXPATHLEN);
	rw_init(&zv->zv_suspend_lock, NULL, RW_DEFAULT, NULL);
	zfs_rangelock_init(&zv->zv_rangelock, NULL, NULL);
	if (readonly)
		zv->zv_flags |= ZVOL_RDONLY;

	*zvp = zv;
	return (0);
}

/*
 * Takes the minor of the volume away: no new request reaches it, and the ones under way end.
 */
void
zvol_os_remove_minor(zvol_state_t *zv)
{
	struct zvol_state_os *zso = zv->zv_zso;

	ASSERT(MUTEX_HELD(&zv->zv_state_lock));
	ASSERT0(zv->zv_open_count);
	ASSERT(zv->zv_flags & ZVOL_REMOVING);

	zso->zso_dying = B_TRUE;
	mutex_exit(&zv->zv_state_lock);

	/*
	 * The disk goes first, and with it every call of the provider's queues. The tasks under
	 * way read the volume's state and the provider again when they run, so both stay until
	 * the last one has ended.
	 */
	abyss_zvol_provider_withdraw(zso->zso_provider);
	while (zso->zso_busy != 0)
		delay(1);
	mutex_enter(&zv->zv_state_lock);
	zv->zv_zso = NULL;
	mutex_exit(&zv->zv_state_lock);
	abyss_zvol_provider_remove(zso->zso_provider);
	kmem_free(zso, sizeof (struct zvol_state_os));

	mutex_enter(&zv->zv_state_lock);
}

void
zvol_os_free(zvol_state_t *zv)
{
	ASSERT(!RW_LOCK_HELD(&zv->zv_suspend_lock));
	ASSERT(!MUTEX_HELD(&zv->zv_state_lock));
	ASSERT0(zv->zv_open_count);
	ASSERT0P(zv->zv_zso);

	ASSERT0P(zv->zv_objset);
	ASSERT0P(zv->zv_zilog);
	ASSERT0P(zv->zv_dn);

	rw_destroy(&zv->zv_suspend_lock);
	zfs_rangelock_fini(&zv->zv_rangelock);

	mutex_destroy(&zv->zv_state_lock);
	cv_destroy(&zv->zv_removing_cv);
	dataset_kstats_destroy(&zv->zv_kstat);
	kmem_free(zv, sizeof (zvol_state_t));
	atomic_dec_32(&zvol_minors);
}

/*
 * Creates the volume's provider (and a whole lot more) for the named volume, snapshot or
 * clone.
 */
int
zvol_os_create_minor(const char *name)
{
	zvol_state_t *zv = NULL;
	objset_t *os;
	dmu_object_info_t *doi;
	uint64_t volsize;
	uint64_t hash, len;
	int error;
	boolean_t readonly;
	boolean_t replayed_zil = B_FALSE;

	if (zvol_inhibit_dev)
		return (0);

	hash = zvol_name_hash(name);
	if ((zv = zvol_find_by_name_hash(name, hash, RW_NONE)) != NULL) {
		ASSERT(MUTEX_HELD(&zv->zv_state_lock));
		mutex_exit(&zv->zv_state_lock);
		return (SET_ERROR(EEXIST));
	}

	doi = kmem_alloc(sizeof (dmu_object_info_t), KM_SLEEP);

	/* Lie and say we're read-only. */
	error = dmu_objset_own(name, DMU_OST_ZVOL, B_TRUE, B_TRUE, FTAG, &os);
	if (error)
		goto out_doi;

	error = dmu_object_info(os, ZVOL_OBJ, doi);
	if (error)
		goto out_dmu_objset_disown;

	error = zap_lookup(os, ZVOL_ZAP_OBJ, "size", 8, 1, &volsize);
	if (error)
		goto out_dmu_objset_disown;

	readonly = dmu_objset_is_snapshot(os) || !spa_writeable(dmu_objset_spa(os));
	error = zvol_alloc(name, volsize, doi->doi_data_block_size, readonly, &zv);
	if (error || zv == NULL)
		goto out_dmu_objset_disown;

	zv->zv_hash = hash;
	zv->zv_objset = os;

	ASSERT0P(zv->zv_kstat.dk_kstats);
	error = dataset_kstats_create(&zv->zv_kstat, zv->zv_objset);
	if (error) {
		zv->zv_objset = NULL;
		goto out_dmu_objset_disown;
	}
	ASSERT0P(zv->zv_zilog);
	zv->zv_zilog = zil_open(os, zvol_get_data, &zv->zv_kstat.dk_zil_sums);
	if (spa_writeable(dmu_objset_spa(os))) {
		if (zil_replay_disable)
			replayed_zil = zil_destroy(zv->zv_zilog, B_FALSE);
		else
			replayed_zil = zil_replay(os, zv, zvol_replay_vector);
	}
	if (replayed_zil)
		zil_close(zv->zv_zilog);
	zv->zv_zilog = NULL;

	len = MIN(zvol_prefetch_bytes, SPA_MAXBLOCKSIZE);
	if (len > 0) {
		dmu_prefetch(os, ZVOL_OBJ, 0, 0, len, ZIO_PRIORITY_ASYNC_READ);
		dmu_prefetch(os, ZVOL_OBJ, 0, volsize - len, len, ZIO_PRIORITY_ASYNC_READ);
	}

	zv->zv_objset = NULL;
out_dmu_objset_disown:
	dmu_objset_disown(os, B_TRUE, FTAG);
out_doi:
	kmem_free(doi, sizeof (dmu_object_info_t));
	if (error == 0 && zv) {
		rw_enter(&zvol_state_lock, RW_WRITER);
		zvol_insert(zv);
		atomic_inc_32(&zvol_minors);
		rw_exit(&zvol_state_lock);
		/*
		 * Found by name now, and published: an open finds the objset free to own.
		 */
		zv->zv_zso->zso_provider = abyss_zvol_provider_new(name, zv, zv->zv_volsize,
		    zv->zv_volblocksize, (zv->zv_flags & ZVOL_RDONLY) != 0,
		    zv->zv_volmode == ZFS_VOLMODE_GEOM);
		if (zv->zv_zso->zso_provider == NULL)
			error = SET_ERROR(ENOMEM);
		else if (zv->zv_volmode == ZFS_VOLMODE_GEOM)
			zvol_abyss_taste_later(zv);
	} else if (error != 0 && zv != NULL) {
		/* Never reached by anyone. */
		kmem_free(zv->zv_zso, sizeof (struct zvol_state_os));
		zfs_rangelock_fini(&zv->zv_rangelock);
		rw_destroy(&zv->zv_suspend_lock);
		cv_destroy(&zv->zv_removing_cv);
		mutex_destroy(&zv->zv_state_lock);
		kmem_free(zv, sizeof (zvol_state_t));
	}
	return (error);
}

int
zvol_os_update_volsize(zvol_state_t *zv, uint64_t volsize)
{
	zv->zv_volsize = volsize;
	if (zv->zv_zso != NULL && zv->zv_zso->zso_provider != NULL)
		abyss_zvol_provider_resize(zv->zv_zso->zso_provider, volsize);
	return (0);
}

void
zvol_os_set_disk_ro(zvol_state_t *zv, int flags)
{
	/*
	 * Switching the readonly property flips ZVOL_RDONLY (zvol_set_ro), which the requests
	 * look at; nothing else of the platform's is changed.
	 */
	(void) zv;
	(void) flags;
}

void
zvol_os_set_capacity(zvol_state_t *zv, uint64_t capacity)
{
	/* zvol_os_update_volsize() does the work (zvol_set_volsize). */
	(void) zv;
	(void) capacity;
}

/* Whether a volume has a provider: an unload is refused while one has. */
int
zvol_busy(void)
{
	return (zvol_minors != 0);
}
