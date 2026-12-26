/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * What the operating-system layer (modules/zfs/src, in Rust) needs of the C's own
 * declarations: the layouts it writes into, asserted or handed over as constants, and the
 * names that are only C macros. It is compiled with the flags of the rest, so what changes
 * with them, as abd_t does under ZFS_DEBUG, is what the objects have.
 */
#include <sys/zfs_context.h>
#include <sys/abd_impl.h>
#include <sys/arc_impl.h>
#include <sys/dbuf.h>
#include <sys/dnode.h>
#include <sys/dmu_objset.h>
#include <sys/spa.h>
#include <sys/spa_impl.h>
#include <sys/dmu_recv.h>
#include <sys/dmu_send.h>
#include <sys/ddt.h>
#include <sys/ddt_impl.h>
#include <sys/dsl_crypt.h>
#include <sys/zio_crypt.h>
#include <sys/vdev_impl.h>
#include <sys/sbuf.h>
#include <sys/zfs_file.h>
#include <sys/sa.h>
#include <sys/zfs_acl.h>
#include <sys/zfs_sa.h>
#include <sys/zfs_znode.h>
#include <sys/zap.h>
#include <sys/u8_textprep.h>
#include <sys/dirent.h>
#include <sys/zfs_ctldir.h>
#include <sys/zfs_vnops.h>
#include <sys/kstat.h>
#include <sys/procfs_list.h>
#include <sys/zfs_quota.h>
#include <sys/zfs_ioctl.h>
#include <sys/zone.h>
#include <sys/zfs_vfsops.h>
#include <sys/zfs_ioctl_impl.h>
#include <sys/dsl_dir.h>
#include <sys/dsl_dataset.h>
#include <sys/zfs_ioctl_compat.h>
#include <contrib/zlib/zlib.h>
#include <sys/zil_impl.h>
#include <sys/dsl_dataset.h>
#include <sys/dataset_kstats.h>
#include <sys/zfs_rlock.h>
#include <zfs_comutil.h>
#include <sys/vnode.h>
#include <sys/vfs.h>

/* abd_t: the Rust reads these two words, and the rest at abd_u's offset. */
_Static_assert(offsetof(abd_t, abd_flags) == 0, "abd_flags");
_Static_assert(offsetof(abd_t, abd_size) == 4, "abd_size");
_Static_assert(offsetof(struct abd_scatter, abd_offset) == 0, "abd_offset");
_Static_assert(offsetof(struct abd_scatter, abd_chunks) == 8, "abd_chunks");
_Static_assert(offsetof(struct abd_linear, abd_buf) == 0, "abd_buf");
_Static_assert(ABD_FLAG_LINEAR == 1 && ABD_FLAG_GANG == 64, "abd flags");
_Static_assert(ABD_FLAG_OWNER == 2, "ABD_FLAG_OWNER");
_Static_assert(PAGESIZE == 4096, "page size");

const size_t zfs_abyss_abd_size = sizeof (abd_t);

/* zlib's stream, which the operating-system layer fills (os/zlib.rs), and its version. */
_Static_assert(offsetof(z_stream, avail_in) == 8, "avail_in");
_Static_assert(offsetof(z_stream, next_out) == 24, "next_out");
_Static_assert(offsetof(z_stream, total_out) == 40, "total_out");
_Static_assert(offsetof(z_stream, zalloc) == 64, "zalloc");
_Static_assert(offsetof(z_stream, opaque) == 80, "opaque");
_Static_assert(offsetof(z_stream, data_type) == 88, "data_type");
_Static_assert(sizeof (z_stream) == 112, "z_stream");
const char zfs_abyss_zlib_version[] = ZLIB_VERSION;
const size_t zfs_abyss_abd_union = offsetof(abd_t, abd_u);

/* struct abd_iter */
_Static_assert(offsetof(struct abd_iter, iter_mapaddr) == 0, "iter_mapaddr");
_Static_assert(offsetof(struct abd_iter, iter_mapsize) == 8, "iter_mapsize");
_Static_assert(offsetof(struct abd_iter, iter_abd) == 24, "iter_abd");
_Static_assert(offsetof(struct abd_iter, iter_pos) == 32, "iter_pos");
_Static_assert(sizeof (struct abd_iter) == 56, "abd_iter");

/* kstat_t, as modules/zfs/spl/src/kstat.rs has it. */
_Static_assert(offsetof(kstat_t, ks_name) == 280, "ks_name");
_Static_assert(offsetof(kstat_t, ks_type) == 535, "ks_type");
_Static_assert(offsetof(kstat_t, ks_flags) == 791, "ks_flags");
_Static_assert(offsetof(kstat_t, ks_data) == 792, "ks_data");
_Static_assert(offsetof(kstat_t, ks_ndata) == 800, "ks_ndata");
_Static_assert(offsetof(kstat_t, ks_private) == 832, "ks_private");
_Static_assert(offsetof(kstat_t, ks_lock) == 848, "ks_lock");
_Static_assert(sizeof (kstat_t) == 856, "kstat_t");
_Static_assert(sizeof (kstat_named_t) == 272, "kstat_named_t");
_Static_assert(sizeof (kstat_intr_t) == 20, "kstat_intr_t");
_Static_assert(sizeof (kstat_io_t) == 80, "kstat_io_t");
_Static_assert(KSTAT_TYPE_RAW == 0 && KSTAT_TYPE_NAMED == 1 &&
    KSTAT_TYPE_INTR == 2 && KSTAT_TYPE_IO == 3, "kstat types");
_Static_assert(KSTAT_FLAG_VIRTUAL == 1, "KSTAT_FLAG_VIRTUAL");

/* procfs_list_t, as modules/zfs/spl/src/procfs.rs has it. */
_Static_assert(offsetof(procfs_list_t, pl_lock) == 8, "pl_lock");
_Static_assert(offsetof(procfs_list_t, pl_list) == 72, "pl_list");
_Static_assert(sizeof (list_t) == 24, "list_t");
_Static_assert(offsetof(procfs_list_t, pl_next_id) == 96, "pl_next_id");
_Static_assert(offsetof(procfs_list_t, pl_node_offset) == 104, "pl_node_offset");
_Static_assert(offsetof(procfs_list_node_t, pln_id) == 16, "pln_id");
_Static_assert(sizeof (procfs_list_node_t) == 24, "procfs_list_node_t");

#if defined(__x86_64__)
void zfs_sha256_transform_x64(uint32_t s[8], const void *, size_t);
void zfs_sha512_transform_x64(uint64_t s[8], const void *, size_t);
#elif defined(__aarch64__)
void zfs_sha256_block_armv7(uint32_t s[8], const void *, size_t);
void zfs_sha512_block_armv7(uint64_t s[8], const void *, size_t);
#endif

/*
 * Waste at the end of a scattered buffer's last page, which the cache counts.
 */
void
zfs_abyss_abd_waste(int64_t bytes)
{
	if (bytes >= 0)
		arc_space_consume(bytes, ARC_SPACE_ABD_CHUNK_WASTE);
	else
		arc_space_return(-bytes, ARC_SPACE_ABD_CHUNK_WASTE);
}

/* The borrow count a debug build keeps of an abd's lent buffers. */
void
zfs_abyss_abd_lent(abd_t *abd, size_t n, const void *buf, boolean_t lent)
{
#ifdef ZFS_DEBUG
	if (lent)
		(void) zfs_refcount_add_many(&abd->abd_children, n, buf);
	else
		(void) zfs_refcount_remove_many(&abd->abd_children, n, buf);
#else
	(void) abd, (void) n, (void) buf, (void) lent;
#endif
}

/*
 * Memory is short: stops the cache growing, and returns how much of it could go. The cache's
 * sizes are macros over its statistics.
 */
int64_t
zfs_abyss_arc_short(void)
{
	arc_no_grow = B_TRUE;
	arc_warm = B_TRUE;
	arc_growtime = gethrtime() + SEC2NSEC(arc_grow_retry);
	return ((MAX((int64_t)arc_c - (int64_t)arc_c_min, 0)) >>
	    arc_shrink_shift);
}

/*
 * The cache's size, and whether it is over its target by what arc_is_overflowing() calls severe
 * when memory is short, for which arc_wait_for_eviction() would wait. (That also waits while
 * the dnodes are over their limit, which is arc.c's own.)
 */
int
zfs_abyss_arc_over(uint64_t *size)
{
	*size = aggsum_value(&arc_sums.arcstat_size);
	return ((int64_t)aggsum_lower_bound(&arc_sums.arcstat_size) -
	    (int64_t)arc_c - (int64_t)zfs_max_recordsize >= 0);
}

void
zfs_abyss_register_zfs_type(void)
{
	dmu_objset_register_type(DMU_OST_ZFS, zpl_get_file_info);
}

/*
 * The SHA-2 block functions the Rust side gives under the assembly's names (os/sha2.rs),
 * against FIPS 180's answers for "abc": 0, or the digest's size that was wrong.
 */
int
zfs_abyss_sha2_check(void)
{
#ifdef __riscv
	/* OpenZFS has none for it, and uses its portable ones. */
#else
	uint32_t s256[8] = { 0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
	    0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19 };
	uint64_t s512[8] = { 0x6a09e667f3bcc908ULL, 0xbb67ae8584caa73bULL,
	    0x3c6ef372fe94f82bULL, 0xa54ff53a5f1d36f1ULL,
	    0x510e527fade682d1ULL, 0x9b05688c2b3e6c1fULL,
	    0x1f83d9abfb41bd6bULL, 0x5be0cd19137e2179ULL };
	uint8_t block[128] = { 'a', 'b', 'c', 0x80 };

	block[63] = 24;	/* the length, in bits */
#if defined(__x86_64__)
	zfs_sha256_transform_x64(s256, block, 1);
#else
	zfs_sha256_block_armv7(s256, block, 1);
#endif
	if (s256[0] != 0xba7816bf || s256[7] != 0xf20015ad)
		return (256);
	block[63] = 0;
	block[127] = 24;
#if defined(__x86_64__)
	zfs_sha512_transform_x64(s512, block, 1);
#else
	zfs_sha512_block_armv7(s512, block, 1);
#endif
	if (s512[0] != 0xddaf35a193617abaULL || s512[7] != 0x2a9ac94fa54ca49fULL)
		return (512);
#endif
	return (0);
}

/* zfs_file_attr_t, as os/file.rs writes it. */
_Static_assert(offsetof(zfs_file_attr_t, zfa_mode) == 8 &&
    sizeof (((zfs_file_attr_t *)0)->zfa_mode) == 2 &&
    sizeof (zfs_file_attr_t) == 16, "zfs_file_attr_t");

/*
 * The disk vdev (modules/zfs/src/os/disk.rs, after vdev_geom.c). The Rust
 * chooses the disk and moves the data; what reads or writes a vdev_t, a zio_t
 * or a label's name and value list is here.
 */
int zfs_abyss_disk_open(vdev_t *, uint64_t *, uint64_t *, uint64_t *,
    uint64_t *, cred_t *);
void zfs_abyss_disk_close(vdev_t *);
void zfs_abyss_disk_io(void *, zio_t *, int, uint64_t, uint64_t);

const char *zfs_abyss_vdev_path(const vdev_t *);
void zfs_abyss_vdev_set_path(vdev_t *, const char *);
void *zfs_abyss_vdev_tsd(const vdev_t *);
void zfs_abyss_vdev_set_tsd(vdev_t *, void *);
int zfs_abyss_vdev_takes_any_label(const vdev_t *);
int zfs_abyss_vdev_reopening(const vdev_t *);
int zfs_abyss_vdev_writes(const vdev_t *);
void zfs_abyss_disk_fini(vdev_t *);
void zfs_abyss_vdev_open_failed(vdev_t *, int);
void zfs_abyss_vdev_opened(vdev_t *, int, int);
void zfs_abyss_vdev_remove(vdev_t *);
void zfs_abyss_vdev_resized(vdev_t *);
void zfs_abyss_vdev_ids(const vdev_t *, uint64_t *, uint64_t *, int *);
uint64_t zfs_abyss_label_offset(uint64_t, int);
size_t zfs_abyss_label_size(void);
int zfs_abyss_label_ids(const void *, uint64_t *, uint64_t *, uint64_t *);
uint64_t zfs_abyss_root_probe(const void *, const char *);
int zfs_abyss_root_import(const void *, const char *);
void zfs_abyss_zio_read_buf(zio_t *, const void *, uint64_t, uint64_t);
void zfs_abyss_zio_write_buf(zio_t *, void *, uint64_t, uint64_t);
void zfs_abyss_zio_done(zio_t *, int);

const char *
zfs_abyss_vdev_path(const vdev_t *vd)
{
	return (vd->vdev_path);
}

void
zfs_abyss_vdev_set_path(vdev_t *vd, const char *path)
{
	spa_strfree(vd->vdev_path);
	vd->vdev_path = spa_strdup(path);
}

void *
zfs_abyss_vdev_tsd(const vdev_t *vd)
{
	return (vd->vdev_tsd);
}

void
zfs_abyss_vdev_set_tsd(vdev_t *vd, void *tsd)
{
	vd->vdev_tsd = tsd;
	if (tsd == NULL)
		vd->vdev_delayed_close = B_FALSE;
}

/*
 * A disk being given to a pool, not one of a pool being loaded, is opened by its
 * name whatever its label says.
 */
int
zfs_abyss_vdev_takes_any_label(const vdev_t *vd)
{
	return (vd->vdev_spa->spa_is_splitting ||
	    (vd->vdev_prevstate == VDEV_STATE_UNKNOWN &&
	    (vd->vdev_spa->spa_load_state == SPA_LOAD_NONE ||
	    vd->vdev_spa->spa_load_state == SPA_LOAD_CREATE)));
}

int
zfs_abyss_vdev_reopening(const vdev_t *vd)
{
	return (vd->vdev_reopening);
}

int
zfs_abyss_vdev_writes(const vdev_t *vd)
{
	return ((spa_mode(vd->vdev_spa) & FWRITE) != 0);
}

