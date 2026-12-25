// SPDX-License-Identifier: BSD-2-Clause
//! Commits: applying property changes to a copy of the display state,
//! checking it, programming the hardware, and completing at the frame.
//!
//! Every way of changing the display (the atomic ioctl, and the older
//! set-controller, page-flip, set-plane and set-property calls) builds a
//! new [`State`] and comes here. A commit is checked whole before any
//! hardware is touched; a failed check changes nothing.
//!
//! A commit completes at the next frame: the controller's vertical
//! blanking interrupt calls [`Kms::vblank`], or, for a controller with no
//! such interrupt, a timer at the mode's refresh rate does. Completion
//! sends the flip event the requester reserved when the commit began, so
//! the completion path allocates nothing and cannot lose it.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use abi::drm::*;
use abi::errno::Errno;
use kms_check::{
    CrtcState, FbInfo, Mode, ObjId, PlaneCaps, PlaneState, Visible, check_crtc, check_plane,
    check_routing,
};
use sched::Sleepable;

use crate::card::Open;
use crate::kms::{CrtcUpdate, Kms, Pending, PlaneUpdate, PropId, PropKind, State};
use crate::later::Later;

/// How a commit is to be carried out.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Flags {
    /// Check only: change nothing.
    pub test_only: bool,
    /// Return at once; the frame completes it later.
    pub nonblock: bool,
    /// Turning controllers on or off, or changing modes, is allowed.
    pub allow_modeset: bool,
    /// Send a flip-complete event to the file when the frame comes.
    pub event: bool,
    pub user_data: u64,
    /// A controller a commit reaches even if no state of it changes (a
    /// page flip to the framebuffer already shown still owes its event).
    pub force: Option<usize>,
    /// The plane the older cursor calls change: at once, if it can
    /// ([`crate::kms::PlaneHw::immediate`]).
    pub cursor: Option<usize>,
    /// The planes (a bit each, by index) that the request gives no buffer:
    /// what they show was handed over before, and is not written back from
    /// the processor's caches again (`drm_atomic_state` has no such plane).
    pub kept: u64,
    /// The planes (a bit each, by index) whose fence the caller gave
    /// (`IN_FENCE_FD`) and has waited for: their buffers' own do not count.
    pub fenced: u64,
}

/// How long a commit waits for the jobs that draw its buffers. A hung one
/// is reset by its driver long before; then the buffer is shown as it is,
/// so that a renderer's fault does not take the display.
pub(crate) const DRAWN_WAIT_NS: u64 = 10_000_000_000;

/// An event is one `drm_event_vblank`.
const EVENT_LEN: usize = 32;

/// The refresh interval of a controller with no mode: 60 hertz.
const DEFAULT_FRAME_NS: u64 = 16_666_667;

/// An event to send, its room reserved, and the file it goes to.
type Event = Option<(alloc::sync::Weak<Open>, Vec<u8>)>;

/// A commit that has been checked: all there is to carry it out.
pub(crate) struct Work {
    pub(crate) id: u64,
    old: State,
    pub(crate) new: State,
    planes: Vec<(Visible, Option<Arc<crate::kms::Fb>>)>,
    modeset: Vec<bool>,
    /// The controllers it reaches, and an event for each.
    pub(crate) touched: Vec<usize>,
    pub(crate) events: Vec<Event>,
    /// The one plane it changes, at once.
    at_once: Option<usize>,
    force: Option<usize>,
    kept: u64,
}

/// Plane `i` in a set of planes; those past the 64th share the last bit.
fn plane_bit(i: usize) -> u64 {
    1 << i.min(63)
}

/// The unfinished jobs that write the buffers `new` puts on a plane.
fn drawing(
    old: &State,
    new: &State,
    planes: &[(Visible, Option<Arc<crate::kms::Fb>>)],
    flags: &Flags,
) -> Vec<Arc<dyn crate::Fence>> {
    let mut fences = Vec::new();
    for (i, (_, fb)) in planes.iter().enumerate() {
        let given = i < 64 && flags.fenced & (1 << i) != 0;
        if given || (flags.force.is_none() && old.planes[i].fb == new.planes[i].fb) {
            continue;
        }
        for g in fb.iter().flat_map(|f| f.gems.iter().flatten()) {
            fences.extend(g.reservation().lock().blocking(false, None));
        }
    }
    fences
}

impl Kms {
    /// Records the card's unit, for timer callbacks.
    pub(crate) fn attach(&self, unit: u32) {
        self.unit.store(unit, Ordering::Relaxed);
    }

