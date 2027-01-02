// SPDX-License-Identifier: BSD-2-Clause
//! What the kernel exports to modules (docs/drivers/modules.md §5.3, docs/drivers/modules.md §4).
//!
//! The whole-program optimizer deletes or inlines most functions a module imports, so they are
//! named here, or in their own crate's `exports` where they are private to it. `cargo xtask`
//! links the modules, fails the build on an import the kernel does not have, and writes the
//! export table below, which holds what the modules of this build import.

use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};

/// Bytes for the export table. `cargo xtask` overwrites them in the linked image; an image it
/// did not process has no table. The compiler sees only the zeros: whatever reads the table takes
/// it through `black_box`.
const TABLE: usize = 64 * 1024;

#[used]
#[unsafe(link_section = ".abyss_exports")]
static EXPORTS: [u8; TABLE] = [0; TABLE];

/// The run-time address of the kernel's export `name`, from the table `cargo xtask` wrote.
pub(crate) fn lookup(name: &[u8]) -> Option<u64> {
    // Through `black_box`: the compiler knows only the zeros the table was built with.
    let table = export::Table::new(core::hint::black_box(&EXPORTS))?;
    table
        .lookup(name)
        .map(|at| at.wrapping_add(crate::boot::info().kernel.slide))
}

/// Keeps everything modules may import. A table nothing reaches is discarded by the linker.
pub(crate) fn keep() {
    export::keep!(
        bus::driver::AttachCx::clock,
        bus::driver::AttachCx::dma_tag,
        bus::driver::AttachCx::dma_tag_pass_through,
        bus::driver::AttachCx::irq,
        bus::driver::AttachCx::mmio_bytes,
        bus::driver::AttachCx::mmio_bytes_at,
        bus::driver::AttachCx::mmio_bytes_shared,
        bus::driver::AttachCx::power_domain,
        bus::driver::AttachCx::power_sequence,
        bus::driver::AttachCx::reset,
        bus::driver::Ledger::outstanding,
        bus::driver::StopCx::still_running,
        bus::gpio::GpioPins::release,
        bus::manager::Manager::delay_us,
        bus::manager::Manager::iommu_context,
        bus::manager::Manager::log,
        bus::manager::Manager::sleep_ms,
        bus::manager::Manager::sysctl,
        bus::manager::Manager::wait_timeout,
        bus::provider::ClockHandle::enable,
        bus::provider::ClockHandle::rate,
        bus::provider::PowerVote::set,
        bus::provider::ResetHandle::pulse,
        drm::card::Card::unregister,
        drm::driver::IoctlCx::copy_in,
        drm::driver::IoctlCx::copy_out,
        drm::driver::IoctlCx::crtc_place,
        drm::driver::IoctlCx::export_sync_file,
        drm::driver::IoctlCx::gem,
        drm::driver::IoctlCx::name_gem,
        drm::driver::IoctlCx::unnamed_run_gem,
        drm::driver::IoctlCx::import_sync_file,
        drm::driver::IoctlCx::is_superuser,
        drm::driver::IoctlCx::may_prioritize,
        drm::driver::IoctlCx::map_gem,
        drm::driver::IoctlCx::new_gem,
        drm::driver::IoctlCx::new_tagged_gem,
        drm::driver::IoctlCx::system_memory,
        drm::driver::IoctlCx::syncobj,
        drm::gem::Gem::phys_pages,
        drm::syncobj::SyncObj::add_point,
        drm::syncobj::SyncObj::fence,
        drm::syncobj::SyncObj::find,
        drm::syncobj::SyncObj::set,
        irq::Installed::drain,
        // The tables of devices that walk their own, which only modules build.
        pt::indirect::map,
        pt::indirect::unmap,
        pt::indirect::walk,
        irq::Installed::remove,
        sysctl::Tree::add_node,
        sysctl::Tree::add_value,
        sysctl::Tree::add_writable,
        sysctl::Tree::child,
        sysctl::Tree::remove,
        sysctl::Tree::remove_and_prune,
        sysctl::Value::int,
        sysctl::Value::text,
        bus::DevNode::publish,
        security::Cred::priv_check,
        bus::manager::manager,
        drm::card::register,
        drm::page_object,
        drm::wait_interruptible,
        irq::install,
        sched::now_ns,
        sched::yield_now,
        sched::let_run,
        core::ptr::drop_in_place::<Arc<bus::gpio::GpioSource>>,
        core::ptr::drop_in_place::<Arc<bus::provider::ClockSource>>,
        core::ptr::drop_in_place::<Arc<bus::provider::DomainSource>>,
        core::ptr::drop_in_place::<Arc<bus::provider::ResetSource>>,
        core::ptr::drop_in_place::<Arc<drm::card::Card>>,
        core::ptr::drop_in_place::<Arc<drm::gem::Gem>>,
        core::ptr::drop_in_place::<Arc<drm::syncobj::SyncObj>>,
        core::ptr::drop_in_place::<Arc<vm::object::Object>>,
        Vec::<(u32, u32)>::push,
        Vec::<(u64, u64)>::push,
        Vec::<Vec<u8>>::push,
        abyss_module_alloc,
        abyss_module_dealloc,
        abyss_alloc_wait,
        abyss_alloc_contiguous,
        abyss_page_counts,
        abyss_free_target,
        abyss_lowmem_register,
        abyss_lowmem_deregister,
        abyss_lowmem_poke,
        abyss_is_page_daemon,
        abyss_getpid,
        abyss_umask,
        abyss_sleep,
        abyss_sleep_deferring,
        abyss_console_write,
        crate::fs::kfile::abyss_file_open,
        crate::fs::kfile::abyss_file_get,
        crate::fs::kfile::abyss_file_close,
        crate::fs::kfile::abyss_file_read,
        crate::fs::kfile::abyss_file_write,
        crate::fs::kfile::abyss_file_offset,
        crate::fs::kfile::abyss_file_stat,
        crate::fs::kfile::abyss_file_device,
        crate::fs::kfile::abyss_file_sync,
        crate::fs::kfile::abyss_file_deallocate,
        crate::fs::kfile::abyss_file_unlink,
        abyss_random_fill,
        abyss_copyin,
        abyss_copyout,
        abyss_copyinstr,
        abyss_current_cred,
        abyss_jail_find,
        abyss_cred_retain,
        abyss_cred_release,
        abyss_root_cred,
        abyss_getenv,
        abyss_with_sysctls,
        abyss_hostid,
        abyss_curvnet,
        abyss_securelevel_gt,
    );
    // What pf.ko uses of the network stack (docs/net/pf.md §3).
    export::keep!(
        mbuf::Packet::copy,
        mbuf::Packet::prepend,
        mbuf::Packet::for_output,
        mbuf::Chain::extend_from_slice,
        mbuf::Chain::append,
        mbuf::Chain::split_off,
        mbuf::Chain::trim_front,
        mbuf::Chain::copy_in,
        mbuf::Chain::copy_out,
        net::announce::NetLock::view,
        net::genl::register,
        net::genl::Registration::withdraw,
        net::genl::Request::attribute,
        net::genl::Request::byte,
        net::genl::Request::name,
        net::genl::Request::nth,
        net::genl::Request::number,
        net::genl::Request::reply,
        net::genl::Request::part,
        net::genl::Request::end,
        net::netlink::Msg::attr,
        net::netlink::Msg::end_nest,
        net::netlink::Msg::finish,
        net::netlink::Msg::nest,
        net::netlink::Msg::string,
        net::netlink::Msg::u32,
        net::netlink::Msg::u8,
        inet::accf::attach,
        inet::accf::detach,
        net::pflog::attach,
        net::pflog::detach,
        net::pflog::Logs::is_read,
        net::pflog::Logs::tell,
        net::pfil::Pfil::add,
        net::pfil::Pfil::remove,
        net::log,
        net::pfil::answer,
        net::pfil::carry,
        net::pfil::is_whole,
        net::pfil::may_tell,
        net::pfil::owner,
        net::numfibs,
        net::realtime,
        net::uptime,
        net::view::defer,
        net::view::enter,
        net::view::View::by_index,
        net::view::View::loif,
        net::view::View::route_in,
        net::view::reclaim,
        net::Vnet::each_interface,
        net::Vnet::is_alive,
        net::Vnet::weak,
        core::ptr::drop_in_place::<Vec<u8>>,
    );
    // What the GPU modules use that the others above do not.
    export::keep!(
        asmc::off_platform_limit,
        asmc::on_platform_limit,
        asmc::platform_limit,
        bus::manager::Manager::acpi_table,
        bus::manager::Manager::firmware_memory,
        sched::Thread::stack_bounds,
        bus::manager::Manager::console_framebuffer,
        bus::manager::Manager::console_hold,
        bus::manager::Manager::console_retarget,
        drm::driver::IoctlCx::new_device_gem,
        drm::driver::IoctlCx::unnamed_gem,
        drm::driver::IoctlCx::new_hidden_gem,
        drm::driver::IoctlCx::unnamed_device_gem,
        drm::driver::IoctlCx::replace_gem,
        drm::gem::Gem::is_device,
        drm::gem::Gem::metadata,
        drm::gem::Gem::set_metadata,
        drm::gem::Gem::is_mapped,
        drm::gem::Gem::is_known_elsewhere,
        drm::gem::Gem::pages,
        drm::gem::Gem::placement,
        drm::gem::Gem::populate_runs,
        drm::gem::Gem::reservation,
        drm::gem::Gem::size,
        drm::gem::Gem::with_page,
        drm::resv::Reservation::blocking,
        drm::resv::Reservation::users,
        drm::read_firmware,
        drm::uptime_ns,
        drm::gem::reclaim_runs,
        drm::tunable,
        <sync::SpinGuard<'static, drm::resv::Reservation> as core::ops::Deref>::deref,
        <sync::SpinGuard<'static, drm::resv::Reservation> as core::ops::DerefMut>::deref_mut,
        vfs::mount::Mount::set_flags,
        vfs::mount::Mount::from_name,
        vfs::mount::Mount::set_from_name,
        vfs::mount::Mount::prune,
        vfs::mount::Mount::vget,
        vfs::mount::Mount::vget_entered,
        vfs::vnode::Vnode::is_write_mine,
        vfs::vnode::Vnode::gone,
        vfs::vnode::Vnode::reclaim,
        vfs::vnode::Vnode::read,
        vfs::vnode::Vnode::write,
        vfs::cache::purge_fs,
        vfs::vnode::Vnode::size_changed,
        vfs::vnode::Vnode::object,
        vfs::vnode::Vnode::watched,
        vfs::vnode::locked_pair,
        vfs::vnode::State::live,
        vfs::node::NodeOps::node,
        vfs::now,
        vfs::rlimit_fsize,
        vfs::acl_nfs4::check,
        vfs::mount::Mount::cached,
        vfs::mount::Mount::vnodes,
        vfs::page_ops,
        vfs::pager::Detachable::with_object,
        vfs::pager::Detachable::detach,
        <vfs::pager::Detachable as vm::object::Pager>::size,
        vm::object::Object::access,
        vm::object::Object::deallocate,
        vm::object::Object::sync_waiting,
        vm::object::Object::dirty_pages,
        vm::object::Object::alloc_filled,
        vm::object::Object::offer,
        vfs::Vnode::try_reclaim,
        vfs::pagecache::read,
        vfs::pagecache::resize,
        vfs::pagecache::write_fresh,
        vm::object::Object::remove_clean,
        vm::object::Object::remove_write,
        vm::object::Object::resident,
        vm::object::Object::resident_page,
        vm::object::Object::sync,
        vm::object::Object::truncate,
        vm::object::PageBytes::from,
        vm::object::PageBytes::read,
        vm::object::PageBytes::sub,
        vm::object::PageBytes::write,
        io_guard_drop,
        security::Cred::is_root,
        security::knobs::hardlink_check_uid,
        security::Cred::in_group,
        security::Cred::securelevel_gt,
        vfs::types::MountRequest::get,
        vfs::types::register,
        vfs::types::find,
        vfs::types::mount,
        vfs::namei::global,
        vfs::namei::Namespace::lookup,
        vfs::vnode::Vnode::device,
        vfs::namei::Namespace::mount,
        vfs::namei::Namespace::unmount,
        vfs::namei::Namespace::mounts,
        vfs::namei::Namespace::path_of,
        vfs::vnode::Vnode::named,
        vfs::vnode::Vnode::mounted,
        vfs::mount::Mount::type_name,
        vfs::types::unregister,
        vgapci::Aperture::clear_sink,
        vgapci::Aperture::dma_tag,
        vgapci::Aperture::doorbell_len,
        vgapci::Aperture::doorbell_write32,
        vgapci::Aperture::doorbell_write64,
        vgapci::Aperture::has_interrupt,
        vgapci::Aperture::pci,
        vgapci::Aperture::read32,
        vgapci::Aperture::set_sink,
        vgapci::Aperture::vram_len,
        vgapci::Aperture::vram_phys,
        vgapci::Aperture::vram_read32,
        vgapci::Aperture::vram_write32,
        vgapci::Aperture::vram_write64,
        vgapci::Aperture::write32,
        vgapci::Aperture::write64,
        vm::dma::DmaTag::memory,
        vm::dma::DmaTag::through,
        arc_limit,
        arc_from_slice,
    );
    // And what the optimizer inlines of theirs, which only release builds import.
    export::keep!(
        bus::manager::Manager::notify,
        bus::manager::Manager::unit,
        drm::Card::publish_bus_info,
        drm::KmsBuilder::build,
        drm::KmsBuilder::connector,
        drm::KmsBuilder::crtc,
        drm::KmsBuilder::encoder,
        drm::KmsBuilder::plane,
        drm::gem::Gem::frames,
        drm::kms::Kms::connector_ids,
        drm::kms::Kms::vblank,
        drm::kms::Kms::vblank_with,
        drm::kms::Kms::flip_done,
        drm::panic_restore,
        drm::resv::Reservation::add,
        drm::retire_firmware_cards,
        drm::syncobj::SyncObj::query,
        gop_kms::copy_region,
        <gop_kms::GemPixels<'static> as gop_kms::Pixels>::chunk,
        pci::bus::PciChild::read16,
        pci::bus::PciChild::read32,
        pci::bus::PciChild::restore_state,
        pci::bus::ConfigState::dword,
        pci::bus::PciChild::save_state,
        pci::bus::PciChild::write32,
        sched::online_cpus,
        sched::Thread::is_interrupted,
        vm::dma::DmaCoherent::<u8>::copy_from_slice,
        arc_blob,
        arc_fb,
        arc_connector,
        arc_crtc,
        arc_encoder,
        arc_plane,
        arc_commits,
        arc_aperture,
        witness_vec_pair,
        witness_vec_u32,
        witness_vec_usize,
        witness_vec_fence,
        witness_vec_acl_entry,
    );
    // What the modules' inlined atomics read (`hal::atomic::cas`, `fetch_add_acquire`).
    #[cfg(target_arch = "aarch64")]
    export::keep!(&raw const hal::atomic::LSE);
    // The Sky1 display's, and its GPU's supply.
    #[cfg(target_arch = "aarch64")]
    export::keep!(
        acpi::power::resources,
        acpi::properties::integer,
        acpi::properties::string,
        qcom_rpmh::raise,
        qcom_rpmh::video_bandwidth,
        qcom_rpmh::table,
        qcom_scm::secure,
        qcom_scm::image::parse,
        qcom_scm::image::load,
        bus::driver::AttachCx::region,
        bus::provider::ClockHandle::disable,
        bus::provider::ClockHandle::leave_enabled,
        bus::provider::ClockHandle::round_rate,
        bus::provider::ClockHandle::set_rate,
        bus::provider::ResetHandle::assert,
        bus::provider::ResetHandle::deassert,
        bus::region::RegionHandle::field,
        bus::region::RegionHandle::update,
        arc_region,
    );
    export::keep!(
        arc_ledger,
        arc_gpio,
        arc_clock,
        arc_domain,
        arc_power_domain,
        arc_pager,
        arc_reset,
        arc_managed,
        arc_card,
        arc_video_file,
        arc_video_unit,
        arc_gem,
        arc_syncobj,
        arc_fence,
        arc_sigio,
        arc_wake,
        arc_iodomain,
        arc_dma_owner,
        arc_thread,
        arc_object,
        arc_pci_child,
        arc_unit,
        arc_disk,
        arc_table,
        arc_label,
        arc_bytes,
        arc_char_device,
        arc_knote,
        arc_fresh,
        arc_mount,
        arc_vnode,
        vnode_use_drop,
        arc_live,
        arc_entry,
        arc_jail,
        fs_ref_drop,
        mount_busy_drop,
        arc_withdrawn,
        arc_claim_watch,
        arc_any,
        arc_vnet,
        arc_filter,
        module_alloc_error,
        witness_vec_u64,
        crate::panic::panic,
    );
    core::hint::black_box(&EXPORTS);
    hal::exports();
    sched::exports();
    bus::exports();
    storage::exports();
    sync::exports();
    epoch::exports();
    mbuf::exports();
    event::exports();
    vfs::exports();
    v4l2::exports();
    security::exports();
    vm::exports();
    drm::exports();
    pci::exports();
}

