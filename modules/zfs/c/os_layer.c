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
#include <sys/kstat.h>
#include <sys/procfs_list.h>
#include <sys/zfs_quota.h>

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