void
zfs_abyss_vdev_open_failed(vdev_t *vd, int bad_label)
{
	vd->vdev_stat.vs_aux = bad_label ? VDEV_AUX_BAD_LABEL :
	    VDEV_AUX_OPEN_FAILED;
}

void
zfs_abyss_vdev_opened(vdev_t *vd, int nonrot, int trim)
{
	vd->vdev_nowritecache = B_FALSE;
	vd->vdev_nonrot = nonrot ? B_TRUE : B_FALSE;
	vd->vdev_has_trim = trim ? B_TRUE : B_FALSE;
	vd->vdev_has_securetrim = B_FALSE;
}

void
zfs_abyss_vdev_remove(vdev_t *vd)
{
	if (!vd->vdev_remove_wanted) {
		vd->vdev_remove_wanted = B_TRUE;
		spa_async_request(vd->vdev_spa, SPA_ASYNC_REMOVE);
	}
}

/* A leaf whose disk changed size, named so that it may have gone by now. */
struct zfs_abyss_grown {
	uint64_t pool;
	uint64_t guid;
};

static void
zfs_abyss_vdev_expand(void *arg)
{
	struct zfs_abyss_grown *grown = arg;
	spa_t *spa;

	spa_namespace_enter(FTAG);
	spa = spa_by_guid(grown->pool, grown->guid);
	if (spa != NULL)
		spa_open_ref(spa, FTAG);
	spa_namespace_exit(FTAG);
	if (spa != NULL) {
		(void) vdev_online(spa, grown->guid, ZFS_ONLINE_EXPAND, NULL);
		spa_close(spa, FTAG);
	}
	kmem_free(grown, sizeof (*grown));
}

/*
 * Whether growth may still be taken up, and the lock a dispatch holds: an unload
 * stops the dispatches and waits for those made before `spa_fini` takes down
 * what the task uses (FreeBSD's resize runs in GEOM's event thread instead).
 */
static kmutex_t zfs_abyss_expand_lock;
static boolean_t zfs_abyss_expand_on;

void zfs_abyss_vdev_expand_start(void);
void zfs_abyss_vdev_expand_stop(void);
void zfs_abyss_vdev_expand_fini(void);

void
zfs_abyss_vdev_expand_start(void)
{
	mutex_init(&zfs_abyss_expand_lock, NULL, MUTEX_DEFAULT, NULL);
	zfs_abyss_expand_on = B_TRUE;
}

/*
 * Before `zfs_kmod_fini`: a disk that grows from now on is not taken up (its
 * pool is about to be exported), and what was dispatched has run.
 */
void
zfs_abyss_vdev_expand_stop(void)
{
	mutex_enter(&zfs_abyss_expand_lock);
	zfs_abyss_expand_on = B_FALSE;
	mutex_exit(&zfs_abyss_expand_lock);
	taskq_wait(system_taskq);
}

/* After `zfs_kmod_fini`, whose exports may still report a disk's growth. */
void
zfs_abyss_vdev_expand_fini(void)
{
	mutex_destroy(&zfs_abyss_expand_lock);
}

/*
 * A disk under vd has a new size (`vdev_geom_resize`): with autoexpand a
 * healthy vdev takes it up. Not from here, which a close of the vdev waits for.
 */
void
zfs_abyss_vdev_resized(vdev_t *vd)
{
	struct zfs_abyss_grown *grown;

	if (vd->vdev_state != VDEV_STATE_HEALTHY || !vd->vdev_spa->spa_autoexpand)
		return;
	grown = kmem_alloc(sizeof (*grown), KM_SLEEP);
	grown->pool = spa_guid(vd->vdev_spa);
	grown->guid = vd->vdev_guid;
	mutex_enter(&zfs_abyss_expand_lock);
	if (zfs_abyss_expand_on) {
		(void) taskq_dispatch(system_taskq, zfs_abyss_vdev_expand,
		    grown, TQ_SLEEP);
		grown = NULL;
	}
	mutex_exit(&zfs_abyss_expand_lock);
	if (grown != NULL)
		kmem_free(grown, sizeof (*grown));
}

/* The guids a label is matched against, and whether vd is a top-level vdev. */
void
zfs_abyss_vdev_ids(const vdev_t *vd, uint64_t *pool, uint64_t *guid, int *top)
{
	*pool = spa_guid(vd->vdev_spa);
	*guid = vd->vdev_guid;
	*top = vd == vd->vdev_top;
}

/* Where label l's configuration is on a disk of psize bytes. */
uint64_t
zfs_abyss_label_offset(uint64_t psize, int l)
{
	psize = P2ALIGN_TYPED(psize, sizeof (vdev_label_t), uint64_t);
	return (l * sizeof (vdev_label_t) +
	    (l < VDEV_LABELS / 2 ? 0 :
	    psize - VDEV_LABELS * sizeof (vdev_label_t)) + VDEV_SKIP_SIZE);
}

size_t
zfs_abyss_label_size(void)
{
	return (sizeof (vdev_phys_t));
}

/*
 * The guids of the configuration in a label, or 0 if it holds none that counts
 * (vdev_geom_read_config). The pool's and the top vdev's are 0 where the label
 * has none, as a spare's has not.
 */
int
zfs_abyss_label_ids(const void *label, uint64_t *pool, uint64_t *top,
    uint64_t *guid)
{
	const vdev_phys_t *vp = label;
	nvlist_t *config;
	uint64_t state, txg;

	if (nvlist_unpack((char *)(uintptr_t)vp->vp_nvlist,
	    sizeof (vp->vp_nvlist), &config, 0) != 0)
		return (0);
	if (nvlist_lookup_uint64(config, ZPOOL_CONFIG_POOL_STATE, &state) != 0 ||
	    state > POOL_STATE_L2CACHE ||
	    (state != POOL_STATE_SPARE && state != POOL_STATE_L2CACHE &&
	    (nvlist_lookup_uint64(config, ZPOOL_CONFIG_POOL_TXG, &txg) != 0 ||
	    txg == 0))) {
		nvlist_free(config);
		return (0);
	}
	*pool = *top = *guid = 0;
	(void) nvlist_lookup_uint64(config, ZPOOL_CONFIG_POOL_GUID, pool);
	(void) nvlist_lookup_uint64(config, ZPOOL_CONFIG_TOP_GUID, top);
	(void) nvlist_lookup_uint64(config, ZPOOL_CONFIG_GUID, guid);
	nvlist_free(config);
	return (1);
}

/*
 * The root pool (FreeBSD's spa_generate_rootconf and spa_import_rootpool): a label's
 * configuration, if it is the pool `pool`'s, and its transaction group, else zero.
 */
uint64_t
zfs_abyss_root_probe(const void *label, const char *pool)
{
	const vdev_phys_t *vp = label;
	nvlist_t *config;
	const char *name;
	uint64_t txg = 0;

	if (nvlist_unpack((char *)(uintptr_t)vp->vp_nvlist,
	    sizeof (vp->vp_nvlist), &config, 0) != 0)
		return (0);
	if (nvlist_lookup_string(config, ZPOOL_CONFIG_POOL_NAME, &name) != 0 ||
	    strcmp(name, pool) != 0 ||
	    nvlist_lookup_uint64(config, ZPOOL_CONFIG_POOL_TXG, &txg) != 0)
		txg = 0;
	nvlist_free(config);
	return (txg);
}

/*
 * Puts the pool in the namespace as if it had been loaded at boot: the label's top-level vdev
 * under a root vdev, imported verbatim; the first use loads it.
 */
int
zfs_abyss_root_import(const void *label, const char *pool)
{
	const vdev_phys_t *vp = label;
	nvlist_t *config, *top, *root;
	uint64_t guid;
	int error;

	if (nvlist_unpack((char *)(uintptr_t)vp->vp_nvlist,
	    sizeof (vp->vp_nvlist), &config, 0) != 0)
		return (EINVAL);
	if (nvlist_lookup_nvlist(config, ZPOOL_CONFIG_VDEV_TREE, &top) != 0 ||
	    nvlist_lookup_uint64(config, ZPOOL_CONFIG_POOL_GUID, &guid) != 0) {
		nvlist_free(config);
		return (EINVAL);
	}
	root = fnvlist_alloc();
	fnvlist_add_string(root, ZPOOL_CONFIG_TYPE, VDEV_TYPE_ROOT);
	fnvlist_add_uint64(root, ZPOOL_CONFIG_ID, 0);
	fnvlist_add_uint64(root, ZPOOL_CONFIG_GUID, guid);
	fnvlist_add_nvlist_array(root, ZPOOL_CONFIG_CHILDREN,
	    (const nvlist_t * const *)&top, 1);
	fnvlist_add_nvlist(config, ZPOOL_CONFIG_VDEV_TREE, root);
	fnvlist_free(root);
	error = spa_import(pool, config, NULL, ZFS_IMPORT_VERBATIM);
	nvlist_free(config);
	return (error);
}

/* What was read, into the zio's buffer; what is to be written, out of it. */
void
zfs_abyss_zio_read_buf(zio_t *zio, const void *buf, uint64_t off, uint64_t len)
{
	abd_copy_from_buf_off(zio->io_abd, buf, off, len);
}

void
zfs_abyss_zio_write_buf(zio_t *zio, void *buf, uint64_t off, uint64_t len)
{
	abd_copy_to_buf_off(buf, zio->io_abd, off, len);
}

void
zfs_abyss_zio_done(zio_t *zio, int error)
{
	zio->io_error = error;
	zio_delay_interrupt(zio);
}

/* As FreeBSD's vdev_geom.c has them. */
static int zfs_vdev_bio_flush_disable;
static int zfs_vdev_bio_delete_disable;
ZFS_MODULE_PARAM(zfs_vdev, zfs_vdev_, bio_flush_disable, INT, ZMOD_RW,
	"Disable BIO_FLUSH");
ZFS_MODULE_PARAM(zfs_vdev, zfs_vdev_, bio_delete_disable, INT, ZMOD_RW,
	"Disable BIO_DELETE");

static void
zfs_abyss_disk_io_start(zio_t *zio)
{
	vdev_t *vd = zio->io_vd;
	int op;

	switch (zio->io_type) {
	case ZIO_TYPE_READ:
		op = 0;
		break;
	case ZIO_TYPE_WRITE:
		op = 1;
		break;
	case ZIO_TYPE_FLUSH:
		if (!vdev_readable(vd)) {
			zio->io_error = SET_ERROR(ENXIO);
			zio_interrupt(zio);
			return;
		}
		if (zfs_nocacheflush || zfs_vdev_bio_flush_disable) {
			zio_execute(zio);
			return;
		}
		if (vd->vdev_nowritecache) {
			zio->io_error = SET_ERROR(ENOTSUP);
			zio_execute(zio);
			return;
		}
		op = 2;
		break;
	case ZIO_TYPE_TRIM:
		if (zfs_vdev_bio_delete_disable) {
			zio_execute(zio);
			return;
		}
		op = 3;
		break;
	default:
		zio->io_error = SET_ERROR(ENOTSUP);
		zio_execute(zio);
		return;
	}
	if (vd->vdev_tsd == NULL) {
		zio->io_error = SET_ERROR(ENXIO);
		zio_interrupt(zio);
		return;
	}
	if (op == 0 || op == 1)
		zio->io_target_timestamp = zio_handle_io_delay(zio);
	zfs_abyss_disk_io(vd->vdev_tsd, zio, op, zio->io_offset,
	    op == 2 ? 0 : zio->io_size);
}

static void
zfs_abyss_disk_io_done(zio_t *zio)
{
	(void) zio;
}

vdev_ops_t vdev_disk_ops = {
	.vdev_op_io_start = zfs_abyss_disk_io_start,
	.vdev_op_io_done = zfs_abyss_disk_io_done,
	.vdev_op_open = zfs_abyss_disk_open,
	.vdev_op_close = zfs_abyss_disk_close,
	/* For a disk a reopen kept, whose open did not come. */
	.vdev_op_fini = zfs_abyss_disk_fini,
	.vdev_op_psize_to_asize = vdev_default_asize,
	.vdev_op_asize_to_psize = vdev_default_psize,
	.vdev_op_min_asize = vdev_default_min_asize,
	.vdev_op_xlate = vdev_default_xlate,
	.vdev_op_type = VDEV_TYPE_DISK,
	.vdev_op_leaf = B_TRUE,
};

/* A child's read is to have a callback; its error reaches the root on its own. */
static void
zfs_abyss_boot_read_done(zio_t *zio)
{
	(void) zio;
}

/*
 * Whether a disk that raidz expansion would write over holds FreeBSD's boot code
 * in the area between the labels and the data, which starts with the boot
 * extender's header: a jump over it and "BTX". Behavior reference:
 * vdev_label_os.c.
 */
int
vdev_check_boot_reserve(spa_t *spa, vdev_t *childvd)
{
	static const uint8_t btx[] = { 0xeb, 0x0e, 'B', 'T', 'X' };
	size_t size = 1ULL << childvd->vdev_top->vdev_ashift;
	abd_t *abd = abd_alloc_linear(size, B_FALSE);
	zio_t *root = zio_root(spa, NULL, NULL, ZIO_FLAG_CANFAIL);
	int error = 0;

	abd_zero(abd, size);

	/* A child's offsets are counted from the first label's end. */
	zio_nowait(zio_vdev_child_io(root, NULL, childvd,
	    VDEV_BOOT_OFFSET - VDEV_LABEL_START_SIZE, abd, size, ZIO_TYPE_READ,
	    ZIO_PRIORITY_ASYNC_READ, ZIO_FLAG_CANFAIL, zfs_abyss_boot_read_done,
	    NULL));
	/* As FreeBSD does, a read that fails refuses nothing. */
	(void) zio_wait(root);
	if (memcmp(abd_to_buf(abd), btx, sizeof (btx)) == 0)
		error = SET_ERROR(EBUSY);
	abd_free(abd);
	return (error);
}

/*
 * OpenZFS frees these statistics' data before it deletes them, as FreeBSD's
 * build does too: a sysctl reading one then would read freed memory. Their
 * sysctls go first (--wrap).
 */