    /// Applies one property change to `st`.
    ///
    /// # Errors
    ///
    /// `ENOENT` for an object that does not exist; `EINVAL` for a
    /// property the object lacks, a value out of its range, or a
    /// property the caller may not set.
    pub(crate) fn set_prop(
        &self,
        st: &mut State,
        obj: ObjId,
        prop: PropId,
        value: u64,
    ) -> Result<(), Errno> {
        let s = &self.std;
        let object = |o: u64| -> Result<Option<ObjId>, Errno> {
            Ok((o != 0).then_some(ObjId(u32::try_from(o).map_err(|_| Errno::ENOENT)?)))
        };
        let crtc_ref = |o: u64| -> Result<Option<ObjId>, Errno> {
            let id = object(o)?;
            if let Some(i) = id {
                self.crtc_index(i).ok_or(Errno::ENOENT)?;
            }
            Ok(id)
        };
        let small = |v: u64| u32::try_from(v).map_err(|_| Errno::EINVAL);
        let signed32 = |v: u64| i32::try_from(v.cast_signed()).map_err(|_| Errno::EINVAL);

        if let Some(i) = self.plane_index(obj) {
            let p = &mut st.planes[i];
            match prop {
                x if x == s.fb_id => {
                    let id = object(value)?;
                    if let Some(i) = id {
                        self.fb(i).ok_or(Errno::ENOENT)?;
                    }
                    p.fb = id;
                }
                x if x == s.plane_crtc_id => p.crtc = crtc_ref(value)?,
                x if x == s.src[0] => p.src.x = small(value)?,
                x if x == s.src[1] => p.src.y = small(value)?,
                x if x == s.src[2] => p.src.w = small(value)?,
                x if x == s.src[3] => p.src.h = small(value)?,
                x if x == s.dst[0] => p.dst.x = signed32(value)?,
                x if x == s.dst[1] => p.dst.y = signed32(value)?,
                x if x == s.dst[2] => {
                    p.dst.w = small(value)
                        .and_then(|v| i32::try_from(v).map_err(|_| Errno::EINVAL).map(|_| v))?
                }
                x if x == s.dst[3] => {
                    p.dst.h = small(value)
                        .and_then(|v| i32::try_from(v).map_err(|_| Errno::EINVAL).map(|_| v))?
                }
                x if x == s.plane_type || x == s.in_formats => return Err(Errno::EINVAL),
                // Taken by the atomic call, which waits for it (a state
                // does not keep it); set any other way it does nothing.
                x if x == s.in_fence_fd => {}
                _ => {
                    let at = self.extra_slot(&self.planes[i].props, p.extra.len(), prop)?;
                    p.extra[at] = self.check_extra(prop, value)?;
                }
            }
            return Ok(());
        }
        if let Some(i) = self.crtc_index(obj) {
            let c = &mut st.crtcs[i];
            match prop {
                x if x == s.active => {
                    if value > 1 {
                        return Err(Errno::EINVAL);
                    }
                    c.active = value == 1;
                }
                x if x == s.mode_id => {
                    if value == 0 {
                        c.mode = None;
                        c.mode_blob = None;
                    } else {
                        let id = object(value)?.ok_or(Errno::ENOENT)?;
                        let blob = self.blob(id).ok_or(Errno::ENOENT)?;
                        if blob.data.len() != <DrmModeModeinfo as Wire>::SIZE {
                            return Err(Errno::EINVAL);
                        }
                        c.mode = Some(Mode::from_info(&DrmModeModeinfo::decode(&blob.data)));
                        c.mode_blob = Some(id);
                    }
                }
                _ => {
                    let at = self.extra_slot(&self.crtcs[i].props, c.extra.len(), prop)?;
                    c.extra[at] = self.check_extra(prop, value)?;
                }
            }
            return Ok(());
        }
        if let Some(i) = self.connector_index(obj) {
            let c = &mut st.conns[i];
            match prop {
                x if x == s.conn_crtc_id => c.crtc = crtc_ref(value)?,
                // The legacy power property and the display identification
                // data are not set through here.
                x if x == s.dpms || x == s.edid => return Err(Errno::EINVAL),
                _ => {
                    let at = self.extra_slot(&self.connectors[i].props, c.extra.len(), prop)?;
                    c.extra[at] = self.check_extra(prop, value)?;
                }
            }
            return Ok(());
        }
        Err(Errno::ENOENT)
    }

    /// The place of driver property `prop` among an object's driver
    /// values (the standard properties come first in `props`).
    fn extra_slot(&self, props: &[PropId], extras: usize, prop: PropId) -> Result<usize, Errno> {
        let pos = props.iter().position(|p| *p == prop).ok_or(Errno::EINVAL)?;
        pos.checked_sub(props.len() - extras).ok_or(Errno::EINVAL)
    }

    /// Whether `value` is one `prop` can hold; a driver property that
    /// is immutable cannot be set.
    fn check_extra(&self, prop: PropId, value: u64) -> Result<u64, Errno> {
        let p = self.prop(prop).ok_or(Errno::EINVAL)?;
        if p.immutable {
            return Err(Errno::EINVAL);
        }
        let ok = match p.kind {
            PropKind::Range { min, max } => (min..=max).contains(&value),
            PropKind::SignedRange { min, max } => (min..=max).contains(&value.cast_signed()),
            PropKind::Enum(e) => e.iter().any(|(_, v)| *v == value),
            PropKind::Bitmask(e) => value & !e.iter().fold(0, |m, (_, v)| m | (1u64 << *v)) == 0,
            PropKind::Blob => {
                value == 0
                    || self
                        .blob(ObjId(u32::try_from(value).unwrap_or(0)))
                        .is_some()
            }
            PropKind::Object(_) => true,
        };
        if ok { Ok(value) } else { Err(Errno::EINVAL) }
    }

