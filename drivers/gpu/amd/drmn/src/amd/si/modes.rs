// SPDX-License-Identifier: BSD-2-Clause
//! Which mode a D700's display is to run and what it is to show
//! (docs/graphics/southern-islands.md §12.4). Programs set modes; the console comes
//! back, in the firmware's mode, whenever none shows anything, and that is
//! said where nothing can wait. So what is wanted is kept here, and a thread
//! that can wait has the hardware follow.

use alloc::vec::Vec;

use abi::drm::DRM_MODE_TYPE_PREFERRED;
use amdgpu::si::scanout::Layout;
use kms_check::Mode;

/// Whether two modes are the same but for their names.
pub(crate) fn same(a: &Mode, b: &Mode) -> bool {
    let timing = |m: &Mode| {
        (
            m.clock_khz,
            [m.hdisplay, m.hsync_start, m.hsync_end, m.htotal],
            [m.vdisplay, m.vsync_start, m.vsync_end, m.vtotal],
            m.flags,
        )
    };
    timing(a) == timing(b)
}

fn size(m: &Mode) -> (u32, u32) {
    (m.hdisplay.into(), m.vdisplay.into())
}

/// The vertical blank, in nanoseconds.
pub(crate) fn blank_ns(m: &Mode) -> u64 {
    let lines = u64::from(m.vtotal.saturating_sub(m.vdisplay));
    lines * u64::from(m.htotal) * 1_000_000 / u64::from(m.clock_khz.max(1))
}

/// Which of a monitor's `modes` are offered, the one to run first and
/// preferred: those no bigger than `firmware`'s mode, whose picture the
/// console's is. `fastest` is the highest pixel clock, if power management can
/// be told of a mode; else none may ask more of the display than the
/// firmware's did, for the memory's clock is changed in a blank as long.
pub(crate) fn offered(
    modes: &[Mode],
    firmware: &Mode,
    fastest: Option<u32>,
    carries: impl Fn(&Mode) -> bool,
) -> Vec<Mode> {
    let mut all: Vec<Mode> = modes
        .iter()
        .filter(|m| {
            let paced = match fastest {
                Some(fastest) => m.clock_khz <= fastest,
                None => m.clock_khz <= firmware.clock_khz && blank_ns(m) >= blank_ns(firmware),
            };
            paced
                && m.hdisplay <= firmware.hdisplay
                && m.vdisplay <= firmware.vdisplay
                && carries(m)
        })
        .copied()
        .collect();
    let first = all
        .iter()
        .position(|m| same(m, firmware))
        .or_else(|| {
            all.iter()
                .position(|m| m.kind & DRM_MODE_TYPE_PREFERRED != 0)
        })
        .unwrap_or(0);
    if let Some(head) = all.get_mut(..=first) {
        head.rotate_right(1);
    }
    for (n, m) in all.iter_mut().enumerate() {
        m.kind &= !DRM_MODE_TYPE_PREFERRED;
        if n == 0 {
            m.kind |= DRM_MODE_TYPE_PREFERRED;
        }
    }
    all
}

/// What is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    /// The firmware's picture.
    Console,
    /// A program's, by where it starts in video memory.
    Frame {
        at: u64,
        pitch: u32,
        size: (u32, u32),
        layout: Layout,
    },
}

/// The display's mode and surface, as wanted and as they are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Modes {
    firmware: Mode,
    /// The last a program set.
    wanted: Mode,
    /// What the controller runs; `None` while that is being set, or if it was
    /// not.
    running: Option<Mode>,
    surface: Surface,
}

impl Modes {
    pub(crate) fn new(firmware: Mode) -> Self {
        Self {
            firmware,
            wanted: firmware,
            running: Some(firmware),
            surface: Surface::Console,
        }
    }

    /// The first monitor of a card whose firmware found none: `mode` is what
    /// the console is shown in from now on, as the firmware's would be.
    /// Nothing runs yet.
    pub(crate) fn adopt(&mut self, mode: Mode) {
        if same(&self.wanted, &self.firmware) {
            self.wanted = mode;
        }
        self.firmware = mode;
        self.running = None;
    }

    pub(crate) fn firmware(&self) -> &Mode {
        &self.firmware
    }

    pub(crate) fn running(&self) -> Option<Mode> {
        self.running
    }

    /// A program set `mode`, or turned the display off.
    pub(crate) fn want(&mut self, mode: Option<&Mode>) {
        match mode {
            Some(mode) => self.wanted = *mode,
            None => self.surface = Surface::Console,
        }
    }

    /// `surface` is to be shown. Whether it can be now: a frame of another
    /// size than the running mode's waits for its mode. The console does not,
    /// for what was shown before it may be gone.
    pub(crate) fn show(&mut self, surface: Surface) -> bool {
        self.surface = surface;
        self.fits()
    }

    /// Whether what is to be shown is of the running mode's size.
    pub(crate) fn fits(&self) -> bool {
        match self.surface {
            Surface::Console => true,
            Surface::Frame { size: of, .. } => self.running.is_some_and(|m| size(&m) == of),
        }
    }

    pub(crate) fn surface(&self) -> Surface {
        self.surface
    }

    /// The mode to run, of the `offered` ones: the first if the monitor has
    /// not the one wanted.
    pub(crate) fn target(&self, offered: &[Mode]) -> Option<Mode> {
        let wanted = match self.surface {
            Surface::Console => self.firmware,
            Surface::Frame { .. } => self.wanted,
        };
        let known = offered.iter().find(|m| same(m, &wanted));
        known.or(offered.first()).copied()
    }