void zfs_abyss_kstat_hide(kstat_t *);
void __real_spa_stats_destroy(spa_t *);
void __wrap_spa_stats_destroy(spa_t *);
void __real_ddt_unload(spa_t *);
void __wrap_ddt_unload(spa_t *);

void
__wrap_spa_stats_destroy(spa_t *spa)
{
	zfs_abyss_kstat_hide(spa->spa_stats.iostats.kstat);
	__real_spa_stats_destroy(spa);
}

void
__wrap_ddt_unload(spa_t *spa)
{
	for (int c = 0; c < ZIO_CHECKSUM_FUNCTIONS; c++) {
		if (spa->spa_ddt[c] != NULL)
			zfs_abyss_kstat_hide(spa->spa_ddt[c]->ddt_ksp);
	}
	__real_ddt_unload(spa);
}

/* What a new file system is written with (os/create.rs). */
_Static_assert(sizeof (sa_bulk_attr_t) == 40 &&
    offsetof(sa_bulk_attr_t, sa_length) == 16 &&
    offsetof(sa_bulk_attr_t, sa_attr) == 18, "sa_bulk_attr_t");
_Static_assert(DMU_OT_NONE == 0 && DMU_OT_ZNODE == 17 &&
    DMU_OT_DIRECTORY_CONTENTS == 20 && DMU_OT_MASTER_NODE == 21 &&
    DMU_OT_UNLINKED_SET == 22 && DMU_OT_SA == 44 &&
    DMU_OT_SA_MASTER_NODE == 45, "object types");
_Static_assert(MASTER_NODE_OBJ == 1 && SA_HDL_SHARED == 0, "constants");
_Static_assert(ZPL_ATIME == 0 && ZPL_MTIME == 1 && ZPL_CTIME == 2 &&
    ZPL_CRTIME == 3 && ZPL_GEN == 4 && ZPL_MODE == 5 && ZPL_SIZE == 6 &&
    ZPL_PARENT == 7 && ZPL_LINKS == 8 && ZPL_XATTR == 9 && ZPL_RDEV == 10 &&
    ZPL_FLAGS == 11 && ZPL_UID == 12 && ZPL_GID == 13 && ZPL_PAD == 14 &&
    ZPL_ZNODE_ACL == 15 && ZPL_DACL_COUNT == 16 && ZPL_DACL_ACES == 19 &&
    ZPL_PROJID == 21 && ZPL_END == 22, "system attributes");
_Static_assert(ZPL_VERSION_FUID == 3 && ZPL_VERSION_SA == 5 &&
    SPA_VERSION_FUID == 9 && SPA_VERSION_SA == 24, "versions");
_Static_assert(ZFS_ACL_VERSION_INITIAL == 0 && ZFS_ACL_VERSION_FUID == 1,
    "access control list versions");
_Static_assert(ZFS_ACL_TRIVIAL == 0x4 && ZFS_ACL_AUTO_INHERIT == 0x40 &&
    ZFS_NO_EXECS_DENIED == 0x100 && ZFS_ARCHIVE == 0x800000000ULL &&
    ZFS_AV_MODIFIED == 0x40000000000ULL &&
    ZFS_PROJID == 0x800000000000ULL, "file flags");
_Static_assert(ZFS_OLD_ZNODE_PHYS_SIZE == 0x108 && DNODE_MIN_SIZE == 512 && DNODE_MAX_SIZE == 16384 &&
    DN_BONUS_SIZE(DNODE_MIN_SIZE) == DNODE_MIN_SIZE - 192, "bonus sizes");
_Static_assert(sizeof (zfs_ace_hdr_t) == 8 && sizeof (ace_t) == 12 &&
    offsetof(ace_t, a_access_mask) == 4 && offsetof(ace_t, a_flags) == 8 &&
    offsetof(ace_t, a_type) == 10, "access control entries");
_Static_assert(sizeof (zfs_acl_phys_t) == 16 + 72 &&
    offsetof(zfs_acl_phys_t, z_acl_version) == 12 &&
    offsetof(zfs_acl_phys_t, z_ace_data) == 16, "zfs_acl_phys_t");
_Static_assert(ACE_OWNER == 0x1000 && ACE_EVERYONE == 0x4000 &&
    (ACE_GROUP | ACE_IDENTIFIER_GROUP) == 0x2040 &&
    ACE_ACCESS_ALLOWED_ACE_TYPE == 0 && ACE_ACCESS_DENIED_ACE_TYPE == 1,
    "access control types");
_Static_assert(ACE_READ_DATA == 0x1 && ACE_WRITE_DATA == 0x2 &&
    ACE_APPEND_DATA == 0x4 && ACE_EXECUTE == 0x20 &&
    (ACE_READ_ACL | ACE_READ_ATTRIBUTES | ACE_READ_NAMED_ATTRS |
    ACE_SYNCHRONIZE) == 0x00120088 &&
    (ACE_WRITE_ATTRIBUTES | ACE_WRITE_OWNER | ACE_WRITE_ACL |
    ACE_WRITE_NAMED_ATTRS) == 0x000c0110, "access masks");
_Static_assert(U8_TEXTPREP_TOUPPER == 0x02 && ZFS_CASE_SENSITIVE == 0,
    "case folding");

/* What /dev/zfs needs (os/control.rs). */
const size_t zfs_abyss_cmd_size = sizeof (zfs_cmd_t);
_Static_assert(sizeof (zfs_iocparm_t) == 24, "zfs_iocparm_t");
_Static_assert(offsetof(zfs_iocparm_t, zfs_cmd) == 8, "zfs_cmd");

extern kmutex_t zfsdev_state_lock;

int
zfs_abyss_state_init(void *priv)
{
	int error;

	mutex_enter(&zfsdev_state_lock);
	error = zfsdev_state_init(priv);
	mutex_exit(&zfsdev_state_lock);
	return (error);
}

uint64_t
zfs_abyss_max_nvlist_src_size(void)
{
	return (zfs_max_nvlist_src_size);
}

/* The version sysctls' values (os/params.rs). */
const int zfs_abyss_ioctl_version = ZFS_IOCVER_OZFS;
const char zfs_abyss_module_version[] = ZFS_META_VERSION "-" ZFS_META_RELEASE;

/* What the setters of parameters need of names that are macros. */
const uint64_t zfs_abyss_min_arc_max = MIN_ARC_MAX;

uint64_t
zfs_abyss_arc_c_min(void)
{
	return (arc_c_min);
}

uint64_t
zfs_abyss_arc_c_max(void)
{
	return (arc_c_max);
}

int
zfs_abyss_spa_up(void)
{
	return (spa_mode_global != SPA_MODE_UNINIT);
}

/*
 * The sink of a handler that formats into a string buffer, which sysctl
 * gives back whole.
 */
static int
zfs_abyss_sysctl_drain(void *req, const char *data, int len)
{
	return (spl_sysctl_out(req, data, len) != 0 ? -ENOMEM : len);
}

struct sbuf *
sbuf_new_for_sysctl(struct sbuf *s, char *buf, int len,
    struct sysctl_req *req)
{
	s = sbuf_new(s, buf, len, SBUF_AUTOEXTEND);
	sbuf_set_drain(s, zfs_abyss_sysctl_drain, req);
	return (s);
}
/* tests/user/kld.c writes a command by these. */
_Static_assert(offsetof(zfs_cmd_t, zc_nvlist_dst) == 1040, "zc_nvlist_dst");
_Static_assert(offsetof(zfs_cmd_t, zc_nvlist_dst_size) == 1048, "dst_size");

extern uint_t rrw_tsd_key;

/* Whether this thread still holds a reader-writer lock for reading. */
int
zfs_abyss_reader_locks_held(void)
{
	return (tsd_get(rrw_tsd_key) != NULL);
}

/*
 * The file system layer's mirrors (modules/zfs/src/zpl/sys.rs), which asserts the same
 * numbers on its side: zfsvfs_t, znode_t and the rest at the C's offsets and sizes, and the
 * constants it uses.
 */
_Static_assert(offsetof(zfsvfs_t, z_vfs) == 0, "z_vfs");
_Static_assert(offsetof(zfsvfs_t, z_parent) == 8, "z_parent");
_Static_assert(offsetof(zfsvfs_t, z_os) == 16, "z_os");
_Static_assert(offsetof(zfsvfs_t, z_flags) == 24, "z_flags");
_Static_assert(offsetof(zfsvfs_t, z_root) == 32, "z_root");
_Static_assert(offsetof(zfsvfs_t, z_unlinkedobj) == 40, "z_unlinkedobj");
_Static_assert(offsetof(zfsvfs_t, z_max_blksz) == 48, "z_max_blksz");
_Static_assert(offsetof(zfsvfs_t, z_fuid_obj) == 56, "z_fuid_obj");
_Static_assert(offsetof(zfsvfs_t, z_fuid_size) == 64, "z_fuid_size");
_Static_assert(offsetof(zfsvfs_t, z_fuid_idx) == 72, "z_fuid_idx");
_Static_assert(offsetof(zfsvfs_t, z_fuid_domain) == 104, "z_fuid_domain");
_Static_assert(offsetof(zfsvfs_t, z_fuid_lock) == 136, "z_fuid_lock");
_Static_assert(offsetof(zfsvfs_t, z_fuid_loaded) == 232, "z_fuid_loaded");
_Static_assert(offsetof(zfsvfs_t, z_fuid_dirty) == 236, "z_fuid_dirty");
_Static_assert(offsetof(zfsvfs_t, z_fuid_replay) == 240, "z_fuid_replay");
_Static_assert(offsetof(zfsvfs_t, z_log) == 248, "z_log");
_Static_assert(offsetof(zfsvfs_t, z_acl_type) == 256, "z_acl_type");
_Static_assert(offsetof(zfsvfs_t, z_acl_mode) == 260, "z_acl_mode");
_Static_assert(offsetof(zfsvfs_t, z_acl_inherit) == 264, "z_acl_inherit");
_Static_assert(offsetof(zfsvfs_t, z_case) == 268, "z_case");
_Static_assert(offsetof(zfsvfs_t, z_utf8) == 272, "z_utf8");
_Static_assert(offsetof(zfsvfs_t, z_norm) == 276, "z_norm");
_Static_assert(offsetof(zfsvfs_t, z_atime) == 280, "z_atime");
_Static_assert(offsetof(zfsvfs_t, z_unmounted) == 284, "z_unmounted");
_Static_assert(offsetof(zfsvfs_t, z_use_hold) == 288, "z_use_hold");
_Static_assert(offsetof(zfsvfs_t, z_teardown_lock) == 296, "z_teardown_lock");
_Static_assert(offsetof(zfsvfs_t, z_teardown_inactive_lock) == 392, "z_teardown_inactive_lock");
_Static_assert(offsetof(zfsvfs_t, z_all_znodes) == 488, "z_all_znodes");
_Static_assert(offsetof(zfsvfs_t, z_znodes_lock) == 512, "z_znodes_lock");
_Static_assert(offsetof(zfsvfs_t, z_ctldir) == 576, "z_ctldir");
_Static_assert(offsetof(zfsvfs_t, z_show_ctldir) == 584, "z_show_ctldir");
_Static_assert(offsetof(zfsvfs_t, z_issnap) == 588, "z_issnap");
_Static_assert(offsetof(zfsvfs_t, z_use_fuids) == 592, "z_use_fuids");
_Static_assert(offsetof(zfsvfs_t, z_replay) == 596, "z_replay");
_Static_assert(offsetof(zfsvfs_t, z_use_sa) == 600, "z_use_sa");
_Static_assert(offsetof(zfsvfs_t, z_xattr_sa) == 604, "z_xattr_sa");
_Static_assert(offsetof(zfsvfs_t, z_use_namecache) == 608, "z_use_namecache");
_Static_assert(offsetof(zfsvfs_t, z_longname) == 612, "z_longname");
_Static_assert(offsetof(zfsvfs_t, z_xattr) == 616, "z_xattr");
_Static_assert(offsetof(zfsvfs_t, z_version) == 624, "z_version");
_Static_assert(offsetof(zfsvfs_t, z_shares_dir) == 632, "z_shares_dir");
_Static_assert(offsetof(zfsvfs_t, z_kstat) == 640, "z_kstat");
_Static_assert(offsetof(zfsvfs_t, z_lock) == 864, "z_lock");
_Static_assert(offsetof(zfsvfs_t, z_userquota_obj) == 928, "z_userquota_obj");
_Static_assert(offsetof(zfsvfs_t, z_groupquota_obj) == 936, "z_groupquota_obj");
_Static_assert(offsetof(zfsvfs_t, z_userobjquota_obj) == 944, "z_userobjquota_obj");
_Static_assert(offsetof(zfsvfs_t, z_groupobjquota_obj) == 952, "z_groupobjquota_obj");
_Static_assert(offsetof(zfsvfs_t, z_projectquota_obj) == 960, "z_projectquota_obj");
_Static_assert(offsetof(zfsvfs_t, z_projectobjquota_obj) == 968, "z_projectobjquota_obj");
_Static_assert(offsetof(zfsvfs_t, z_defaultuserquota) == 976, "z_defaultuserquota");
_Static_assert(offsetof(zfsvfs_t, z_defaultgroupquota) == 984, "z_defaultgroupquota");
_Static_assert(offsetof(zfsvfs_t, z_defaultprojectquota) == 992, "z_defaultprojectquota");
_Static_assert(offsetof(zfsvfs_t, z_defaultuserobjquota) == 1000, "z_defaultuserobjquota");
_Static_assert(offsetof(zfsvfs_t, z_defaultgroupobjquota) == 1008, "z_defaultgroupobjquota");
_Static_assert(offsetof(zfsvfs_t, z_defaultprojectobjquota) == 1016, "z_defaultprojectobjquota");
_Static_assert(offsetof(zfsvfs_t, z_replay_eof) == 1024, "z_replay_eof");
_Static_assert(offsetof(zfsvfs_t, z_attr_table) == 1032, "z_attr_table");
_Static_assert(offsetof(zfsvfs_t, z_hold_mtx) == 1040, "z_hold_mtx");
_Static_assert(offsetof(zfsvfs_t, z_unlinked_drain_task) == 5136, "z_unlinked_drain_task");
_Static_assert(offsetof(znode_t, z_id) == 0, "z_id");
_Static_assert(offsetof(znode_t, z_lock) == 8, "z_lock");
_Static_assert(offsetof(znode_t, z_parent_lock) == 72, "z_parent_lock");
_Static_assert(offsetof(znode_t, z_name_lock) == 168, "z_name_lock");
_Static_assert(offsetof(znode_t, z_dirlocks) == 264, "z_dirlocks");
_Static_assert(offsetof(znode_t, z_rangelock) == 272, "z_rangelock");
_Static_assert(offsetof(znode_t, z_unlinked) == 384, "z_unlinked");
_Static_assert(offsetof(znode_t, z_atime_dirty) == 388, "z_atime_dirty");
_Static_assert(offsetof(znode_t, z_zn_prefetch) == 392, "z_zn_prefetch");
_Static_assert(offsetof(znode_t, z_is_sa) == 396, "z_is_sa");
_Static_assert(offsetof(znode_t, z_is_ctldir) == 400, "z_is_ctldir");
_Static_assert(offsetof(znode_t, z_suspended) == 404, "z_suspended");
_Static_assert(offsetof(znode_t, z_blksz) == 408, "z_blksz");
_Static_assert(offsetof(znode_t, z_seq) == 412, "z_seq");
_Static_assert(offsetof(znode_t, z_mapcnt) == 416, "z_mapcnt");
_Static_assert(offsetof(znode_t, z_dnodesize) == 424, "z_dnodesize");
_Static_assert(offsetof(znode_t, z_size) == 432, "z_size");
_Static_assert(offsetof(znode_t, z_pflags) == 440, "z_pflags");
_Static_assert(offsetof(znode_t, z_sync_cnt) == 448, "z_sync_cnt");
_Static_assert(offsetof(znode_t, z_mode) == 452, "z_mode");
_Static_assert(offsetof(znode_t, z_acl_lock) == 456, "z_acl_lock");
_Static_assert(offsetof(znode_t, z_acl_cached) == 520, "z_acl_cached");
_Static_assert(offsetof(znode_t, z_xattr_lock) == 528, "z_xattr_lock");
_Static_assert(offsetof(znode_t, z_xattr_cached) == 624, "z_xattr_cached");
_Static_assert(offsetof(znode_t, z_xattr_parent) == 632, "z_xattr_parent");
_Static_assert(offsetof(znode_t, z_projid) == 640, "z_projid");
_Static_assert(offsetof(znode_t, z_link_node) == 648, "z_link_node");
_Static_assert(offsetof(znode_t, z_sa_hdl) == 664, "z_sa_hdl");
_Static_assert(offsetof(znode_t, z_zfsvfs) == 672, "z_zfsvfs");
_Static_assert(offsetof(znode_t, z_vnode) == 680, "z_vnode");
_Static_assert(offsetof(znode_t, z_cached_symlink) == 688, "z_cached_symlink");
_Static_assert(offsetof(znode_t, z_uid) == 696, "z_uid");
_Static_assert(offsetof(znode_t, z_gid) == 704, "z_gid");
_Static_assert(offsetof(znode_t, z_gen) == 712, "z_gen");
_Static_assert(offsetof(znode_t, z_atime) == 720, "z_atime");
_Static_assert(offsetof(znode_t, z_links) == 736, "z_links");
_Static_assert(offsetof(zfs_locked_range_t, lr_offset) == 32, "lr_offset");
_Static_assert(offsetof(zfs_locked_range_t, lr_length) == 40, "lr_length");
_Static_assert(offsetof(zfs_locked_range_t, lr_type) == 52, "lr_type");
_Static_assert(offsetof(dmu_object_info_t, doi_data_block_size) == 0, "doi_data_block_size");
_Static_assert(offsetof(dmu_object_info_t, doi_type) == 8, "doi_type");
_Static_assert(offsetof(dmu_object_info_t, doi_bonus_type) == 12, "doi_bonus_type");
_Static_assert(offsetof(dmu_object_info_t, doi_bonus_size) == 16, "doi_bonus_size");
_Static_assert(sizeof (zfsvfs_t) == 5168, "zfsvfs_t");
_Static_assert(sizeof (znode_t) == 744, "znode_t");
_Static_assert(sizeof (zfs_locked_range_t) == 160, "zfs_locked_range_t");
_Static_assert(sizeof (dmu_object_info_t) == 64, "dmu_object_info_t");
_Static_assert(sizeof (kmutex_t) == 64, "kmutex_t");
_Static_assert(sizeof (krwlock_t) == 96, "krwlock_t");
_Static_assert(sizeof (zfs_teardown_lock_t) == 96, "zfs_teardown_lock_t");
_Static_assert(sizeof (list_t) == 24, "list_t");
_Static_assert(sizeof (list_node_t) == 16, "list_node_t");
_Static_assert(sizeof (avl_tree_t) == 32, "avl_tree_t");
_Static_assert(sizeof (dataset_kstats_t) == 224, "dataset_kstats_t");
_Static_assert(sizeof (zfs_rangelock_t) == 112, "zfs_rangelock_t");
_Static_assert(sizeof (sa_bulk_attr_t) == 40, "sa_bulk_attr_t");
_Static_assert(sizeof (struct vnode) == 48, "struct vnode");
_Static_assert(sizeof (struct mount) == 32, "struct mount");
_Static_assert(offsetof(sa_bulk_attr_t, sa_attr) == 18 &&
    offsetof(sa_bulk_attr_t, sa_addr) == 24, "sa_bulk_attr_t");