    /// The framebuffer a plane state names: the device's, or the one the
    /// plane already shows if it has since been removed.
    fn plane_fb(
        &self,
        old: &State,
        new: &State,
        i: usize,
    ) -> Result<Option<Arc<crate::kms::Fb>>, Errno> {
        let Some(id) = new.planes[i].fb else {
            return Ok(None);
        };
        if let Some(f) = self.fb(id) {
            return Ok(Some(f));
        }
        if old.planes[i].fb == Some(id)
            && let Some(f) = self.shown.lock()[i].clone()
        {
            return Ok(Some(f));
        }
        Err(Errno::ENOENT)
    }

    /// Checks `new` as a change from `old`. Returns, for each plane, its
    /// clipped geometry and framebuffer, and for each controller whether
    /// it needs a modeset.
    #[allow(clippy::type_complexity, reason = "one internal return")]
    fn validate(
        &self,
        old: &State,
        new: &State,
        flags: &Flags,
    ) -> Result<(Vec<(Visible, Option<Arc<crate::kms::Fb>>)>, Vec<bool>), Errno> {
        let invalid = |_| Errno::EINVAL;
        // Controllers.
        let mut kc = Vec::with_capacity(new.crtcs.len());
        for c in &new.crtcs {
            let st = CrtcState {
                active: c.active,
                mode: c.mode,
            };
            check_crtc(&st).map_err(invalid)?;
            kc.push(st);
        }
        // Connectors: reachable controllers, no sharing, and an active
        // controller needs one.
        let mut routes = Vec::with_capacity(new.conns.len());
        for (k, c) in new.conns.iter().enumerate() {
            let mask = self.connectors[k]
                .encoders
                .iter()
                .fold(0, |m, e| m | self.encoders[*e].possible_crtcs);
            let idx = c
                .crtc
                .and_then(|id| self.crtc_index(id))
                .map(|i| u32::try_from(i).unwrap_or(32));
            routes.push((mask, idx));
        }
        check_routing(&routes).map_err(invalid)?;
        for (i, c) in new.crtcs.iter().enumerate() {
            if c.active && !new.conns.iter().any(|k| k.crtc == Some(self.crtcs[i].id)) {
                return Err(Errno::EINVAL);
            }
        }
        // Planes.
        let mut planes = Vec::with_capacity(new.planes.len());
        for (i, p) in new.planes.iter().enumerate() {
            let fb = self.plane_fb(old, new, i)?;
            let hw = &self.planes[i].hw;
            let caps = PlaneCaps {
                possible_crtcs: self.planes[i].possible_crtcs,
                formats: hw.formats(),
                scale: hw.scale(),
            };
            let crtc_idx = p.crtc.and_then(|id| self.crtc_index(id));
            let st = PlaneState {
                crtc: p.crtc,
                fb: fb.as_ref().map(|f| FbInfo {
                    id: f.id,
                    format: f.format,
                    modifier: f.modifier,
                    width: f.width,
                    height: f.height,
                }),
                src: p.src,
                dst: p.dst,
            };
            let crtc = crtc_idx.map(|i| (u32::try_from(i).unwrap_or(32), &kc[i]));
            let vis = check_plane(&caps, &st, crtc).map_err(invalid)?;
            if let Some(f) = &fb
                && vis.shown
                && !(hw.modifiers().contains(&f.modifier) && hw.shows(f.format, f.modifier))
            {
                return Err(Errno::EINVAL);
            }
            planes.push((vis, fb));
        }
        // Which controllers change mode, power, or route.
        let mut modeset = Vec::with_capacity(new.crtcs.len());
        for (i, c) in new.crtcs.iter().enumerate() {
            let o = &old.crtcs[i];
            let id = Some(self.crtcs[i].id);
            let route_changed = old
                .conns
                .iter()
                .zip(&new.conns)
                .any(|(a, b)| a.crtc != b.crtc && (a.crtc == id || b.crtc == id));
            let m = o.active != c.active
                || (c.active && o.mode != c.mode)
                || (c.active && route_changed);
            if m && !flags.allow_modeset {
                return Err(Errno::EINVAL);
            }
            modeset.push(m);
        }
        // The hardware's own limits.
        for (i, c) in new.crtcs.iter().enumerate() {
            self.crtcs[i].hw.check(&CrtcUpdate {
                index: i,
                old: &old.crtcs[i],
                new: c,
                modeset: modeset[i],
                s: None,
            })?;
            let (true, Some(mode)) = (c.active && modeset[i], &c.mode) else {
                continue;
            };
            let id = Some(self.crtcs[i].id);
            for (k, _) in new.conns.iter().enumerate().filter(|(_, n)| n.crtc == id) {
                if let Some(e) = self.connectors[k].encoders.first() {
                    self.encoders[*e].hw.check(mode)?;
                }
            }
        }
        for (i, p) in new.planes.iter().enumerate() {
            let (vis, fb) = &planes[i];
            self.planes[i].hw.check(&PlaneUpdate {
                index: i,
                crtc: p.crtc.and_then(|id| self.crtc_index(id)),
                mode: self.mode_size(new, p.crtc),
                fb: fb.as_ref(),
                visible: *vis,
                old: &old.planes[i],
                new: p,
            })?;
        }
        Ok((planes, modeset))
    }