/// A module's global allocator forwards here (`module::module!`).
///
/// # Safety
/// As `alloc::alloc::alloc`.
#[unsafe(no_mangle)]
unsafe fn abyss_module_alloc(layout: core::alloc::Layout) -> *mut u8 {
    // SAFETY: the caller's contract is `alloc`'s.
    unsafe { alloc::alloc::alloc(layout) }
}

/// # Safety
/// As `alloc::alloc::dealloc`.
#[unsafe(no_mangle)]
unsafe fn abyss_module_dealloc(p: *mut u8, layout: core::alloc::Layout) {
    // SAFETY: the caller's contract is `dealloc`'s.
    unsafe { alloc::alloc::dealloc(p, layout) }
}

// `Arc::drop_slow` is private to the standard library, so it cannot be named, and where only the
// kernel's own code calls an instantiation of it, the optimizer passes it other arguments. A module
// that imports one is given these.

/// What `Arc::<T>::drop_slow` does: drops the value of an `Arc` whose strong count has reached
/// zero, and releases the weak reference its strong references held between them.
///
/// # Safety
/// `this`'s strong count has reached zero, the caller has synchronized with every other owner, and
/// `this` is not used again.
unsafe fn drop_slow<T: ?Sized>(this: &mut Arc<T>) {
    let data = Arc::as_ptr(this).cast_mut();
    // SAFETY: no strong reference remains, so nothing else reads the value, and nothing drops it
    // again.
    unsafe { core::ptr::drop_in_place(data) };
    // SAFETY: `data` is this `Arc`'s value pointer, and the one weak reference the strong ones
    // shared is still counted; the last of them releases it, as here.
    drop(unsafe { Weak::from_raw(data) });
}