_Static_assert(offsetof(dataset_kstats_t, dk_zil_sums) == 48, "dk_zil_sums");
_Static_assert(offsetof(dmu_buf_t, db_object) == 0, "db_object");
_Static_assert(ZFS_PROP_RECORDSIZE == 12 && ZFS_PROP_ATIME == 17 && ZFS_PROP_EXEC == 19 &&
    ZFS_PROP_SETUID == 20 && ZFS_PROP_READONLY == 21 && ZFS_PROP_SNAPDIR == 23 &&
    ZFS_PROP_ACLMODE == 24 && ZFS_PROP_ACLINHERIT == 25 && ZFS_PROP_XATTR == 30 &&
    ZFS_PROP_VERSION == 33 && ZFS_PROP_UTF8ONLY == 34 && ZFS_PROP_NORMALIZE == 35 &&
    ZFS_PROP_CASE == 36 && ZFS_PROP_ACLTYPE == 72 && ZFS_PROP_LONGNAME == 99 &&
    ZFS_PROP_DEFAULTUSERQUOTA == 100 && ZFS_PROP_DEFAULTGROUPQUOTA == 101 &&
    ZFS_PROP_DEFAULTPROJECTQUOTA == 102 && ZFS_PROP_DEFAULTUSEROBJQUOTA == 103 &&
    ZFS_PROP_DEFAULTGROUPOBJQUOTA == 104 && ZFS_PROP_DEFAULTPROJECTOBJQUOTA == 105,
    "zfs_prop_t");
_Static_assert(ZFS_PROP_USERQUOTA == 1 && ZFS_PROP_GROUPQUOTA == 3 &&
    ZFS_PROP_USEROBJQUOTA == 5 && ZFS_PROP_GROUPOBJQUOTA == 7 &&
    ZFS_PROP_PROJECTQUOTA == 9 && ZFS_PROP_PROJECTOBJQUOTA == 11 &&
    ZFS_NUM_USERQUOTA_PROPS == 12, "zfs_userquota_prop_t");
_Static_assert(ZFS_XATTR_OFF == 0 && ZFS_XATTR_DIR == 1 && ZFS_XATTR_SA == 2 &&
    ZSB_XATTR == 1, "xattr");
_Static_assert(U8_TEXTPREP_TOUPPER == 2 && ZFS_CASE_INSENSITIVE == 1 &&
    ZFS_CASE_MIXED == 2, "case");
_Static_assert(SPA_OLD_MAXBLOCKSIZE == 131072 && SPA_MINBLOCKSIZE == 512 &&
    SPA_MINBLOCKSHIFT == 9 && ZFS_SNAPDIR_VISIBLE == 1, "sizes");
_Static_assert(RL_WRITER == 1 && RL_APPEND == 2 && ZIL_REPLAY_NEEDED == 1 &&
    DMU_OST_ZFS == 2 && DMU_OT_ZNODE == 17 && DMU_OT_SA == 44 &&
    MASTER_NODE_OBJ == 1, "objects");
_Static_assert(ZAP_MAXNAMELEN_NEW == 1024 && MAXNAMELEN == 256 && TXG_SIZE == 4 &&
    ZPL_VERSION_SA == 5 && sizeof (znode_phys_t) == 264 && SA_HDL_SHARED == 0,
    "limits");
_Static_assert(ZFS_XATTR == 0x1 && ZFS_PROJID == (1ULL << 47) &&
    ZFS_DEFAULT_PROJID == 0, "pflags");
_Static_assert(ZPL_ATIME == 0 && ZPL_MTIME == 1 && ZPL_CTIME == 2 && ZPL_CRTIME == 3 &&
    ZPL_GEN == 4 && ZPL_MODE == 5 && ZPL_SIZE == 6 && ZPL_PARENT == 7 && ZPL_LINKS == 8 &&
    ZPL_XATTR == 9 && ZPL_RDEV == 10 && ZPL_FLAGS == 11 && ZPL_UID == 12 &&
    ZPL_GID == 13 && ZPL_SYMLINK == 17 && ZPL_PROJID == 21 && ZPL_END == 22,
    "zpl_attr_t");
_Static_assert(sizeof (struct uio) == 56 && offsetof(struct uio, uio_offset) == 16 &&
    offsetof(struct uio, uio_resid) == 24 && offsetof(struct uio, uio_segflg) == 32 &&
    offsetof(struct uio, uio_rw) == 36 && offsetof(struct uio, uio_abyss) == 48 &&
    sizeof (iovec_t) == 16 && UIO_USERSPACE == 0 && UIO_SYSSPACE == 1 && UIO_NOCOPY == 2 &&
    UIO_READ == 0 && UIO_WRITE == 1, "struct uio (spl/src/uio.rs, zpl/sys.rs)");
_Static_assert(offsetof(struct uio, uio_iovcnt) == 8 &&
    offsetof(struct uio, uio_td) == 40, "struct uio (spl/src/uio.rs, zpl/sys.rs)");
_Static_assert(offsetof(zfs_uio_t, uio) == 0 &&
    sizeof (zfs_uio_t) == 40 && offsetof(zfs_uio_t, uio_soffset) == 8 &&
    offsetof(zfs_uio_t, uio_extflg) == 16 && offsetof(zfs_uio_t, uio_dio) == 24,
    "zfs_uio_t (zpl/sys.rs)");
_Static_assert(VREG == 1 && VDIR == 2 && VBLK == 3 && VCHR == 4 && VLNK == 5 &&
    VSOCK == 6 && VFIFO == 7, "vtype");
_Static_assert(offsetof(struct vnode, v_data) == 0 &&
    offsetof(struct vnode, v_type) == 8 && offsetof(struct vnode, v_opaque) == 16,
    "struct vnode");
_Static_assert(offsetof(struct mount, vfs_data) == 0 &&
    offsetof(struct mount, vfs_flag) == 8 && offsetof(struct mount, mnt_opaque) == 16 &&
    VFS_RDONLY == 0x1 && VFS_NOSETUID == 0x8, "struct mount");

/* The objset's pointer to its mounted file system, set under its lock. */
void
zfs_abyss_objset_set_user(objset_t *os, void *user)
{
	mutex_enter(&os->os_user_ptr_lock);
	dmu_objset_set_user(os, user);
	mutex_exit(&os->os_user_ptr_lock);
}

dsl_dir_t *
zfs_abyss_objset_dir(objset_t *os)
{
	return (os->os_dsl_dataset->ds_dir);
}

/*
 * The objset of a dataset a suspended file system owns, which a rollback or a receive may have
 * replaced (`zfs_resume_fs`, `zfs_end_fs`): the dataset is owned by `zfsvfs` and long held, as
 * the ioctl that suspended it left it.
 */
objset_t *
zfs_abyss_owned_objset(zfsvfs_t *zfsvfs, dsl_dataset_t *ds)
{
	objset_t *os;
	dsl_pool_t *dp = spa_get_dsl(dsl_dataset_get_spa(ds));

	VERIFY3P(ds->ds_owner, ==, zfsvfs);
	VERIFY(dsl_dataset_long_held(ds));
	dsl_pool_config_enter(dp, FTAG);
	VERIFY0(dmu_objset_from_ds(ds, &os));
	dsl_pool_config_exit(dp, FTAG);
	return (os);
}

/* A resumed file system's dataset takes part in waiting for activity again. */
void
zfs_abyss_activity_resumed(zfsvfs_t *zfsvfs)
{
	zfsvfs->z_os->os_dsl_dataset->ds_dir->dd_activity_cancelled = B_FALSE;
}

uint64_t
zfs_abyss_zil_header_flags(zilog_t *zilog)
{
	return (zilog->zl_header->zh_flags);
}

/*
 * The first record of a log to replay that this layer cannot replay yet, its type, or 0
 * (zil_parse over what zil_replay_log_record would replay): a TX_SETATTR asking for a project
 * identifier (sa_add_projid needs z_acl_cached), a create whose dnode is not one to
 * DNODE_MAX_SLOTS slots (dnode_hold_impl asserts on it), and a clone whose block size, range
 * or count of block pointers is not one zfs_log_clone_range writes (zfs_clone_range_replay
 * divides by the first and asserts the rest). zil_replay destroys the log however
 * its records end, so the mount is refused instead, the log kept.
 */