    /// Sleeps until `done` holds (a frame completed something).
    ///
    /// # Errors
    ///
    /// `EINTR` if the thread is interrupted first.
    pub(crate) fn wait(&self, s: &Sleepable, done: impl FnMut() -> bool) -> Result<(), Errno> {
        #[cfg(not(test))]
        {
            self.done
                .wait_until_interruptible(s, done)
                .map_err(|_| Errno::EINTR)
        }
        // A host thread has no scheduler to sleep on: the test's frames
        // come when it asks for them.
        #[cfg(test)]
        {
            let _ = s;
            let mut done = done;
            let mut spins = 0;
            while !done() {
                crate::tests::idle(self.unit.load(Ordering::Relaxed));
                spins += 1;
                assert!(spins < 100, "a wait that no frame ends");
            }
            Ok(())
        }
    }

    /// Whether commit `id` still waits for a frame on any of `crtcs`.
    fn is_pending(&self, id: u64, crtcs: &[usize]) -> bool {
        crtcs
            .iter()
            .any(|i| self.rt[*i].lock().pending.iter().any(|p| p.id == id))
    }

    /// Carries out a change from the committed state to `new`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a state the checks refuse (nothing changed);
    /// `EBUSY` for a nonblocking commit while one is waiting for its
    /// frame; `ENOMEM` if the requester has no room for the event; `EINTR`
    /// if a wait for the frame is interrupted (the commit stands).
    pub(crate) fn commit(
        &self,
        file: &Open,
        s: &Sleepable,
        new: &State,
        flags: Flags,
    ) -> Result<(), Errno> {
        self.commit_after(file, s, new, flags, Vec::new())
    }

    /// As [`Kms::commit`], after all it `waits` for, which the caller was given for its
    /// buffers.
    ///
    /// # Errors
    ///
    /// As there, and `ETIMEDOUT` when what a blocking commit waits for takes too long.
    pub(crate) fn commit_after(
        &self,
        file: &Open,
        s: &Sleepable,
        new: &State,
        flags: Flags,
        waits: Vec<Arc<dyn crate::Fence>>,
    ) -> Result<(), Errno> {
        let id = self.commit_id.fetch_add(1, Ordering::Relaxed);
        let mut drawn = false;
        let touched = loop {
            let guard = self.commit_lock.lock(s);
            let old = self.state.lock().clone();
            let orphans = self.orphans.load(Ordering::Acquire);
            let new = &without(orphans, &old, new);
            let (planes, modeset) = self.validate(&old, new, &flags)?;
            if flags.test_only {
                return Ok(());
            }
            let at_once = flags.cursor.filter(|p| self.at_once(*p, &old, new));
            let mut touched = self.touched(&old, new, &modeset, flags.force);
            if at_once.is_some() {
                touched.clear();
            }
            if self.is_busy(&touched) {
                drop(guard);
                if flags.nonblock {
                    return Err(Errno::EBUSY);
                }
                // The frame of the commit before ours.
                self.wait(s, || !self.is_busy(&touched))?;
                continue;
            }
            // What draws a new buffer finishes before it is shown (implicit
            // synchronisation: `drm_gem_plane_helper_prepare_fb`). Once: a
            // job that comes after the commit is the caller's affair.
            let mut later = None;
            if !drawn {
                drawn = true;
                let mut fences = drawing(&old, new, &planes, &flags);
                let given = waits.iter().any(|f| !f.signaled());
                if given || !fences.is_empty() {
                    // The caller need not wait for either, if a thread does.
                    let first = touched.first().filter(|_| {
                        flags.nonblock && at_once.is_none() && !modeset.contains(&true)
                    });
                    if let Some(worker) = first.and_then(|c| self.worker(*c)) {
                        fences.extend(waits.iter().map(Arc::clone));
                        later = Some((worker, fences));
                    } else {
                        drop(guard);
                        if !waits.iter().all(|f| f.wait(s, DRAWN_WAIT_NS)) {
                            return Err(Errno::ETIMEDOUT);
                        }
                        for f in fences {
                            let _ = f.wait(s, DRAWN_WAIT_NS);
                        }
                        continue;
                    }
                }
            }
            // Room for each event first: a refusal leaves everything as
            // it was.
            let mut events: Vec<Event> = Vec::new();
            for i in &touched {
                if flags.event && new.crtcs[*i].active {
                    if let Err(e) = file.reserve_event(EVENT_LEN) {
                        for _ in events.iter().flatten() {
                            file.cancel_event(EVENT_LEN);
                        }
                        return Err(e);
                    }
                    let mut ev = alloc::vec![0u8; EVENT_LEN];
                    DrmEventVblank {
                        base: DrmEvent {
                            kind: DRM_EVENT_FLIP_COMPLETE,
                            length: 32,
                        },
                        user_data: flags.user_data,
                        tv_sec: 0,
                        tv_usec: 0,
                        sequence: 0,
                        crtc_id: self.crtcs[*i].id.0,
                    }
                    .encode(&mut ev);
                    events.push(Some((file.me.clone(), ev)));
                } else {
                    events.push(None);
                }
            }
            let mut work = Work {
                id,
                old,
                new: new.clone(),
                planes,
                modeset,
                touched,
                events,
                at_once,
                force: flags.force,
                kept: flags.kept,
            };
            if later.is_none() {
                self.carry_out(file.card.driver().as_ref(), s, &work);
            }
            self.orphans.fetch_and(!orphans, Ordering::AcqRel);
            *self.state.lock() = new.clone();
            let before: Vec<_> = {
                let mut shown = self.shown.lock();
                let new = work.planes.iter().map(|(_, fb)| fb.clone());
                shown
                    .iter_mut()
                    .zip(new)
                    .map(|(s, fb)| core::mem::replace(s, fb))
                    .collect()
            };
            if let Some((worker, waits)) = later {
                let card = Arc::clone(&file.card);
                self.put_off(
                    &worker,
                    Later {
                        card,
                        work,
                        waits,
                        before,
                    },
                );
                return Ok(());
            }
            let events = core::mem::take(&mut work.events);
            self.await_frame(new, id, &work.touched, events);
            drop(guard);
            break work.touched;
        };
        self.listen(&touched);
        if !flags.nonblock {
            self.wait(s, || !self.is_pending(id, &touched))?;
        }
        Ok(())
    }