    /// The mode to set, if another runs than is wanted.
    pub(crate) fn due(&self, offered: &[Mode]) -> Option<Mode> {
        self.target(offered)
            .filter(|t| !self.running.is_some_and(|r| same(&r, t)))
    }

    /// The controller is being set to `mode`: frames of its size are its.
    pub(crate) fn begin(&mut self) {
        self.running = None;
    }

    pub(crate) fn end(&mut self, mode: &Mode) {
        self.running = Some(*mode);
    }

    /// Whether `mode` can show what is to be shown.
    pub(crate) fn suits(&self, mode: &Mode) -> bool {
        match self.surface {
            Surface::Console => true,
            Surface::Frame { size: of, .. } => size(mode) == of,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(w: u16, h: u16, clock_khz: u32, blank: u16) -> Mode {
        Mode {
            clock_khz,
            hdisplay: w,
            hsync_start: w + 48,
            hsync_end: w + 80,
            htotal: w + 160,
            vdisplay: h,
            vsync_start: h + 3,
            vsync_end: h + 8,
            vtotal: h + blank,
            ..Mode::default()
        }
    }
    fn quad() -> Mode {
        mode(2560, 1440, 241_500, 41)
    }
    fn full() -> Mode {
        mode(1920, 1080, 148_500, 45)
    }
    fn frame(size: (u32, u32)) -> Surface {
        Surface::Frame {
            at: 0x100_0000,
            pitch: size.0,
            size,
            layout: Layout::Rows,
        }
    }

    #[test]
    fn the_first_monitors_mode_is_the_consoles() {
        // Nothing was ever shown: the mode is a limit only.
        let mut m = Modes::new(quad());
        m.begin();
        m.adopt(full());
        assert!(same(&m.due(&[full()]).unwrap(), &full()));
        m.end(&full());
        assert!(m.due(&[full()]).is_none());
        // What a program set before stays its own.
        let mut m = Modes::new(quad());
        m.begin();
        let slow = mode(1280, 720, 74_250, 30);
        m.want(Some(&slow));
        m.adopt(full());
        assert!(same(&m.target(&[full(), slow]).unwrap(), &full()));
        m.show(frame((1280, 720)));
        assert!(same(&m.target(&[full(), slow]).unwrap(), &slow));
    }

    #[test]
    fn only_modes_no_harder_than_the_firmwares_are_offered_its_own_first() {
        let mut fast = quad();
        fast.clock_khz = 586_000;
        fast.kind = DRM_MODE_TYPE_PREFERRED;
        let short = mode(1920, 1080, 240_000, 10);
        let wide = mode(3440, 1000, 200_000, 60);
        let odd = mode(720, 480, 27_000, 45);
        let all = [fast, full(), short, wide, odd, quad()];
        let some = offered(&all, &quad(), None, |m| m.hdisplay != 720);
        assert_eq!(some.len(), 2);
        assert!(same(&some[0], &quad()) && same(&some[1], &full()));
        assert_ne!(some[0].kind & DRM_MODE_TYPE_PREFERRED, 0);
        assert_eq!(some[1].kind & DRM_MODE_TYPE_PREFERRED, 0);
        // A monitor without it, and one with none that will do.
        let some = offered(&[fast, full()], &quad(), None, |_| true);
        assert!(some.len() == 1 && same(&some[0], &full()));
        assert_ne!(some[0].kind & DRM_MODE_TYPE_PREFERRED, 0);
        assert!(offered(&[fast], &quad(), None, |_| true).is_empty());

        // Where power management is told, all but the wide one, and the
        // firmware's is still first.
        let some = offered(&all, &quad(), Some(600_000), |_| true);
        assert_eq!(some.len(), 5);
        assert!(same(&some[0], &quad()));
        assert!(some.iter().any(|m| same(m, &fast)));
        assert_eq!(offered(&all, &quad(), Some(500_000), |_| true).len(), 4);
    }

    #[test]
    fn a_frame_waits_for_its_mode_and_the_console_for_nothing() {
        let offered = [quad(), full()];
        let mut m = Modes::new(quad());
        assert!(m.due(&offered).is_none());
        // The firmware's mode set again is no change.
        assert!(m.show(frame((2560, 1440))));
        m.want(Some(&quad()));
        assert!(m.due(&offered).is_none());

        // The plane comes first, then the mode.
        assert!(!m.show(frame((1920, 1080))));
        assert!(m.due(&offered).is_none());
        m.want(Some(&full()));
        let due = m.due(&offered).unwrap();
        assert!(same(&due, &full()) && m.suits(&due));
        m.begin();
        assert!(!m.fits());
        m.end(&due);
        assert!(m.fits() && m.due(&offered).is_none());

        // The program goes, and one comes back to the mode it had.
        assert!(m.show(Surface::Console));
        let due = m.due(&offered).unwrap();
        assert!(same(&due, &quad()));
        m.end(&due);
        assert!(!m.show(frame((1920, 1080))));
        assert!(same(&m.due(&offered).unwrap(), &full()));
        // Turned off.
        m.want(None);
        assert_eq!(m.surface(), Surface::Console);
        assert!(m.due(&offered).is_none());
    }

    #[test]
    fn another_monitor_gets_a_mode_it_has() {
        let mut m = Modes::new(quad());
        m.show(frame((2560, 1440)));
        let due = m.due(&[full()]).unwrap();
        assert!(same(&due, &full()) && !m.suits(&due));
        assert!(m.due(&[]).is_none());
    }
}