struct zfs_abyss_scan {
	uint64_t claim_txg;
	uint64_t replay_seq;
	boolean_t swap;
	boolean_t cloning;
	uint64_t found;
};

static int
zfs_abyss_scan_blk(zilog_t *zilog, const blkptr_t *bp, void *arg, uint64_t txg)
{
	(void) zilog, (void) bp, (void) arg, (void) txg;
	return (0);
}

static int
zfs_abyss_scan_lr(zilog_t *zilog, const lr_t *lr, void *arg, uint64_t txg)
{
	struct zfs_abyss_scan *sc = arg;
	uint64_t seq = lr->lrc_seq, ltxg = lr->lrc_txg, type = lr->lrc_txtype;
	uint64_t reclen = lr->lrc_reclen;

	(void) zilog, (void) txg;
	if (sc->swap) {
		seq = BSWAP_64(seq);
		ltxg = BSWAP_64(ltxg);
		type = BSWAP_64(type);
		reclen = BSWAP_64(reclen);
	}
	if (seq <= sc->replay_seq || ltxg < sc->claim_txg)
		return (0);
	type &= ~TX_CI;
	switch (type) {
	case TX_CREATE: case TX_MKDIR: case TX_MKXATTR: case TX_SYMLINK:
	case TX_CREATE_ACL: case TX_CREATE_ATTR: case TX_CREATE_ACL_ATTR:
	case TX_MKDIR_ACL: case TX_MKDIR_ATTR: case TX_MKDIR_ACL_ATTR: {
		uint64_t foid;

		if (reclen < sizeof (_lr_create_t))
			return (0);
		foid = ((const _lr_create_t *)lr)->lr_foid;
		if (sc->swap)
			foid = BSWAP_64(foid);
		if (LR_FOID_GET_SLOTS(foid) > DNODE_MAX_SLOTS) {
			sc->found = type;
			return (EINVAL);
		}
		return (0);
	}
	case TX_CLONE_RANGE: {
		const lr_clone_range_t *lc = (const lr_clone_range_t *)lr;
		uint64_t off, len, blksz, nbps;

		sc->found = type;
		/* An other-endian one's block pointers are not swapped by the replay. */
		if (!sc->cloning || sc->swap || reclen < sizeof (*lc))
			return (EINVAL);
		off = lc->lr_offset;
		len = lc->lr_length;
		blksz = lc->lr_blksz;
		nbps = lc->lr_nbps;
		if (blksz < SPA_MINBLOCKSIZE || blksz > SPA_MAXBLOCKSIZE ||
		    blksz % SPA_MINBLOCKSIZE != 0 || off % blksz != 0 || len == 0 ||
		    off >= MAXOFFSET_T || len > MAXOFFSET_T - off ||
		    nbps != (len - 1) / blksz + 1 ||
		    /* A block not a power of two is a file's only one. */
		    (!ISP2(blksz) && (off != 0 || nbps != 1)) ||
		    nbps > (reclen - sizeof (*lc)) / sizeof (blkptr_t))
			return (EINVAL);
		sc->found = 0;
		return (0);
	}
	case TX_SETATTR: {
		const lr_setattr_t *ls = (const lr_setattr_t *)lr;
		const lr_attr_t *la = (const lr_attr_t *)(ls + 1);
		uint64_t mask;
		uint32_t size, word;

		if (reclen < sizeof (*ls))
			return (0);
		mask = sc->swap ? BSWAP_64(ls->lr_mask) : ls->lr_mask;
		if ((mask & AT_XVATTR) == 0)
			return (0);
		if (sc->swap || reclen < sizeof (*ls) + sizeof (*la)) {
			/* An other-endian or short request: refused unread. */
			sc->found = type;
			return (EOPNOTSUPP);
		}
		size = la->lr_attr_masksize;
		if (XVA_INDEX(XAT_PROJID) >= size ||
		    reclen < sizeof (*ls) + sizeof (*la) +
		    sizeof (uint32_t) * XVA_INDEX(XAT_PROJID))
			return (0);
		word = (&la->lr_attr_bitmap)[XVA_INDEX(XAT_PROJID)];
		if (word & XVA_ATTRBIT(XAT_PROJID)) {
			sc->found = type;
			return (EOPNOTSUPP);
		}
		return (0);
	}
	default:
		return (0);
	}
}

uint64_t
zfs_abyss_zil_unreplayable(zilog_t *zilog)
{
	const zil_header_t *zh = zilog->zl_header;
	struct zfs_abyss_scan sc = {
		.claim_txg = zh->zh_claim_txg,
		.replay_seq = zh->zh_replay_seq,
		.swap = BP_SHOULD_BYTESWAP(&zh->zh_log),
		.cloning = spa_feature_is_enabled(zilog->zl_spa,
		    SPA_FEATURE_BLOCK_CLONING),
		.found = 0,
	};

	if ((zh->zh_flags & ZIL_REPLAY_NEEDED) == 0)
		return (0);
	(void) zil_parse(zilog, zfs_abyss_scan_blk, zfs_abyss_scan_lr, &sc,
	    zh->zh_claim_txg, B_TRUE);
	return (sc.found);
}

/*
 * A TX_CLONE_RANGE record replayed, if its file has blocks of the record's size, or one block
 * that can grow to it, as it had when the record was written. Otherwise dmu_brt_clone, which
 * takes the count of blocks from the file, would read past the record's block pointers. The
 * scan above checked the record in itself.
 */
static int
zfs_abyss_replay_clone(void *arg1, void *arg2, boolean_t byteswap)
{
	zfsvfs_t *zfsvfs = arg1;
	const lr_clone_range_t *lr = arg2;
	dmu_buf_impl_t *db;
	znode_t *zp;
	boolean_t fits;
	int error;

	if (byteswap)
		return (SET_ERROR(EINVAL));
	error = zfs_zget(zfsvfs, lr->lr_foid, &zp);
	if (error != 0)
		return (error == ENOENT ? 0 : error);
	db = (dmu_buf_impl_t *)sa_get_db(zp->z_sa_hdl);
	DB_DNODE_ENTER(db);
	fits = zp->z_blksz == lr->lr_blksz || (zp->z_blksz < lr->lr_blksz &&
	    zp->z_size <= zp->z_blksz && DB_DNODE(db)->dn_maxblkid == 0);
	DB_DNODE_EXIT(db);
	zrele(zp);
	if (!fits)
		return (SET_ERROR(EINVAL));
	return (zfs_replay_vector[TX_CLONE_RANGE](arg1, arg2, byteswap));
}

/* zil_replay with zfs_replay.c's functions, a clone's through the check above. */
boolean_t
zfs_abyss_zil_replay(objset_t *os, zfsvfs_t *zfsvfs)
{
	zil_replay_func_t *vector[TX_MAX_TYPE];
	int i;

	for (i = 0; i < TX_MAX_TYPE; i++)
		vector[i] = zfs_replay_vector[i];
	vector[TX_CLONE_RANGE] = zfs_abyss_replay_clone;
	return (zil_replay(os, zfsvfs, vector));
}

/*
 * Directory entries and links, for the file system layer (modules/zfs/src/zpl/dir.rs), as
 * FreeBSD's zfs_vnops_os.c and zfs_dir.c find them.
 */

/*
 * The object directory `dzp` names `name`: zfs_dirent_lookup's match type and
 * zfs_match_find's lookup. 0, or the ZAP's error (ENOENT for none). With `utf8`, a name that
 * is not UTF-8 is EILSEQ (zfs_lookup).
 */
int
zfs_abyss_dirlook(znode_t *dzp, const char *name, uint64_t *zoid)
{
	zfsvfs_t *zfsvfs = dzp->z_zfsvfs;
	matchtype_t mt = 0;
	int error = 0;

	if (zfsvfs->z_utf8 && u8_validate(name, strlen(name), NULL,
	    U8_VALIDATE_ENTIRE, &error) < 0)
		return (SET_ERROR(EILSEQ));
	if (dzp->z_unlinked)
		return (SET_ERROR(ENOENT));
	if (zfsvfs->z_norm != 0) {
		mt = MT_NORMALIZE;
		if (zfsvfs->z_case == ZFS_CASE_MIXED)
			mt |= MT_MATCH_CASE;
		error = zap_lookup_norm(zfsvfs->z_os, dzp->z_id, name, 8, 1,
		    zoid, mt, NULL, 0, NULL);
	} else {
		error = zap_lookup(zfsvfs->z_os, dzp->z_id, name, 8, 1, zoid);
	}
	*zoid = ZFS_DIRENT_OBJ(*zoid);
	return (error);
}

/*
 * zfs_readdir's walk from `offset`: `.` (0), `..` (1), `.zfs` (2, when shown), then the
 * directory's ZAP from a serialized cursor (above 3). `emit` gets each entry with the offset
 * after it, and returns nonzero to go on. 0 at the end or when `emit` stops; an error
 * otherwise.
 */
int
zfs_abyss_readdir(znode_t *zp, uint64_t offset, int show_ctldir,
    int (*emit)(void *, const char *, size_t, uint64_t, uint8_t, uint64_t),
    void *arg)
{
	zfsvfs_t *zfsvfs = zp->z_zfsvfs;
	objset_t *os = zfsvfs->z_os;
	zap_cursor_t zc;
	zap_attribute_t *zap;
	uint64_t parent, objnum;
	uint8_t type;
	int error;

	if ((error = sa_lookup(zp->z_sa_hdl, SA_ZPL_PARENT(zfsvfs), &parent,
	    sizeof (parent))) != 0)
		return (error);
	if (zp->z_unlinked)
		return (0);
	zap = zap_attribute_long_alloc();
	if (offset <= 3)
		zap_cursor_init(&zc, os, zp->z_id);
	else
		zap_cursor_init_serialized(&zc, os, zp->z_id, offset);
	for (;;) {
		if (offset == 0) {
			(void) strcpy(zap->za_name, ".");
			objnum = zp->z_id;
			type = DT_DIR;
		} else if (offset == 1) {
			(void) strcpy(zap->za_name, "..");
			objnum = parent;
			type = DT_DIR;
		} else if (offset == 2 && show_ctldir) {
			(void) strcpy(zap->za_name, ZFS_CTLDIR_NAME);
			objnum = ZFSCTL_INO_ROOT;
			type = DT_DIR;
		} else {
			if ((error = zap_cursor_retrieve(&zc, zap)) != 0) {
				if (error == ENOENT)
					error = 0;
				break;
			}
			if (zap->za_integer_length != 8 ||
			    zap->za_num_integers != 1) {
				cmn_err(CE_WARN, "zap_readdir: bad directory "
				    "entry, obj = %lld, offset = %lld\n",
				    (u_longlong_t)zp->z_id,
				    (u_longlong_t)offset);
				error = SET_ERROR(ENXIO);
				break;
			}
			objnum = ZFS_DIRENT_OBJ(zap->za_first_integer);
			type = ZFS_DIRENT_TYPE(zap->za_first_integer);
		}
		if (offset > 2 || (offset == 2 && !show_ctldir)) {
			zap_cursor_advance(&zc);
			offset = zap_cursor_serialize(&zc);
		} else {
			offset += 1;
		}
		if (zp->z_zn_prefetch)
			dmu_prefetch_dnode(os, objnum, ZIO_PRIORITY_SYNC_READ);
		if (!emit(arg, zap->za_name, strlen(zap->za_name), objnum, type,
		    offset))
			break;
	}
	/* A lookup turns prefetching on again (zfs_readdir's update). */
	zp->z_zn_prefetch = B_FALSE;
	zap_cursor_fini(&zc);
	zap_attribute_free(zap);
	ZFS_ACCESSTIME_STAMP(zfsvfs, zp);
	return (error);
}

/*
 * zfs_readlink into a kernel buffer: the link's bytes, at most `len`, and in `*done` how
 * many. An old-layout link (zfs_sa_readlink) is in its bonus buffer or its first block; one
 * whose size says more than that block holds is refused (EIO): the pool is damaged, and the
 * copy would read past the block.
 */
int
zfs_abyss_readlink(znode_t *zp, void *buf, size_t len, size_t *done)
{
	iovec_t iov = { .iov_base = buf, .iov_len = len };
	struct uio auio = { .uio_iov = &iov, .uio_iovcnt = 1,
	    .uio_offset = 0, .uio_resid = len, .uio_segflg = UIO_SYSSPACE,
	    .uio_rw = UIO_READ, .uio_td = NULL, .uio_abyss = NULL };
	zfs_uio_t uio;
	int error;

	zfs_uio_init(&uio, &auio);
	if (!zp->z_is_sa) {
		size_t n = MIN((size_t)zp->z_size, len);

		if (n + ZFS_OLD_ZNODE_PHYS_SIZE > sa_get_db(zp->z_sa_hdl)->db_size &&
		    n > zp->z_blksz) {
			*done = 0;
			return (SET_ERROR(EIO));
		}
	}
	if (zp->z_is_sa)
		error = sa_lookup_uio(zp->z_sa_hdl,
		    SA_ZPL_SYMLINK(zp->z_zfsvfs), &uio);
	else
		error = zfs_sa_readlink(zp, &uio);
	*done = len - zfs_uio_resid(&uio);
	ZFS_ACCESSTIME_STAMP(zp->z_zfsvfs, zp);
	return (error);
}

/* zfs_freebsd_pathconf's _PC_CLONE_BLKSIZE. */
uint64_t
zfs_abyss_clone_blksize(zfsvfs_t *zfsvfs)
{
	if (!zfs_bclone_enabled || !spa_feature_is_enabled(
	    dmu_objset_spa(zfsvfs->z_os), SPA_FEATURE_BLOCK_CLONING))
		return (0);
	return (dsl_dataset_feature_is_active(zfsvfs->z_os->os_dsl_dataset,
	    SPA_FEATURE_LARGE_BLOCKS) ? SPA_MAXBLOCKSIZE : SPA_OLD_MAXBLOCKSIZE);
}