    /// The planes `w` changes.
    pub(crate) fn planes_of(w: &Work) -> u64 {
        let planes = w.old.planes.iter().zip(&w.new.planes).enumerate();
        planes
            .filter(|(_, (a, b))| a != b)
            .fold(0, |set, (i, _)| set | plane_bit(i))
    }

    /// Whether a commit to one of `crtcs` has not been shown.
    fn is_busy(&self, crtcs: &[usize]) -> bool {
        crtcs.iter().any(|i| {
            let r = self.rt[*i].lock();
            r.late.is_some() || !r.pending.is_empty()
        })
    }

    /// Hands the buffers over and programs the display. The caller has the commit lock.
    pub(crate) fn carry_out(&self, driver: &dyn crate::DrmDriver, s: &Sleepable, w: &Work) {
        // Buffers a device reads without snooping the processor's caches are
        // cleaned before it looks (the producer's part of the hand-off,
        // docs/graphics/overview.md §4.4).
        for (i, (_, fb)) in w.planes.iter().enumerate() {
            if i < 64 && w.kept & (1 << i) != 0 {
                continue;
            }
            for g in fb.iter().flat_map(|f| f.gems.iter().flatten()) {
                if !g.placement().coherent {
                    driver.sync_for_device(g, 0..g.size());
                }
            }
        }
        if let Some(i) = w.at_once {
            self.program_plane(i, &w.old, &w.new, &w.planes);
        } else {
            self.program(s, &w.old, &w.new, &w.planes, &w.modeset, w.force);
        }
    }

    /// Commit `id` was programmed: the next frame of each controller in `touched` completes it.
    pub(crate) fn await_frame(&self, new: &State, id: u64, touched: &[usize], events: Vec<Event>) {
        for (i, event) in touched.iter().zip(events) {
            if new.crtcs[*i].active {
                self.rt[*i].lock().pending.push(Pending { id, event });
            }
        }
    }

    /// Has the frames of `crtcs` tell of themselves.
    pub(crate) fn listen(&self, crtcs: &[usize]) {
        for i in crtcs {
            if self.crtcs[*i].hw.vblank_interrupt() {
                self.crtcs[*i].hw.vblank_enable(true);
            } else {
                self.arm_timer(*i);
            }
        }
    }

    /// Whether the change from `old` to `new` is one of cursor plane `p`
    /// alone, on the controller it is on, that need not wait for a frame
    /// (`legacy_cursor_update`, `intel_legacy_cursor_update`).
    fn at_once(&self, p: usize, old: &State, new: &State) -> bool {
        let crtc = new.planes[p].crtc.or(old.planes[p].crtc);
        let others = |s: &State| {
            let mut planes = s.planes.clone();
            planes.swap_remove(p);
            planes
        };
        self.planes[p].hw.immediate()
            && old.planes[p].crtc.is_none_or(|c| Some(c) == crtc)
            && crtc.and_then(|c| self.crtc_index(c)).is_some_and(|c| {
                // One still to come that changes it too would undo this.
                let late = self.rt[c].lock().late.unwrap_or(0);
                new.crtcs[c].active && late & plane_bit(p) == 0
            })
            && old.crtcs == new.crtcs
            && old.conns == new.conns
            && others(old) == others(new)
    }

    /// The controllers a change reaches: its own, and those whose planes
    /// or connectors it moves.
    fn touched(
        &self,
        old: &State,
        new: &State,
        modeset: &[bool],
        force: Option<usize>,
    ) -> Vec<usize> {
        let mut t = alloc::vec![false; new.crtcs.len()];
        for (i, c) in new.crtcs.iter().enumerate() {
            t[i] = modeset[i] || *c != old.crtcs[i];
        }
        let mut mark = |id: Option<ObjId>| {
            if let Some(i) = id.and_then(|id| self.crtc_index(id)) {
                t[i] = true;
            }
        };
        for (a, b) in old.planes.iter().zip(&new.planes) {
            if a != b {
                mark(a.crtc);
                mark(b.crtc);
            }
        }
        for (a, b) in old.conns.iter().zip(&new.conns) {
            if a != b {
                mark(a.crtc);
                mark(b.crtc);
            }
        }
        if let Some(c) = force {
            t[c] = true;
        }
        t.iter()
            .enumerate()
            .filter(|(_, x)| **x)
            .map(|(i, _)| i)
            .collect()
    }