// The name a stand-in takes is the type's own path, which for a type the kernel reaches by a
// re-export is given, and held to the same last name.
macro_rules! drop_slow {
    ($name:ident, $t:ty) => {
        drop_slow!(@ $name, $t, stringify!($t));
    };
    ($name:ident, $t:ty, $path:literal) => {
        const _: () = assert!(
            same_last_name($path, stringify!($t)),
            "a stand-in named for one type, written for another"
        );
        drop_slow!(@ $name, $t, $path);
    };
    (@ $name:ident, $t:ty, $path:expr) => {
        /// # Safety
        /// As [`drop_slow`].
        #[unsafe(export_name = concat!("abyss_standin <alloc::sync::Arc<", $path, ">>::drop_slow"))]
        unsafe fn $name(this: &mut Arc<$t>) {
            // SAFETY: the caller's contract.
            unsafe { drop_slow(this) }
        }
    };
}

/// Whether two paths end in the same name.
const fn same_last_name(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    while i < a.len() && i < b.len() {
        let (x, y) = (a[a.len() - 1 - i], b[b.len() - 1 - i]);
        if x != y {
            return false;
        }
        if x == b':' || x == b' ' {
            return true;
        }
        i += 1;
    }
    false
}

drop_slow!(arc_ledger, bus::driver::Ledger);
drop_slow!(arc_sigio, event::sigio::Sigio);
drop_slow!(arc_gpio, bus::gpio::GpioSource);
drop_slow!(arc_clock, bus::provider::ClockSource);
drop_slow!(arc_domain, bus::provider::DomainSource);
drop_slow!(arc_power_domain, dyn bus::provider::PowerDomain);
drop_slow!(arc_reset, bus::provider::ResetSource);
drop_slow!(arc_managed, dyn bus::powered::Managed);
drop_slow!(arc_card, drm::card::Card);
drop_slow!(arc_gem, drm::gem::Gem);
drop_slow!(arc_syncobj, drm::syncobj::SyncObj);
drop_slow!(arc_fence, dyn drm::syncobj::Fence);
drop_slow!(arc_wake, dyn event::Wake, "dyn event::notify::Wake");
drop_slow!(arc_iodomain, dyn vm::dma::IoDomain);
drop_slow!(arc_dma_owner, vm::dma::DmaOwner, "vm::dma::owner::DmaOwner");
drop_slow!(arc_thread, sched::Thread, "sched::thread::Thread");
drop_slow!(arc_object, vm::object::Object);
drop_slow!(arc_video_file, v4l2::Handle);
drop_slow!(arc_video_unit, v4l2::Unit);
drop_slow!(arc_pager, dyn vm::object::Pager);
drop_slow!(arc_pci_child, pci::bus::PciChild);
drop_slow!(arc_unit, ());
drop_slow!(arc_disk, storage::Disk, "storage::disk::Disk");
drop_slow!(arc_table, storage::Table, "storage::disk::Table");
drop_slow!(arc_label, str);
drop_slow!(arc_bytes, [u8]);
drop_slow!(
    arc_char_device,
    dyn vfs::CharDevice,
    "dyn vfs::node::CharDevice"
);
drop_slow!(arc_knote, event::Knote, "event::kqueue::Knote");
drop_slow!(arc_fresh, vm::object::FreshPages);
drop_slow!(arc_mount, vfs::Mount, "vfs::mount::Mount");
drop_slow!(arc_vnode, vfs::Vnode, "vfs::vnode::Vnode");
export::standin!(
    "<vfs::vnode::VnodeUse as core::ops::drop::Drop>::drop",
    /// What a use reference's `drop` does: a trait's method cannot be named in a table.
    /// Only the `drop` itself: the module's drop glue calls this, then drops the use's one
    /// field (its vnode reference) itself.
    ///
    /// # Safety
    /// `this` is a live use whose drop glue is running, which calls this once.
    unsafe fn vnode_use_drop(this: &mut vfs::VnodeUse) {
        // SAFETY: the caller's contract is `release`'s.
        unsafe { this.release() }
    }
);
drop_slow!(arc_live, vfs::mount::Live);
drop_slow!(arc_entry, vfs::types::Entry);
drop_slow!(arc_jail, dyn security::Jail);
export::standin!(
    "<vfs::mount::FsRef as core::ops::drop::Drop>::drop",
    /// What a file system reference's `drop` does: a trait's method cannot be named in a table.
    ///
    /// # Safety
    /// `this` is a reference whose drop glue is running, which calls this once.
    unsafe fn fs_ref_drop(this: &mut vfs::mount::FsRef<'_>) {
        // A safe call: it gives the lent reference back once.
        this.release();
    }
);
drop_slow!(
    arc_withdrawn,
    dyn storage::Watcher,
    "dyn storage::hold::Watcher"
);
drop_slow!(
    arc_claim_watch,
    sched::lock::Mutex<Option<Arc<dyn storage::Watcher>>>,
    "sched::lock::mutex::Mutex<core::option::Option<alloc::sync::Arc<dyn storage::hold::Watcher>>>"
);
drop_slow!(
    arc_limit,
    dyn Fn(bool) + core::marker::Sync + core::marker::Send,
    "dyn core::ops::function::Fn<(bool,), Output = ()> + core::marker::Sync + core::marker::Send"
);
type SharedBytes = Arc<[u8]>;
export::standin!(
    "<alloc::sync::Arc<[u8]>>::copy_from_slice",
    /// What `Arc<[u8]>`'s private constructor does.
    ///
    /// # Safety
    /// None: it is as safe as the function it stands for.
    unsafe fn arc_from_slice(v: &[u8]) -> SharedBytes {
        Arc::from(v)
    }
);
export::standin!(
    "<vm::object::IoGuard as core::ops::drop::Drop>::drop",
    /// What the guard's `drop` does: a trait's method cannot be named in a table. Its one field
    /// is a reference, so dropping it in place is its `drop` and nothing else.
    ///
    /// # Safety
    /// As `drop_in_place`'s: `this` is a live guard, unused after.
    unsafe fn io_guard_drop(this: &mut vm::object::IoGuard<'static>) {
        // SAFETY: the caller's contract; the module's drop glue calls it once, as the guard goes.
        unsafe { core::ptr::drop_in_place(this) }
    }
);
export::standin!(
    "<vfs::mount::Busy as core::ops::drop::Drop>::drop",
    /// What the guard's `drop` does: a trait's method cannot be named in a table. Its one field
    /// is a reference, so dropping it in place is its `drop` and nothing else.
    ///
    /// # Safety
    /// As `drop_in_place`'s: `this` is a live guard, unused after.
    unsafe fn mount_busy_drop(this: &mut vfs::mount::Busy<'static>) {
        // SAFETY: the caller's contract; the module's drop glue calls it once, as the guard goes.
        unsafe { core::ptr::drop_in_place(this) }
    }
);
drop_slow!(arc_blob, drm::kms::Blob);
#[cfg(target_arch = "aarch64")]
drop_slow!(arc_region, bus::region::RegionSource);
drop_slow!(arc_fb, drm::kms::Fb);
drop_slow!(arc_connector, dyn drm::kms::ConnectorHw);
drop_slow!(arc_crtc, dyn drm::kms::CrtcHw);
drop_slow!(arc_encoder, dyn drm::kms::EncoderHw);
drop_slow!(arc_plane, dyn drm::kms::PlaneHw);
drop_slow!(arc_commits, drm::later::Worker);
drop_slow!(arc_aperture, vgapci::Aperture);
drop_slow!(arc_vnet, net::Vnet, "net::vnet::Vnet");
drop_slow!(arc_filter, dyn net::pfil::Filter);
drop_slow!(
    arc_any,
    dyn core::any::Any + core::marker::Sync + core::marker::Send
);

