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
#include <sys/kstat.h>
#include <sys/procfs_list.h>
#include <sys/zfs_quota.h>
#include <sys/zfs_ioctl.h>
#include <sys/zfs_vfsops.h>
#include <sys/zfs_ioctl_impl.h>
#include <sys/zfs_ioctl_compat.h>
#include <contrib/zlib/zlib.h>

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
#else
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
    uint64_t *);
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
 * Encryption comes in stage Z3. A command that asks for it is refused where its
 * parameters are read: later the portable code cannot fail, and asserts that a
 * key can be made. The linker sends the portable code's calls here (--wrap).
 */
int __real_dsl_crypto_params_create_nvlist(dcp_cmd_t, nvlist_t *, nvlist_t *,
    dsl_crypto_params_t **);
int __wrap_dsl_crypto_params_create_nvlist(dcp_cmd_t, nvlist_t *, nvlist_t *,
    dsl_crypto_params_t **);

int
__wrap_dsl_crypto_params_create_nvlist(dcp_cmd_t cmd, nvlist_t *props,
    nvlist_t *crypto_args, dsl_crypto_params_t **dcp_out)
{
	uint64_t crypt = ZIO_CRYPT_OFF;

	if (props != NULL)
		(void) nvlist_lookup_uint64(props,
		    zfs_prop_to_name(ZFS_PROP_ENCRYPTION), &crypt);
	if (crypt != ZIO_CRYPT_OFF && crypt != ZIO_CRYPT_INHERIT)
		return (SET_ERROR(EOPNOTSUPP));
	if (crypto_args != NULL && !nvlist_empty(crypto_args))
		return (SET_ERROR(EOPNOTSUPP));
	return (__real_dsl_crypto_params_create_nvlist(cmd, props, crypto_args,
	    dcp_out));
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

/*
 * A raw stream carries an encrypted data set's blocks as they are on disk,
 * which needs the encryption code of stage Z3: without it a receive panics in
 * the sync thread and a send writes a stream with no keys' data. Both are
 * refused, whatever the data set (--wrap).
 */
int __real_dmu_recv_begin(const char *, const char *, dmu_replay_record_t *,
    boolean_t, boolean_t, boolean_t, nvlist_t *, nvlist_t *, const char *,
    dmu_recv_cookie_t *, zfs_file_t *, offset_t *);
int __wrap_dmu_recv_begin(const char *, const char *, dmu_replay_record_t *,
    boolean_t, boolean_t, boolean_t, nvlist_t *, nvlist_t *, const char *,
    dmu_recv_cookie_t *, zfs_file_t *, offset_t *);
int __real_dmu_send(const char *, const char *, boolean_t, boolean_t,
    boolean_t, boolean_t, boolean_t, uint64_t, uint64_t, const char *, int,
    offset_t *, dmu_send_outparams_t *);
int __wrap_dmu_send(const char *, const char *, boolean_t, boolean_t,
    boolean_t, boolean_t, boolean_t, uint64_t, uint64_t, const char *, int,
    offset_t *, dmu_send_outparams_t *);
int __real_dmu_send_obj(const char *, uint64_t, uint64_t, boolean_t,
    boolean_t, boolean_t, boolean_t, boolean_t, int, offset_t *,
    dmu_send_outparams_t *);
int __wrap_dmu_send_obj(const char *, uint64_t, uint64_t, boolean_t,
    boolean_t, boolean_t, boolean_t, boolean_t, int, offset_t *,
    dmu_send_outparams_t *);

int
__wrap_dmu_recv_begin(const char *tofs, const char *tosnap,
    dmu_replay_record_t *begin, boolean_t force, boolean_t heal,
    boolean_t resumable, nvlist_t *localprops, nvlist_t *hidden_args,
    const char *origin, dmu_recv_cookie_t *drc, zfs_file_t *fp,
    offset_t *voffp)
{
	uint64_t version = begin->drr_u.drr_begin.drr_versioninfo;

	/* A stream made on a machine of the other byte order. */
	if (begin->drr_u.drr_begin.drr_magic == BSWAP_64(DMU_BACKUP_MAGIC))
		version = BSWAP_64(version);
	if (DMU_GET_FEATUREFLAGS(version) & DMU_BACKUP_FEATURE_RAW)
		return (SET_ERROR(EOPNOTSUPP));
	return (__real_dmu_recv_begin(tofs, tosnap, begin, force, heal,
	    resumable, localprops, hidden_args, origin, drc, fp, voffp));
}

int
__wrap_dmu_send(const char *tosnap, const char *fromsnap, boolean_t embedok,
    boolean_t large_block_ok, boolean_t compressok, boolean_t rawok,
    boolean_t savedok, uint64_t resumeobj, uint64_t resumeoff,
    const char *redactbook, int outfd, offset_t *off,
    dmu_send_outparams_t *dsop)
{
	if (rawok)
		return (SET_ERROR(EOPNOTSUPP));
	return (__real_dmu_send(tosnap, fromsnap, embedok, large_block_ok,
	    compressok, rawok, savedok, resumeobj, resumeoff, redactbook,
	    outfd, off, dsop));
}

int
__wrap_dmu_send_obj(const char *pool, uint64_t tosnap, uint64_t fromsnap,
    boolean_t embedok, boolean_t large_block_ok, boolean_t compressok,
    boolean_t rawok, boolean_t savedok, int outfd, offset_t *off,
    dmu_send_outparams_t *dsop)
{
	if (rawok)
		return (SET_ERROR(EOPNOTSUPP));
	return (__real_dmu_send_obj(pool, tosnap, fromsnap, embedok,
	    large_block_ok, compressok, rawok, savedok, outfd, off, dsop));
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
_Static_assert(ZFS_OLD_ZNODE_PHYS_SIZE == 0x108 && DNODE_MIN_SIZE == 512 &&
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