    /// Programs the hardware: encoders that stop, then planes, then
    /// controllers (which latch), then encoders that start.
    fn program(
        &self,
        s: &Sleepable,
        old: &State,
        new: &State,
        planes: &[(Visible, Option<Arc<crate::kms::Fb>>)],
        modeset: &[bool],
        force: Option<usize>,
    ) {
        let crtc_of = |id: Option<ObjId>| id.and_then(|id| self.crtc_index(id));
        let first_encoder = |k: usize| {
            self.connectors[k]
                .encoders
                .first()
                .map(|e| &self.encoders[*e])
        };
        for k in 0..new.conns.len() {
            let (a, b) = (&old.conns[k], &new.conns[k]);
            if let (Some(c), Some(e)) = (crtc_of(a.crtc), first_encoder(k)) {
                let stops = b.crtc != a.crtc || !new.crtcs[c].active || modeset[c];
                if old.crtcs[c].active && stops {
                    e.hw.disable(s);
                }
            }
        }
        for (i, p) in new.planes.iter().enumerate() {
            let touches_modeset = [crtc_of(old.planes[i].crtc), crtc_of(p.crtc)]
                .into_iter()
                .flatten()
                .any(|c| modeset[c]);
            // A flip to the buffer already shown still reaches a layer
            // that must be told to read it again.
            let forced = force.is_some() && force == crtc_of(p.crtc);
            if *p != old.planes[i] || touches_modeset || forced {
                self.program_plane(i, old, new, planes);
            }
        }
        for (i, c) in new.crtcs.iter().enumerate() {
            if *c != old.crtcs[i]
                || modeset[i]
                || force == Some(i)
                || self.touched_by_planes(old, new, i)
            {
                self.crtcs[i].hw.commit(&CrtcUpdate {
                    index: i,
                    old: &old.crtcs[i],
                    new: c,
                    modeset: modeset[i],
                    s: Some(s),
                });
            }
        }
        for k in 0..new.conns.len() {
            let (a, b) = (&old.conns[k], &new.conns[k]);
            if let (Some(c), Some(e)) = (crtc_of(b.crtc), first_encoder(k))
                && new.crtcs[c].active
                && (a.crtc != b.crtc || modeset[c])
                && let Some(m) = &new.crtcs[c].mode
            {
                e.hw.enable(s, c, m);
            }
        }
    }

    /// Programs plane `i`.
    fn program_plane(
        &self,
        i: usize,
        old: &State,
        new: &State,
        planes: &[(Visible, Option<Arc<crate::kms::Fb>>)],
    ) {
        self.planes[i].hw.commit(&PlaneUpdate {
            index: i,
            crtc: new.planes[i].crtc.and_then(|id| self.crtc_index(id)),
            mode: self.mode_size(new, new.planes[i].crtc),
            fb: planes[i].1.as_ref(),
            visible: planes[i].0,
            old: &old.planes[i],
            new: &new.planes[i],
        });
    }

    /// The size of the mode display controller `crtc` has in `state`.
    fn mode_size(&self, state: &State, crtc: Option<ObjId>) -> Option<(u32, u32)> {
        let mode = state.crtcs[self.crtc_index(crtc?)?].mode.as_ref()?;
        Some((mode.hdisplay.into(), mode.vdisplay.into()))
    }

    fn touched_by_planes(&self, old: &State, new: &State, crtc: usize) -> bool {
        let id = Some(self.crtcs[crtc].id);
        old.planes
            .iter()
            .zip(&new.planes)
            .any(|(a, b)| a != b && (a.crtc == id || b.crtc == id))
    }

    /// A frame of display controller `crtc` began at `now_ns`, on the
    /// platform clock (`sched::now_ns`, what a driver reads in its
    /// interrupt): completes
    /// what waited for it, sending each requester its event. A controller
    /// with a vertical blanking interrupt calls this from its interrupt
    /// thread, never from a filter: sending an event locks the kqueues
    /// that watch the file, which only a thread may do. The `Sleepable`
    /// is the proof of that; nothing here sleeps. (FreeBSD's LinuxKPI
    /// runs these drivers' handlers in an interrupt thread:
    /// `lkpi_request_irq`, `linux_interrupt.c`.)
    pub fn vblank(&self, thread: &Sleepable, crtc: usize, now_ns: u64) {
        self.vblank_with(thread, crtc, now_ns, true);
    }

    /// As [`Kms::vblank`], for a controller that reports separately when
    /// the hardware took a commit (a latch of shadowed registers, which
    /// can come a frame after the vertical blank): `flips` says whether
    /// the commits pending now were taken, and completes them only then.
    /// Those not taken complete at [`Kms::flip_done`], or at a later
    /// vertical blank that finds them taken. Completing a flip before the
    /// hardware reads the new buffer hands the old one back to the
    /// compositor while it is still on the screen, and the compositor
    /// draws into it: tearing (seen on the Orange Pi's komeda).
    pub fn vblank_with(&self, _thread: &Sleepable, crtc: usize, now_ns: u64, flips: bool) {
        let Some(rt) = self.rt.get(crtc) else { return };
        // Events carry `CLOCK_MONOTONIC` time, which compositors schedule
        // their next frame by: the platform counter runs from power-on (on
        // a board, through the firmware and every warm reset), so its time
        // was 39 minutes ahead on the Orange Pi and a compositor slept that
        // long for its next frame.
        let now_ns = uptime_of(now_ns);
        let (seq, pending) = {
            let mut r = rt.lock();
            r.seq += 1;
            r.last_ns = now_ns;
            // Events waiting on a frame count, those due now: sent in
            // place, each reserved, so nothing here allocates.
            let seq = r.seq;
            let mut i = 0;
            while i < r.waiters.len() {
                if r.waiters[i].target <= seq {
                    let w = r.waiters.swap_remove(i);
                    if let Some((file, mut ev)) = w.event {
                        stamp_wait_event(&mut ev, now_ns, seq, self.crtcs[crtc].id.0);
                        if let Some(f) = file.upgrade() {
                            f.send_reserved(ev);
                        }
                    }
                } else {
                    i += 1;
                }
            }
            let pending = if flips && !r.pending.is_empty() && self.crtcs[crtc].hw.taken() {
                core::mem::take(&mut r.pending)
            } else {
                Vec::new()
            };
            (seq, pending)
        };
        self.send_flips(crtc, now_ns, seq, pending);
        if self.crtcs[crtc].hw.vblank_interrupt() {
            let r = rt.lock();
            if r.pending.is_empty() && r.waiters.is_empty() {
                self.crtcs[crtc].hw.vblank_enable(false);
            }
        }
        self.done.wake_all();
    }