/// What the compiler's out-of-memory path does.
///
/// # Safety
/// `size` and `align` are those of a `Layout`, as they are when the compiler calls it.
unsafe fn alloc_error(size: usize, align: usize) -> ! {
    // SAFETY: the caller's contract.
    alloc::alloc::handle_alloc_error(unsafe {
        core::alloc::Layout::from_size_align_unchecked(size, align)
    })
}
export::standin!(
    "__rustc::__rust_alloc_error_handler",
    /// # Safety
    /// As [`alloc_error`].
    unsafe fn module_alloc_error(size: usize, align: usize) -> ! {
        // SAFETY: the caller's contract.
        unsafe { alloc_error(size, align) }
    }
);

// `RawVec::grow_one` is private too, and function merging folds some instantiations of it into
// identical ones, losing their names. It writes its one argument, so it is exported as it is.
export::witness!(
    witness_vec_u64, "<alloc::raw_vec::RawVec<u64>>::grow_one", 1,
    Vec<u64>, p => (*p).push(core::hint::black_box(0))
);
export::witness!(
    witness_vec_pair, "<alloc::raw_vec::RawVec<(u64, u64)>>::grow_one", 2,
    Vec<(u64, u64)>, p => (*p).push(core::hint::black_box((0, 0)))
);
export::witness!(
    witness_vec_u32, "<alloc::raw_vec::RawVec<u32>>::grow_one", 3,
    Vec<u32>, p => (*p).push(core::hint::black_box(0))
);
export::witness!(
    witness_vec_usize, "<alloc::raw_vec::RawVec<usize>>::grow_one", 4,
    Vec<usize>, p => (*p).push(core::hint::black_box(0))
);
export::witness!(
    witness_vec_fence,
    "<alloc::raw_vec::RawVec<alloc::sync::Arc<dyn drm::syncobj::Fence>>>::grow_one", 5,
    Vec<Arc<dyn drm::syncobj::Fence>>, p => if let Some(f) = (*p).first().cloned() { (*p).push(f) }
);
export::witness!(
    witness_vec_acl_entry, "<alloc::raw_vec::RawVec<abi::acl::AclEntry>>::grow_one", 6,
    Vec<abi::acl::AclEntry>, p => (*p).push(core::hint::black_box(abi::acl::AclEntry::default()))
);