/*
 * zfs_getpages for the pages from byte `start`, `len` bytes, whole pages, into `buf`: under
 * the range lock over the blocks they lie in (taken again if the block size changed
 * meanwhile), the file's bytes from the cache, zeros past its end. Pages wholly past the
 * end are refused (FreeBSD's VM_PAGER_BAD).
 *
 * FreeBSD tries the range lock first, and on failure lets the pages' busy go before waiting,
 * against update_pages, which holds the range lock and busies pages. Here the wait is taken
 * outright: update_pages skips a page being filled rather than wait for it, and a write only
 * grows a file, which waits for no page. A shrink under the range lock (zfs_freesp, docs/storage/zfs.md §8.4)
 * waits for busy pages, so it comes with FreeBSD's order (docs/storage/zfs.md §8.5, K5).
 */
int
zfs_abyss_getpages(znode_t *zp, uint64_t start, void *buf, uint64_t len)
{
	zfsvfs_t *zfsvfs = zp->z_zfsvfs;
	zfs_locked_range_t *lr;
	uint64_t end = start + len, size;
	uint_t blksz;
	int error;

	if ((error = zfs_enter_verify_zp(zfsvfs, zp, FTAG)) != 0)
		return (error);
	for (;;) {
		blksz = zp->z_blksz;
		/* A block size of nothing is a damaged pool's. */
		if (blksz == 0) {
			zfs_exit(zfsvfs, FTAG);
			return (SET_ERROR(EIO));
		}
		lr = zfs_rangelock_enter(&zp->z_rangelock, rounddown(start, blksz),
		    roundup(end, blksz) - rounddown(start, blksz), RL_READER);
		if (blksz == zp->z_blksz)
			break;
		zfs_rangelock_exit(lr);
	}
	size = zp->z_size;
	if (start >= size) {
		error = SET_ERROR(EFAULT);
	} else {
		uint64_t n = MIN(end, size) - start;

		/* The exact bytes: the DMU must not read past the last block. */
		error = dmu_read(zfsvfs->z_os, zp->z_id, start, n, buf,
		    DMU_READ_PREFETCH);
		if (error == 0)
			memset((char *)buf + n, 0, len - n);
	}
	zfs_rangelock_exit(lr);
	ZFS_ACCESSTIME_STAMP(zfsvfs, zp);
	zfs_exit(zfsvfs, FTAG);
	return (error);
}

/*
 * zfs_putpages for the pager: the pages of [off, off + len) (pagesz each) written in one
 * transaction under the blocks' range lock, each copied from the file's object then
 * (copy, which answers nonzero for a page no longer there: cut by a truncate or a hole's
 * punch meanwhile, and so not written), as FreeBSD's copies its busy pages under the lock, so
 * a write(2) that refreshed a page after the caller saw it dirty is not undone; the times
 * updated and the write logged, committed to the intent log too when commit asks (a
 * synchronous put) or the dataset is sync=always. What lies past the file's end is not
 * written. EDQUOT over a block quota and a transaction that could not be assigned leave the
 * pages dirty, as FreeBSD's leaves them.
 */
int
zfs_abyss_putpages(znode_t *zp, uint64_t off, uint64_t len, uint64_t pagesz, int commit,
    int (*copy)(void *, uint64_t, void *), void *arg)
{
	zfsvfs_t *zfsvfs = zp->z_zfsvfs;
	zfs_locked_range_t *lr;
	dmu_tx_t *tx;
	uint64_t lo_off, lo_len, size, at;
	uint_t blksz;
	boolean_t wrote = B_FALSE;
	void *page;
	int error = 0;

	/*
	 * Before the range lock and the transaction: a wait for memory under either would hold
	 * up the transaction group that frees it.
	 */
	page = kmem_alloc(pagesz, KM_SLEEP);
	if ((error = zfs_enter_verify_zp(zfsvfs, zp, FTAG)) != 0) {
		kmem_free(page, pagesz);
		return (error);
	}
	blksz = zp->z_blksz;
	/* A block size of nothing is a damaged pool's. */
	if (blksz == 0) {
		zfs_exit(zfsvfs, FTAG);
		kmem_free(page, pagesz);
		return (SET_ERROR(EIO));
	}
	lo_off = rounddown(off, blksz);
	lo_len = roundup(len + (off - lo_off), blksz);
	lr = zfs_rangelock_enter(&zp->z_rangelock, lo_off, lo_len, RL_WRITER);
	size = zp->z_size;
	if (len + off > size)
		len = size > off ? size - off : 0;
	commit = commit || zfsvfs->z_os->os_sync == ZFS_SYNC_ALWAYS;
	if (len == 0)
		goto out;
	if (zfs_id_overblockquota(zfsvfs, DMU_USERUSED_OBJECT, zp->z_uid) ||
	    zfs_id_overblockquota(zfsvfs, DMU_GROUPUSED_OBJECT, zp->z_gid) ||
	    (zp->z_projid != ZFS_DEFAULT_PROJID &&
	    zfs_id_overblockquota(zfsvfs, DMU_PROJECTUSED_OBJECT, zp->z_projid))) {
		error = SET_ERROR(EDQUOT);
		goto out;
	}
	tx = dmu_tx_create(zfsvfs->z_os);
	dmu_tx_hold_write(tx, zp->z_id, off, len);
	dmu_tx_hold_sa(tx, zp->z_sa_hdl, B_FALSE);
	zfs_sa_upgrade_txholds(tx, zp);
	error = dmu_tx_assign(tx, DMU_TX_WAIT);
	if (error != 0) {
		dmu_tx_abort(tx);
		goto out;
	}
	for (at = off; at < off + len; at += pagesz) {
		if (copy(arg, at / pagesz, page) != 0)
			continue;
		dmu_write(zfsvfs->z_os, zp->z_id, at, MIN(pagesz, off + len - at), page, tx,
		    DMU_READ_PREFETCH);
		wrote = B_TRUE;
	}
	if (wrote) {
		uint64_t mtime[2], ctime[2];
		sa_bulk_attr_t bulk[3];
		int count = 0;

		SA_ADD_BULK_ATTR(bulk, count, SA_ZPL_MTIME(zfsvfs), NULL, &mtime, 16);
		SA_ADD_BULK_ATTR(bulk, count, SA_ZPL_CTIME(zfsvfs), NULL, &ctime, 16);
		SA_ADD_BULK_ATTR(bulk, count, SA_ZPL_FLAGS(zfsvfs), NULL, &zp->z_pflags, 8);
		zfs_tstamp_update_setup(zp, CONTENT_MODIFIED, mtime, ctime);
		error = sa_bulk_update(zp->z_sa_hdl, bulk, count, tx);
		ASSERT0(error);
		/*
		 * FreeBSD's synchronous put keeps its pages busy until the log's callback; here
		 * the caller waits for the commit below instead, the same order.
		 */
		zfs_log_write(zfsvfs->z_log, tx, TX_WRITE, zp, off, len, commit, B_FALSE, NULL,
		    NULL);
	}
	dmu_tx_commit(tx);
out:
	zfs_rangelock_exit(lr);
	if (commit && error == 0)
		error = zil_commit(zfsvfs->z_log, zp->z_id);
	zfs_exit(zfsvfs, FTAG);
	kmem_free(page, pagesz);
	return (error);
}

/* mappedread's piece that has no resident page: from the cache, as zfs_read's own. */
int
zfs_abyss_read_dbuf(znode_t *zp, zfs_uio_t *uio, uint64_t n)
{
	return (dmu_read_uio_dbuf(sa_get_db(zp->z_sa_hdl), uio, n,
	    DMU_READ_PREFETCH));
}

/*
 * zfs_acl_node_read's data, for the layer's access checks (modules/zfs/src/zpl/acl.rs):
 * the znode's access list as stored, in a buffer of *sizep bytes the caller frees with
 * kmem_free, with its entry count and its version (zfs_znode_acl_version,
 * zfs_acl_znode_info). A system-attribute znode keeps it in DACL_ACES and DACL_COUNT; an old
 * one in its ZNODE_ACL attribute, inline or in an external object. Where FreeBSD VERIFYs
 * that a znode without its ZNODE_ACL attribute has become a system-attribute one, a damaged
 * pool answers EIO here.
 */
int
zfs_abyss_acl_read(znode_t *zp, void **datap, int *sizep, int *countp, int *versionp)
{
	zfsvfs_t *zfsvfs = zp->z_zfsvfs;
	zfs_acl_phys_t phys = { 0 };
	uint64_t count, bytes;
	void *data;
	int size, error;

	*datap = NULL;
	*sizep = 0;
	if (zp->z_is_sa) {
		*versionp = ZFS_ACL_VERSION_FUID;
		if ((error = sa_size(zp->z_sa_hdl, SA_ZPL_DACL_ACES(zfsvfs),
		    &size)) != 0)
			return (error);
		if ((error = sa_lookup(zp->z_sa_hdl, SA_ZPL_DACL_COUNT(zfsvfs),
		    &count, sizeof (count))) != 0)
			return (error);
		*countp = (int)count;
	} else {
		error = sa_lookup(zp->z_sa_hdl, SA_ZPL_ZNODE_ACL(zfsvfs), &phys,
		    sizeof (phys));
		if (error != 0)
			return (SET_ERROR(error == ENOENT ? EIO : error));
		*versionp = phys.z_acl_version;
		if (phys.z_acl_version == ZFS_ACL_VERSION_INITIAL) {
			bytes = (uint64_t)phys.z_acl_size * sizeof (ace_t);
			*countp = phys.z_acl_size;
		} else {
			bytes = phys.z_acl_size;
			*countp = phys.z_acl_count;
		}
		/*
		 * A damaged pool's size is not believed past the most a list holds (1024
		 * entries, Solaris's MAX_ACL_ENTRIES and more than FreeBSD's 254, each at most a
		 * zfs_object_ace_t), nor an inline list past its bytes.
		 */
		if (bytes > 1024 * sizeof (zfs_object_ace_t) ||
		    (phys.z_acl_extern_obj == 0 && bytes > sizeof (phys.z_ace_data)))
			return (SET_ERROR(EIO));
		size = (int)bytes;
	}
	if (size == 0)
		return (0);
	data = kmem_alloc(size, KM_SLEEP);
	if (!zp->z_is_sa) {
		if (phys.z_acl_extern_obj != 0)
			error = dmu_read(zfsvfs->z_os, phys.z_acl_extern_obj, 0,
			    size, data, DMU_READ_PREFETCH);
		else
			memcpy(data, phys.z_ace_data, size);
	} else {
		error = sa_lookup(zp->z_sa_hdl, SA_ZPL_DACL_ACES(zfsvfs), data,
		    size);
	}
	if (error != 0) {
		kmem_free(data, size);
		return (error == ECKSUM ? SET_ERROR(EIO) : error);
	}
	*datap = data;
	*sizep = size;
	return (0);
}

/* The C's numbers acl.rs uses. */
_Static_assert(ZFS_ACL_VERSION_INITIAL == 0 && ZFS_ACL_VERSION_FUID == 1 &&
    sizeof (ace_t) == 12 && sizeof (zfs_ace_hdr_t) == 8 && sizeof (zfs_ace_t) == 16 &&
    sizeof (zfs_object_ace_t) == 48 && offsetof(zfs_ace_t, z_fuid) == 8 &&
    offsetof(zfs_object_ace_t, z_ace.z_fuid) == 8 &&
    ACE_OWNER == 0x1000 && ACE_GROUP == 0x2000 && ACE_EVERYONE == 0x4000 &&
    ACE_IDENTIFIER_GROUP == 0x40 && ACE_TYPE_FLAGS == 0x7040 &&
    ACE_INHERIT_ONLY_ACE == 0x8 && ACE_ACCESS_ALLOWED_ACE_TYPE == 0 &&
    ACE_ACCESS_DENIED_ACE_TYPE == 1 && ACE_SYSTEM_AUDIT_ACE_TYPE == 2 &&
    ACE_SYSTEM_ALARM_ACE_TYPE == 3 && ACE_ACCESS_ALLOWED_OBJECT_ACE_TYPE == 5 &&
    ACE_SYSTEM_ALARM_OBJECT_ACE_TYPE == 8 && ZFS_XATTR == 0x1 &&
    ZFS_NO_EXECS_DENIED == 0x100 && ZFS_READONLY == 0x100000000ull &&
    ZFS_IMMUTABLE == 0x1000000000ull && ZFS_NOUNLINK == 0x2000000000ull &&
    ZFS_AV_QUARANTINED == 0x20000000000ull && V_ACE_MASK == 0x1 && V_APPEND == 0x2 &&
    VFS_RDONLY == 0x1 && sizeof (mode_t) == 2,
    "access lists (zpl/acl.rs)");

/* Frees what zfs_abyss_acl_read gave. */
void
zfs_abyss_acl_free(void *data, int size)
{
	kmem_free(data, size);
}

/* The time file systems stamp files with (vfs_timestamp), from the VFS (zpl/znode.rs). */
void zfs_abyss_vfs_timestamp(timestruc_t *);

/*
 * zfs_tstamp_update_setup_ext: the times flag names, now, into the znode's access time
 * and the caller's modification and change times, which a system-attribute update of the
 * same transaction writes when have_tx; an access time alone is written later
 * (z_atime_dirty).
 */
void
zfs_tstamp_update_setup_ext(znode_t *zp, uint_t flag, uint64_t mtime[2],
    uint64_t ctime[2], boolean_t have_tx)
{
	timestruc_t now;

	zfs_abyss_vfs_timestamp(&now);
	if (have_tx) {
		zp->z_atime_dirty = 0;
		zp->z_seq++;
	} else {
		zp->z_atime_dirty = 1;
	}
	if (flag & ATTR_ATIME)
		ZFS_TIME_ENCODE(&now, zp->z_atime);
	if (flag & ATTR_MTIME) {
		ZFS_TIME_ENCODE(&now, mtime);
		if (zp->z_zfsvfs->z_use_fuids)
			zp->z_pflags |= (ZFS_ARCHIVE | ZFS_AV_MODIFIED);
	}
	if (flag & ATTR_CTIME) {
		ZFS_TIME_ENCODE(&now, ctime);
		if (zp->z_zfsvfs->z_use_fuids)
			zp->z_pflags |= ZFS_ARCHIVE;
	}
}