    /// The hardware of controller `crtc` took the commits pending on it
    /// at `now_ns` (platform clock, as for [`Kms::vblank`]): their events
    /// go, with the frame count of the last vertical blank. An interrupt that
    /// comes late, for a commit already completed, completes none that the
    /// hardware has yet to take ([`CrtcHw::taken`](crate::kms::CrtcHw::taken)).
    pub fn flip_done(&self, _thread: &Sleepable, crtc: usize, now_ns: u64) {
        let Some(rt) = self.rt.get(crtc) else { return };
        let now_ns = uptime_of(now_ns);
        let (seq, pending) = {
            let mut r = rt.lock();
            if r.pending.is_empty() || !self.crtcs[crtc].hw.taken() {
                return;
            }
            (r.seq, core::mem::take(&mut r.pending))
        };
        self.send_flips(crtc, now_ns, seq, pending);
        self.done.wake_all();
    }

    /// Sends each completed commit's flip event, stamped `now_ns`
    /// (uptime) and frame `seq`.
    fn send_flips(&self, crtc: usize, now_ns: u64, seq: u64, pending: Vec<Pending>) {
        let id = self.crtcs[crtc].id.0;
        for p in pending {
            if let Some((file, mut ev)) = p.event {
                let v = DrmEventVblank {
                    base: DrmEvent {
                        kind: DRM_EVENT_FLIP_COMPLETE,
                        length: 32,
                    },
                    user_data: u64_at(&ev, 8),
                    tv_sec: u32::try_from(now_ns / 1_000_000_000).unwrap_or(u32::MAX),
                    tv_usec: u32::try_from(now_ns % 1_000_000_000 / 1000).unwrap_or(0),
                    sequence: u32::try_from(seq & 0xffff_ffff).unwrap_or(0),
                    crtc_id: id,
                };
                v.encode(&mut ev);
                if let Some(f) = file.upgrade() {
                    f.send_reserved(ev);
                }
            }
        }
    }

    /// Tells the layers that show framebuffer `fb` that its contents
    /// changed (the dirty-framebuffer call: for hardware that does not
    /// scan the buffer by itself, this is when it reads it).
    pub(crate) fn refresh(&self, s: &Sleepable, fb: ObjId) {
        // A commit still to come is to read the buffer first.
        let settled = || self.rt.iter().all(|r| r.lock().late.is_none());
        let _guard = loop {
            let guard = self.commit_lock.lock(s);
            if settled() {
                break guard;
            }
            drop(guard);
            if self.wait(s, settled).is_err() {
                return;
            }
        };
        let st = self.state.lock().clone();
        let shown = self.shown.lock().clone();
        for (i, p) in st.planes.iter().enumerate() {
            if p.fb != Some(fb) {
                continue;
            }
            let Some(buf) = &shown[i] else { continue };
            let Some(c) = p.crtc.and_then(|id| self.crtc_index(id)) else {
                continue;
            };
            let crtc_state = kms_check::CrtcState {
                active: st.crtcs[c].active,
                mode: st.crtcs[c].mode,
            };
            let caps = PlaneCaps {
                possible_crtcs: self.planes[i].possible_crtcs,
                formats: self.planes[i].hw.formats(),
                scale: self.planes[i].hw.scale(),
            };
            let info = FbInfo {
                id: buf.id,
                format: buf.format,
                modifier: buf.modifier,
                width: buf.width,
                height: buf.height,
            };
            let ps = PlaneState {
                crtc: p.crtc,
                fb: Some(info),
                src: p.src,
                dst: p.dst,
            };
            let Ok(visible) = check_plane(
                &caps,
                &ps,
                Some((u32::try_from(c).unwrap_or(32), &crtc_state)),
            ) else {
                continue;
            };
            self.planes[i].hw.commit(&PlaneUpdate {
                index: i,
                crtc: Some(c),
                mode: self.mode_size(&st, p.crtc),
                fb: Some(buf),
                visible,
                old: p,
                new: p,
            });
        }
    }

    /// The number of frames display controller `crtc` has had.
    #[must_use]
    pub fn frames(&self, crtc: usize) -> u64 {
        self.rt.get(crtc).map_or(0, |r| r.lock().seq)
    }