// What a porting layer for foreign code needs of the kernel that no `sys/` crate has
// (docs/storage/zfs.md §3.2).

/// An allocation that waits for the page daemon until it succeeds (`M_WAITOK`), from a thread
/// that may sleep.
///
/// # Safety
/// As `alloc::alloc::alloc`.
#[unsafe(no_mangle)]
unsafe fn abyss_alloc_wait(s: &sched::Sleepable, layout: core::alloc::Layout) -> *mut u8 {
    loop {
        // SAFETY: the caller's contract is `alloc`'s.
        let p = unsafe { alloc::alloc::alloc(layout) };
        if !p.is_null() {
            return p;
        }
        crate::mm::pageout::wait_for_memory(s);
    }
}

/// Contiguous pages of the direct map for a large block, or null if there are none now: no
/// wait, no reclaim. A caller that cannot get them allocates as usual.
///
/// # Safety
/// As `alloc::alloc::alloc`.
#[unsafe(no_mangle)]
unsafe fn abyss_alloc_contiguous(layout: core::alloc::Layout) -> *mut u8 {
    crate::mm::alloc_contiguous(layout)
}

/// The pages that are free, and all the pages of memory.
#[unsafe(no_mangle)]
fn abyss_page_counts() -> (u64, u64) {
    let stats = crate::mm::phys_stats();
    (stats.free, stats.managed)
}