void
zfs_tstamp_update_setup(znode_t *zp, uint_t flag, uint64_t mtime[2],
    uint64_t ctime[2])
{
	zfs_tstamp_update_setup_ext(zp, flag, mtime, ctime, B_TRUE);
}

/*
 * zfs_grow_blocksize: a file of one block grows its block to size, within the
 * transaction; the block size the object got is the znode's. A file of more than one block
 * keeps its size.
 */
void
zfs_grow_blocksize(znode_t *zp, uint64_t size, dmu_tx_t *tx)
{
	u_longlong_t dummy;
	int error;

	if (size <= zp->z_blksz)
		return;
	if (zp->z_blksz && zp->z_size > zp->z_blksz)
		return;
	error = dmu_object_set_blocksize(zp->z_zfsvfs->z_os, zp->z_id, size, 0, tx);
	if (error == ENOTSUP)
		return;
	ASSERT0(error);
	dmu_object_size_from_db(sa_get_db(zp->z_sa_hdl), &zp->z_blksz, &dummy);
}

boolean_t
zfs_is_readonly(zfsvfs_t *zfsvfs)
{
	return (!!(zfsvfs->z_vfs->vfs_flag & VFS_RDONLY));
}

/* update_pages' read of the file's bytes [off, off + len) into a resident page's. */
int
zfs_abyss_read_into(znode_t *zp, uint64_t off, uint64_t len, void *buf)
{
	return (dmu_read(zp->z_zfsvfs->z_os, zp->z_id, off, len, buf, DMU_READ_PREFETCH));
}

_Static_assert(O_APPEND == 0x0008 && O_SYNC == 0x0080 && O_DIRECT == 0x00010000,
    "zfs_write's open flags (zpl/sys.rs)");

/*
 * zfsvfs_setup's read-write mount, before the unlinked set's drain: the set's count into
 * the dataset's statistics, and the dataset's directory open to activity again.
 */
void
zfs_abyss_setup_rw(zfsvfs_t *zfsvfs)
{
	zap_stats_t zs;

	if (zap_get_stats(zfsvfs->z_os, zfsvfs->z_unlinkedobj, &zs) == 0)
		dataset_kstats_update_nunlinks_kstat(&zfsvfs->z_kstat, zs.zs_num_entries);
	zfsvfs->z_os->os_dsl_dataset->ds_dir->dd_activity_cancelled = B_FALSE;
}

/* zfs_create's and its kind's check of a new name: EILSEQ if the file system wants UTF-8. */
int
zfs_abyss_name_valid(zfsvfs_t *zfsvfs, const char *name)
{
	int error = 0;

	if (zfsvfs->z_utf8 && u8_validate(name, strlen(name), NULL,
	    U8_VALIDATE_ENTIRE, &error) < 0)
		return (SET_ERROR(EILSEQ));
	return (0);
}

/* Whether every change commits the intent log at once (`sync=always`). */
int
zfs_abyss_sync_always(zfsvfs_t *zfsvfs)
{
	return (zfsvfs->z_os->os_sync == ZFS_SYNC_ALWAYS);
}

/* zfs_link_create's name of ZAP_MAXNAMELEN or more: the dataset's longname feature active. */
void
zfs_abyss_activate_longname(zfsvfs_t *zfsvfs)
{
	dsl_dataset_t *ds = dmu_objset_ds(zfsvfs->z_os);

	ds->ds_feature_activation[SPA_FEATURE_LONGNAME] = (void *)B_TRUE;
}

/*
 * zfs_dropname: `name` taken out of the directory `dzp`, matched as zfs_dirent_lookup
 * matches it.
 */
int
zfs_abyss_dropname(znode_t *dzp, const char *name, dmu_tx_t *tx)
{
	zfsvfs_t *zfsvfs = dzp->z_zfsvfs;

	if (zfsvfs->z_norm) {
		matchtype_t mt = MT_NORMALIZE;

		if (zfsvfs->z_case == ZFS_CASE_MIXED)
			mt |= MT_MATCH_CASE;
		return (zap_remove_norm(zfsvfs->z_os, dzp->z_id, name, mt, tx));
	}
	return (zap_remove(zfsvfs->z_os, dzp->z_id, name, tx));
}

/* zfs_unlinked_add's entry: `obj` into the unlinked set, and the dataset's count. */
void
zfs_abyss_unlinked_add(zfsvfs_t *zfsvfs, uint64_t obj, dmu_tx_t *tx)
{
	VERIFY0(zap_add_int(zfsvfs->z_os, zfsvfs->z_unlinkedobj, obj, tx));
	dataset_kstats_update_nunlinks_kstat(&zfsvfs->z_kstat, 1);
}

/*
 * zfs_rmnode's: `obj` out of the unlinked set under the dataset directory's activity lock,
 * whose waiters (a destroy waiting for the set to empty) are woken when it is empty, and
 * the dataset's count of files freed.
 */
void
zfs_abyss_unlinked_remove(zfsvfs_t *zfsvfs, uint64_t obj, dmu_tx_t *tx)
{
	objset_t *os = zfsvfs->z_os;
	dsl_dir_t *dd = os->os_dsl_dataset->ds_dir;
	uint64_t count;

	mutex_enter(&dd->dd_activity_lock);
	VERIFY0(zap_remove_int(os, zfsvfs->z_unlinkedobj, obj, tx));
	if (zap_count(os, zfsvfs->z_unlinkedobj, &count) == 0 && count == 0)
		cv_broadcast(&dd->dd_activity_cv);
	mutex_exit(&dd->dd_activity_lock);
	dataset_kstats_update_nunlinked_kstat(&zfsvfs->z_kstat, 1);
}

/*
 * The entries of the ZAP object `obj`, in a cursor's order, as zfs_unlinked_drain and
 * zfs_purgedir walk them: `each` gets each one's name and first integer, and may remove
 * entries, which the cursor survives. The cursor's last error: ENOENT at the end.
 */
int
zfs_abyss_zap_each(objset_t *os, uint64_t obj,
    void (*each)(void *, const char *, uint64_t), void *arg, int strict)
{
	zap_cursor_t zc;
	zap_attribute_t *zap = zap_attribute_alloc();
	int error;

	for (zap_cursor_init(&zc, os, obj);
	    (error = zap_cursor_retrieve(&zc, zap)) == 0;
	    zap_cursor_advance(&zc)) {
		/* zfs_setattr_dir's check: an entry of one 64-bit integer, else ENXIO. */
		if (strict && (zap->za_integer_length != 8 || zap->za_num_integers != 1)) {
			error = SET_ERROR(ENXIO);
			break;
		}
		each(arg, zap->za_name, zap->za_first_integer);
	}
	zap_cursor_fini(&zc);
	zap_attribute_free(zap);
	return (error);
}

#include <sys/zfs_dir.h>
_Static_assert(ZEXISTS == 0x2 && ZRENAMING == 0x10 && TX_REMOVE == 5 && TX_RMDIR == 6 &&
    ZFS_NO_OBJECT == 0 && DMU_OT_PLAIN_FILE_CONTENTS == 19 && TX_RENAME == 8 &&
    ZFS_PROJINHERIT == 0x400000000000ull, "zfs_remove's constants (zpl/unlink.rs)");

#include <sys/xvattr.h>
_Static_assert(sizeof (xoptattr_t) == 88 && offsetof(xoptattr_t, xoa_archive) == 16 &&
    offsetof(xoptattr_t, xoa_av_scanstamp) == 27 && offsetof(xoptattr_t, xoa_reparse) == 59 &&
    offsetof(xoptattr_t, xoa_generation) == 64 && offsetof(xoptattr_t, xoa_offline) == 72 &&
    offsetof(xoptattr_t, xoa_projid) == 80 && sizeof (xvattr_t) == 280 &&
    offsetof(xvattr_t, xva_magic) == 152 && offsetof(xvattr_t, xva_rtnattrmapp) == 160 &&
    offsetof(xvattr_t, xva_reqattrmap) == 168 && offsetof(xvattr_t, xva_rtnattrmap) == 180 &&
    offsetof(xvattr_t, xva_xoptattrs) == 192 && XVA_MAGIC == 0x78766174 &&
    XVA_MAPSIZE == 3 && ATTR_XVATTR == AT_XVATTR, "xvattr_t (zpl/setattr.rs)");
_Static_assert(XAT_CREATETIME == 0x1 && XAT_ARCHIVE == 0x2 && XAT_SYSTEM == 0x4 &&
    XAT_READONLY == 0x8 && XAT_HIDDEN == 0x10 && XAT_NOUNLINK == 0x20 &&
    XAT_IMMUTABLE == 0x40 && XAT_APPENDONLY == 0x80 && XAT_NODUMP == 0x100 &&
    XAT_OPAQUE == 0x200 && XAT_AV_QUARANTINED == 0x400 && XAT_AV_MODIFIED == 0x800 &&
    XAT_AV_SCANSTAMP == 0x1000 && XAT_REPARSE == 0x2000 && XAT_OFFLINE == 0x8000 &&
    XAT_SPARSE == 0x10000 && XAT_PROJINHERIT == 0x20000 && XAT_PROJID == 0x40000,
    "the optional attributes' requests (zpl/setattr.rs)");
_Static_assert(ZFS_HIDDEN == 0x200000000ull && ZFS_SYSTEM == 0x400000000ull &&
    ZFS_ARCHIVE == 0x800000000ull && ZFS_APPENDONLY == 0x4000000000ull &&
    ZFS_NODUMP == 0x8000000000ull && ZFS_OPAQUE == 0x10000000000ull &&
    ZFS_REPARSE == 0x80000000000ull && ZFS_OFFLINE == 0x100000000000ull &&
    ZFS_SPARSE == 0x200000000000ull && ZFS_PROJID == 0x800000000000ull &&
    ZFS_IMMUTABLE == 0x1000000000ull && ZFS_NOUNLINK == 0x2000000000ull &&
    ZFS_READONLY == 0x100000000ull && ZFS_AV_QUARANTINED == 0x20000000000ull &&
    ZFS_AV_MODIFIED == 0x40000000000ull, "the optional attributes' flags (zpl/setattr.rs)");
_Static_assert(TX_SETATTR == 11 && TX_TRUNCATE == 10 && F_FREESP == 11 && RL_WRITER == 1 &&
    ATTR_NOACLCHECK == 0x20 && DMU_NEW_OBJECT == -1ULL && DMU_OBJECT_END == -1ULL &&
    offsetof(flock64_t, l_start) == 0 && offsetof(flock64_t, l_len) == 8 &&
    AT_NOSET == 0xb871, "zfs_setattr's constants (zpl/setattr.rs)");

_Static_assert(sizeof (vattr_t) == 152 && offsetof(vattr_t, va_mode) == 8 &&
    offsetof(vattr_t, va_uid) == 12 && offsetof(vattr_t, va_fsid) == 24 &&
    offsetof(vattr_t, va_atime) == 56 && offsetof(vattr_t, va_ctime) == 88 &&
    offsetof(vattr_t, va_rdev) == 120 && offsetof(vattr_t, va_nblocks) == 128 &&
    offsetof(vattr_t, va_fsflags) == 144, "vattr_t (zpl/dir.rs)");
_Static_assert(sizeof (sa_bulk_attr_t) == 40 && sizeof (zfs_acl_phys_t) == 88 &&
    ZFS_SA_BASE_ATTR_SIZE == 176 && DN_OLD_MAX_BONUSLEN == 320 &&
    DMU_OT_ACL == 33 && DMU_OT_SYSACL == 34 && DMU_OT_DIRECTORY_CONTENTS == 20 &&
    DMU_OT_PLAIN_FILE_CONTENTS == 19 && DMU_OT_OLDACL == 18 && TX_SYMLINK == 4 &&
    TX_LINK == 7 && STATE_CHANGED == 0x400 && CONTENT_MODIFIED == 0x600 &&
    ZPL_PAD == 14 && ZPL_ZNODE_ACL == 15 && ZPL_DACL_COUNT == 16 && ZPL_DACL_ACES == 19,
    "zfs_mknode's and zfs_aclset_common's constants (zpl/dir.rs, aclset.rs, sys.rs)");

/*
 * FreeBSD's IFTOVT (vfs_subr.c's iftovt_tab): the vnode type of a mode's file type, for
 * replay's zfs_init_vattr.
 */
vtype_t
spl_iftovt(mode_t mode)
{
	static const vtype_t tab[16] = {
		VNON, VFIFO, VCHR, VNON, VDIR, VNON, VBLK, VNON,
		VREG, VNON, VLNK, VNON, VSOCK, VNON, VNON, VNON
	};

	return (tab[(mode & 0170000) >> 12]);	/* S_IFMT */
}

/*
 * FreeBSD's ksid_lookupdomain and ksiddomain_rele (its spl's sys/sid.h): a domain of a pool's FUID
 * table, its name copied.
 */
ksiddomain_t *
ksid_lookupdomain(const char *dom)
{
	size_t len = strlen(dom);
	ksiddomain_t *kd = kmem_zalloc(sizeof (ksiddomain_t), KM_SLEEP);

	kd->kd_name = kmem_zalloc(len + 1, KM_SLEEP);
	memcpy(kd->kd_name, dom, len);
	return (kd);
}

void
ksiddomain_rele(ksiddomain_t *kd)
{
	kmem_free(kd->kd_name, strlen(kd->kd_name) + 1);
	kmem_free(kd, sizeof (ksiddomain_t));
}

/*
 * VOP_UNLOCK of the vnode a create returned (replay's zfs_replay_create): FreeBSD's create
 * returns it locked; this layer's returns it unlocked (the VFS locks a new vnode where it
 * takes it), so there is nothing to unlock. Nothing here calls vn_lock.
 */
void
zfs_vn_unlock(struct vnode *vp)
{
	(void) vp;
}