    /// Starts the frame timer of `crtc` if it is not running.
    pub(crate) fn arm_timer(&self, crtc: usize) {
        let Some(env) = crate::env() else { return };
        let frame = {
            let st = self.state.lock();
            st.crtcs[crtc].mode.map_or(0, |m| m.frame_ns())
        };
        let frame = if frame == 0 { DEFAULT_FRAME_NS } else { frame };
        let mut r = self.rt[crtc].lock();
        if (r.pending.is_empty() && r.waiters.is_empty()) || r.armed {
            return;
        }
        r.armed = true;
        let unit = usize::try_from(self.unit.load(Ordering::Relaxed)).unwrap_or(0);
        let ticker = r.ticker.get_or_insert_with(env.ticker);
        ticker.arm(frame, tick, (unit << 8) | crtc);
    }

    /// If `driver` says the display reads no client's buffer any more, goes back to the state
    /// the card was made with and drops the framebuffers kept for the display.
    pub(crate) fn release_display(&self, s: &Sleepable, driver: impl FnOnce() -> bool) {
        let _guard = self.commit_lock.lock(s);
        if !driver() {
            return;
        }
        *self.state.lock() = self.initial.clone();
        self.orphans.store(0, Ordering::Release);
        for p in &self.planes {
            p.hw.release();
        }
        let gone: Vec<_> = self
            .shown
            .lock()
            .iter_mut()
            .filter_map(Option::take)
            .collect();
        drop(gone);
    }

    /// Stops the frame timers and ends every wait: the device is going.
    pub(crate) fn shutdown(&self) {
        for rt in &self.rt {
            let mut r = rt.lock();
            if let Some(t) = &r.ticker {
                t.cancel();
            }
            r.armed = false;
            // Reserved events go unsent; their files are closing.
            r.pending.clear();
        }
        self.done.wake_all();
    }
}

/// `new` with the planes in `orphans`, a bit each, off, but for those that
/// it changes itself.
fn without(orphans: u64, old: &State, new: &State) -> State {
    let mut new = new.clone();
    for (i, (p, was)) in new.planes.iter_mut().zip(&old.planes).enumerate().take(64) {
        if orphans & (1 << i) != 0 && p == was {
            *p = crate::kms::PlaneSt {
                extra: core::mem::take(&mut p.extra),
                ..Default::default()
            };
        }
    }
    new
}

/// Fills in the time, count and controller of a wait event built in
/// advance: a vertical blanking event (`WAIT_VBLANK`, whose time is in
/// seconds and microseconds) or a sequence event (`CRTC_QUEUE_SEQUENCE`,
/// in nanoseconds), by its type.
/// `platform_ns`, a time on the platform clock (`sched::now_ns`), on the
/// environment's uptime clock (`CLOCK_MONOTONIC`): the same distance in
/// the past. Without a platform clock (host tests) the time is now.
fn uptime_of(platform_ns: u64) -> u64 {
    let Some(env) = crate::env() else {
        return platform_ns;
    };
    let up = (env.now_ns)();
    let platform_now = sched::now_ns();
    if platform_now == 0 {
        return up;
    }
    shift_to_uptime(up, platform_now, platform_ns)
}

/// `platform_ns` moved onto the uptime clock, which reads `up` while the
/// platform clock reads `platform_now`: as far before `up` as it was
/// before `platform_now`.
pub(crate) fn shift_to_uptime(up: u64, platform_now: u64, platform_ns: u64) -> u64 {
    up.saturating_sub(platform_now.saturating_sub(platform_ns))
}

fn stamp_wait_event(ev: &mut [u8], now_ns: u64, seq: u64, crtc: u32) {
    let kind = u32::from_ne_bytes([ev[0], ev[1], ev[2], ev[3]]);
    if kind == DRM_EVENT_CRTC_SEQUENCE {
        let user_data = u64_at(ev, 8);
        DrmEventCrtcSequence {
            base: DrmEvent { kind, length: 32 },
            user_data,
            time_ns: i64::try_from(now_ns).unwrap_or(i64::MAX),
            sequence: seq,
        }
        .encode(ev);
    } else {
        let user_data = u64_at(ev, 8);
        DrmEventVblank {
            base: DrmEvent { kind, length: 32 },
            user_data,
            tv_sec: u32::try_from(now_ns / 1_000_000_000).unwrap_or(u32::MAX),
            tv_usec: u32::try_from(now_ns % 1_000_000_000 / 1000).unwrap_or(0),
            sequence: u32::try_from(seq & 0xffff_ffff).unwrap_or(0),
            crtc_id: crtc,
        }
        .encode(ev);
    }
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut x = [0u8; 8];
    x.copy_from_slice(&b[at..at + 8]);
    u64::from_ne_bytes(x)
}

/// The frame timer's handler.
fn tick(s: &Sleepable, arg: usize) {
    let (unit, crtc) = (u32::try_from(arg >> 8).unwrap_or(0), arg & 0xff);
    let Some(card) = crate::card::card_by_unit(unit) else {
        return;
    };
    let Some(k) = card.driver().kms() else { return };
    if crate::env().is_none() {
        return;
    }
    if let Some(r) = k.rt.get(crtc) {
        r.lock().armed = false;
    }
    k.vblank(s, crtc, sched::now_ns());
    // More waiting: another frame.
    k.arm_timer(crtc);
}