/// The free pages the page daemon keeps.
#[unsafe(no_mangle)]
fn abyss_free_target() -> u64 {
    crate::mm::pageout::free_target()
}

/// Registers a cache with the page daemon.
#[unsafe(no_mangle)]
fn abyss_lowmem_register(hook: fn(&sched::Sleepable, usize), arg: usize) -> Option<usize> {
    crate::mm::pageout::register(hook, arg)
}

/// Removes a registration, waiting for the daemon to leave it.
#[unsafe(no_mangle)]
fn abyss_lowmem_deregister(slot: usize) {
    crate::mm::pageout::deregister(slot);
}

/// Has the page daemon run what is registered now.
#[unsafe(no_mangle)]
fn abyss_lowmem_poke() {
    crate::mm::pageout::poke();
}

/// Whether the calling thread is the page daemon.
#[unsafe(no_mangle)]
fn abyss_is_page_daemon() -> bool {
    crate::mm::pageout::is_daemon()
}

/// The calling process's id; 0 on a kernel thread.
#[unsafe(no_mangle)]
fn abyss_getpid() -> i32 {
    crate::proc::Process::with_current(|p| p.pid()).unwrap_or(0)
}

/// The calling process's file creation mask; 0 for a thread of the kernel.
#[unsafe(no_mangle)]
fn abyss_umask() -> u16 {
    crate::proc::Process::with_current(|p| p.umask.load(core::sync::atomic::Ordering::Relaxed))
        .unwrap_or(0)
}