/*
 * `zfs upgrade` of a mounted file system, and a default quota's change (zfs_vfsops.c's
 * zfs_set_version and zfs_set_default_quota): the master node's entry updated in a
 * transaction, and the file system's own copy.
 */
int
zfs_set_version(zfsvfs_t *zfsvfs, uint64_t newvers)
{
	int error;
	objset_t *os = zfsvfs->z_os;
	dmu_tx_t *tx;

	if (newvers < ZPL_VERSION_INITIAL || newvers > ZPL_VERSION)
		return (SET_ERROR(EINVAL));
	if (newvers < zfsvfs->z_version)
		return (SET_ERROR(EINVAL));
	if (zfs_spa_version_map(newvers) > spa_version(dmu_objset_spa(os)))
		return (SET_ERROR(ENOTSUP));

	tx = dmu_tx_create(os);
	dmu_tx_hold_zap(tx, MASTER_NODE_OBJ, B_FALSE, ZPL_VERSION_STR);
	if (newvers >= ZPL_VERSION_SA && !zfsvfs->z_use_sa) {
		dmu_tx_hold_zap(tx, MASTER_NODE_OBJ, B_TRUE, ZFS_SA_ATTRS);
		dmu_tx_hold_zap(tx, DMU_NEW_OBJECT, FALSE, NULL);
	}
	error = dmu_tx_assign(tx, DMU_TX_WAIT);
	if (error) {
		dmu_tx_abort(tx);
		return (error);
	}
	error = zap_update(os, MASTER_NODE_OBJ, ZPL_VERSION_STR, 8, 1, &newvers, tx);
	if (error) {
		dmu_tx_commit(tx);
		return (error);
	}
	if (newvers >= ZPL_VERSION_SA && !zfsvfs->z_use_sa) {
		uint64_t sa_obj;

		sa_obj = zap_create(os, DMU_OT_SA_MASTER_NODE, DMU_OT_NONE, 0, tx);
		error = zap_add(os, MASTER_NODE_OBJ, ZFS_SA_ATTRS, 8, 1, &sa_obj, tx);
		ASSERT0(error);
		VERIFY0(sa_set_sa_object(os, sa_obj));
		sa_register_update_callback(os, zfs_sa_upgrade);
	}
	spa_history_log_internal_ds(dmu_objset_ds(os), "upgrade", tx,
	    "from %ju to %ju", (uintmax_t)zfsvfs->z_version, (uintmax_t)newvers);
	dmu_tx_commit(tx);

	zfsvfs->z_version = newvers;
	os->os_version = newvers;
	zfsvfs->z_use_fuids = USE_FUIDS(zfsvfs->z_version, zfsvfs->z_os);
	zfsvfs->z_use_sa = USE_SA(zfsvfs->z_version, zfsvfs->z_os);
	return (0);
}

int
zfs_set_default_quota(zfsvfs_t *zfsvfs, zfs_prop_t prop, uint64_t quota)
{
	int error;
	objset_t *os = zfsvfs->z_os;
	const char *propstr = zfs_prop_to_name(prop);
	dmu_tx_t *tx;

	tx = dmu_tx_create(os);
	dmu_tx_hold_zap(tx, MASTER_NODE_OBJ, B_FALSE, propstr);
	error = dmu_tx_assign(tx, DMU_TX_WAIT);
	if (error) {
		dmu_tx_abort(tx);
		return (error);
	}
	if (quota == 0) {
		error = zap_remove(os, MASTER_NODE_OBJ, propstr, tx);
		if (error == ENOENT)
			error = 0;
	} else {
		error = zap_update(os, MASTER_NODE_OBJ, propstr, 8, 1, &quota, tx);
	}
	if (error == 0) {
		switch (prop) {
		case ZFS_PROP_DEFAULTUSERQUOTA:
			zfsvfs->z_defaultuserquota = quota;
			break;
		case ZFS_PROP_DEFAULTGROUPQUOTA:
			zfsvfs->z_defaultgroupquota = quota;
			break;
		case ZFS_PROP_DEFAULTPROJECTQUOTA:
			zfsvfs->z_defaultprojectquota = quota;
			break;
		case ZFS_PROP_DEFAULTUSEROBJQUOTA:
			zfsvfs->z_defaultuserobjquota = quota;
			break;
		case ZFS_PROP_DEFAULTGROUPOBJQUOTA:
			zfsvfs->z_defaultgroupobjquota = quota;
			break;
		case ZFS_PROP_DEFAULTPROJECTOBJQUOTA:
			zfsvfs->z_defaultprojectobjquota = quota;
			break;
		default:
			break;
		}
	}
	dmu_tx_commit(tx);
	return (error);
}

/*
 * The access list as `sa_add_projid` needs it (`zfs_acl_node_read`, `zfs_acl_data_locator`): the
 * file's list in its on-disk form, kept in `z_acl_cached` for the call and let go by
 * `zfs_abyss_acl_cached_free` after it. Only the current (FUID) list format is read: one in the
 * first version is refused, not converted (`zfs_acl_xform`).
 */
void
zfs_acl_data_locator(void **dataptr, uint32_t *length, uint32_t buflen,
    boolean_t start, void *userdata)
{
	zfs_acl_locator_cb_t *cb = (zfs_acl_locator_cb_t *)userdata;

	(void) buflen;
	if (start)
		cb->cb_acl_node = list_head(&cb->cb_aclp->z_acl);
	else
		cb->cb_acl_node = list_next(&cb->cb_aclp->z_acl, cb->cb_acl_node);
	ASSERT3P(cb->cb_acl_node, !=, NULL);
	*dataptr = cb->cb_acl_node->z_acldata;
	*length = cb->cb_acl_node->z_size;
}

int
zfs_acl_node_read(znode_t *zp, boolean_t have_lock, zfs_acl_t **aclpp,
    boolean_t will_modify)
{
	zfsvfs_t *zfsvfs = zp->z_zfsvfs;
	zfs_acl_t *aclp;
	zfs_acl_node_t *aclnode;
	zfs_acl_phys_t znode_acl;
	int aclsize = 0, error;
	uint64_t acl_count = 0;

	(void) have_lock;
	if (zp->z_acl_cached && !will_modify) {
		*aclpp = zp->z_acl_cached;
		return (0);
	}
	if (zp->z_is_sa) {
		if ((error = sa_size(zp->z_sa_hdl, SA_ZPL_DACL_ACES(zfsvfs),
		    &aclsize)) != 0)
			return (error);
		if ((error = sa_lookup(zp->z_sa_hdl, SA_ZPL_DACL_COUNT(zfsvfs),
		    &acl_count, sizeof (acl_count))) != 0)
			return (error);
	} else {
		if ((error = sa_lookup(zp->z_sa_hdl, SA_ZPL_ZNODE_ACL(zfsvfs),
		    &znode_acl, sizeof (znode_acl))) != 0)
			return (error);
		if (znode_acl.z_acl_version != ZFS_ACL_VERSION_FUID)
			return (SET_ERROR(EOPNOTSUPP));
		/* A damaged pool's size is not believed, as in zfs_abyss_acl_read. */
		if (znode_acl.z_acl_size > 1024 * sizeof (zfs_object_ace_t) ||
		    (znode_acl.z_acl_extern_obj == 0 &&
		    znode_acl.z_acl_size > sizeof (znode_acl.z_ace_data)))
			return (SET_ERROR(EIO));
		aclsize = (int)znode_acl.z_acl_size;
		acl_count = znode_acl.z_acl_count;
	}
	aclp = kmem_zalloc(sizeof (zfs_acl_t), KM_SLEEP);
	list_create(&aclp->z_acl, sizeof (zfs_acl_node_t),
	    offsetof(zfs_acl_node_t, z_next));
	aclp->z_version = ZFS_ACL_VERSION_FUID;
	aclp->z_acl_count = acl_count;
	aclp->z_acl_bytes = aclsize;
	aclnode = kmem_zalloc(sizeof (zfs_acl_node_t), KM_SLEEP);
	if (aclsize != 0) {
		aclnode->z_acldata = kmem_zalloc(aclsize, KM_SLEEP);
		aclnode->z_allocdata = aclnode->z_acldata;
		aclnode->z_allocsize = aclsize;
	}
	aclnode->z_size = aclsize;
	aclnode->z_ace_count = acl_count;
	if (!zp->z_is_sa) {
		if (znode_acl.z_acl_extern_obj) {
			error = dmu_read(zfsvfs->z_os, znode_acl.z_acl_extern_obj, 0,
			    aclnode->z_size, aclnode->z_acldata, DMU_READ_PREFETCH);
		} else {
			memcpy(aclnode->z_acldata, znode_acl.z_ace_data, aclnode->z_size);
		}
	} else {
		error = sa_lookup(zp->z_sa_hdl, SA_ZPL_DACL_ACES(zfsvfs),
		    aclnode->z_acldata, aclnode->z_size);
	}
	if (error != 0) {
		list_destroy(&aclp->z_acl);
		kmem_free(aclp, sizeof (zfs_acl_t));
		if (aclnode->z_allocsize)
			kmem_free(aclnode->z_allocdata, aclnode->z_allocsize);
		kmem_free(aclnode, sizeof (zfs_acl_node_t));
		return (error == ECKSUM ? SET_ERROR(EIO) : error);
	}
	list_insert_head(&aclp->z_acl, aclnode);
	*aclpp = aclp;
	if (!will_modify)
		zp->z_acl_cached = aclp;
	return (0);
}

/* The list `zfs_acl_node_read` kept for `sa_add_projid`, let go. */
void
zfs_abyss_acl_cached_free(znode_t *zp)
{
	zfs_acl_t *aclp = zp->z_acl_cached;
	zfs_acl_node_t *aclnode;

	zp->z_acl_cached = NULL;
	if (aclp == NULL)
		return;
	while ((aclnode = list_remove_head(&aclp->z_acl)) != NULL) {
		if (aclnode->z_allocsize)
			kmem_free(aclnode->z_allocdata, aclnode->z_allocsize);
		kmem_free(aclnode, sizeof (zfs_acl_node_t));
	}
	list_destroy(&aclp->z_acl);
	kmem_free(aclp, sizeof (zfs_acl_t));
}

/*
 * What `.zfs` shows of a dataset's snapshots (zfs_ctldir.c): the next snapshot's name and
 * object number from a cookie (`zfsctl_snapdir_readdir`), a snapshot's object number by name
 * (`zfsctl_snapshot_lookup`), the number of snapshots (`zfsctl_snapdir_getattr`) and the
 * time of the last change to their names (`dmu_objset_snap_cmtime`). The pool's configuration
 * is held across each, as the C asks.
 */
int
zfs_abyss_snap_next(objset_t *os, char *name, size_t namelen, uint64_t *idp,
    uint64_t *offp)
{
	int error;

	dsl_pool_config_enter(dmu_objset_pool(os), FTAG);
	error = dmu_snapshot_list_next(os, namelen, name, idp, offp, NULL);
	dsl_pool_config_exit(dmu_objset_pool(os), FTAG);
	return (error);
}

int
zfs_abyss_snap_lookup(objset_t *os, const char *name, uint64_t *idp)
{
	int error;

	dsl_pool_config_enter(dmu_objset_pool(os), FTAG);
	error = dsl_dataset_snap_lookup(dmu_objset_ds(os), name, idp);
	dsl_pool_config_exit(dmu_objset_pool(os), FTAG);
	return (error);
}

uint64_t
zfs_abyss_snap_count(objset_t *os)
{
	dsl_dataset_t *ds = dmu_objset_ds(os);
	uint64_t count = 0;

	dsl_pool_config_enter(dmu_objset_pool(os), FTAG);
	if (dsl_dataset_phys(ds)->ds_snapnames_zapobj != 0)
		(void) zap_count(ds->ds_dir->dd_pool->dp_meta_objset,
		    dsl_dataset_phys(ds)->ds_snapnames_zapobj, &count);
	dsl_pool_config_exit(dmu_objset_pool(os), FTAG);
	return (count);
}

void
zfs_abyss_snap_cmtime(objset_t *os, uint64_t *sec, uint64_t *nsec)
{
	inode_timespec_t t = dmu_objset_snap_cmtime(os);

	*sec = t.tv_sec;
	*nsec = t.tv_nsec;
}

/* The root directory's creation time, which `.zfs` shows as its own. */
int
zfs_abyss_root_crtime(zfsvfs_t *zfsvfs, uint64_t *sec, uint64_t *nsec)
{
	sa_handle_t *hdl;
	uint64_t crtime[2];
	int error;

	error = sa_handle_get(zfsvfs->z_os, zfsvfs->z_root, NULL, SA_HDL_PRIVATE,
	    &hdl);
	if (error != 0)
		return (error);
	error = sa_lookup(hdl, SA_ZPL_CRTIME(zfsvfs), crtime, sizeof (crtime));
	sa_handle_destroy(hdl);
	if (error == 0) {
		*sec = crtime[0];
		*nsec = crtime[1];
	}
	return (error);
}

/* A snapshot's mount never syncs (`zfs_domount`). */
void
zfs_abyss_objset_nosync(objset_t *os)
{
	os->os_sync = ZFS_SYNC_DISABLED;
}

/*
 * The control requests of the system's own (zfs_ioctl_os.c): `zfs jail` and `zfs unjail`.
 * `nextboot` is Release 2's, and is left out.
 */
static int
zfs_ioc_jail(zfs_cmd_t *zc)
{
	return (zone_dataset_attach(CRED(), zc->zc_name, (int)zc->zc_zoneid));
}

static int
zfs_ioc_unjail(zfs_cmd_t *zc)
{
	return (zone_dataset_detach(CRED(), zc->zc_name, (int)zc->zc_zoneid));
}

void
zfs_ioctl_init_os(void)
{
	zfs_ioctl_register_dataset_nolog(ZFS_IOC_JAIL, zfs_ioc_jail,
	    zfs_secpolicy_config, POOL_CHECK_NONE);
	zfs_ioctl_register_dataset_nolog(ZFS_IOC_UNJAIL, zfs_ioc_unjail,
	    zfs_secpolicy_config, POOL_CHECK_NONE);
}