/// Sleeps on `q` until `done` holds or `ns` nanoseconds pass, or a signal is to be handled
/// (`crate::signal::sleep`), `message` naming the sleep; whether `done` held.
#[unsafe(no_mangle)]
fn abyss_sleep(
    s: &sched::Sleepable,
    message: &'static str,
    q: &sched::WaitQueue,
    done: &mut dyn FnMut() -> bool,
    ns: Option<u64>,
) -> Result<bool, abi::errno::Errno> {
    let _w = sched::wait_message(message);
    crate::signal::sleep(s, q, done, ns).map(|w| w == crate::signal::Woke::Done)
}

/// [`abyss_sleep`] that puts off stops, and with `killed_only` all signals but `SIGKILL`
/// (`crate::signal::sleep_deferring`).
#[unsafe(no_mangle)]
fn abyss_sleep_deferring(
    s: &sched::Sleepable,
    message: &'static str,
    q: &sched::WaitQueue,
    done: &mut dyn FnMut() -> bool,
    ns: Option<u64>,
    killed_only: bool,
) -> Result<bool, abi::errno::Errno> {
    let _w = sched::wait_message(message);
    crate::signal::sleep_deferring(s, q, done, ns, killed_only)
        .map(|w| w == crate::signal::Woke::Done)
}

/// Writes text to the console and the message buffer.
#[unsafe(no_mangle)]
fn abyss_console_write(text: &[u8]) {
    for piece in text.utf8_chunks() {
        kprint!("{}", piece.valid());
        if !piece.invalid().is_empty() {
            kprint!("?");
        }
    }
}

/// Fills `out` with random bytes; false if the generator is not seeded yet.
#[unsafe(no_mangle)]
fn abyss_random_fill(out: &mut [u8]) -> bool {
    crate::random::fill(out).is_ok()
}

/// The calling process's network stack (`TD_TO_VNET`).
#[unsafe(no_mangle)]
fn abyss_curvnet() -> Arc<net::Vnet> {
    crate::net::curvnet()
}

/// `securelevel_gt` for the calling process.
#[unsafe(no_mangle)]
fn abyss_securelevel_gt(level: i32) -> bool {
    crate::proc::Process::current()
        .map_or_else(crate::fs::cred_arc, |p| p.cred())
        .securelevel_gt(level)
        .is_err()
}

/// `copyin` from the calling process's memory; false for a fault.
///
/// # Safety
/// `to` is writable for `len` bytes, with no reference to them live meanwhile.
#[unsafe(no_mangle)]
unsafe fn abyss_copyin(from: u64, to: *mut u8, len: usize) -> bool {
    // SAFETY: the caller's contract.
    unsafe { crate::uaccess::copy_in_raw(to, len, from) }.is_ok()
}

/// `copyout` to the calling process's memory; false for a fault.
///
/// # Safety
/// `from` is readable for `len` bytes.
#[unsafe(no_mangle)]
unsafe fn abyss_copyout(from: *const u8, to: u64, len: usize) -> bool {
    // SAFETY: the caller's contract.
    unsafe { crate::uaccess::copy_out_raw(to, from, len) }.is_ok()
}

/// `copyinstr`: the string at `from` into `to`, its length without the NUL; `Err(true)`
/// for one that does not fit, `Err(false)` for a fault.
#[unsafe(no_mangle)]
fn abyss_copyinstr(from: u64, to: &mut [u8]) -> Result<usize, bool> {
    crate::uaccess::copy_in_str(from, to)
        .map_err(|e| matches!(e, crate::uaccess::StrError::TooLong))
}

/// The calling process's credential (for a thread of the kernel, that of the
/// process it acts for, or the superuser's), with a count
/// held: a module's C keeps credentials by address, and does not take them apart.
#[unsafe(no_mangle)]
fn abyss_current_cred() -> *const security::Cred {
    let cred = crate::proc::Process::current().map_or_else(crate::fs::cred_arc, |p| p.cred());
    alloc::sync::Arc::into_raw(cred)
}

/// The living jail with id `id` (`prison_find`), for `zfs jail`; `None` for prison0, which has
/// no datasets of its own, and for a jail that is gone.
#[unsafe(no_mangle)]
fn abyss_jail_find(id: i32) -> Option<alloc::sync::Arc<dyn security::Jail>> {
    let p = crate::prison::find_any(id).filter(|p| !p.is_prison0() && p.is_alive())?;
    Some(p)
}

/// Another count on a credential (`crhold`).
///
/// # Safety
/// `cred` is one that a count is held on.
#[unsafe(no_mangle)]
unsafe fn abyss_cred_retain(cred: *const security::Cred) {
    // SAFETY: the caller's contract: an `Arc`'s pointer, alive.
    unsafe { alloc::sync::Arc::increment_strong_count(cred) };
}

/// Gives a count back (`crfree`).
///
/// # Safety
/// The caller holds the count, and does not use the address for it again.
#[unsafe(no_mangle)]
unsafe fn abyss_cred_release(cred: *const security::Cred) {
    // SAFETY: the caller's contract.
    unsafe { alloc::sync::Arc::decrement_strong_count(cred) };
}

/// The superuser's credential, which lasts as long as the kernel.
#[unsafe(no_mangle)]
fn abyss_root_cred() -> *const security::Cred {
    alloc::sync::Arc::as_ptr(crate::cred::root())
}

/// `kern_getenv`.
#[unsafe(no_mangle)]
fn abyss_getenv(name: &[u8]) -> Option<alloc::vec::Vec<u8>> {
    crate::kenv::get(name)
}

/// Runs `f` on the sysctl tree, under its lock.
#[unsafe(no_mangle)]
fn abyss_with_sysctls(s: &sched::Sleepable, f: &mut dyn FnMut(&mut sysctl::Tree)) {
    crate::sysctl::with(s, |t| f(t));
}

/// The host's id (`kern.hostid`) as the calling process's jail has it.
#[unsafe(no_mangle)]
fn abyss_hostid() -> u64 {
    crate::prison::current().settings().hostid
}
