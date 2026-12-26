// SPDX-License-Identifier: BSD-2-Clause
//! The configuration of an audio function group: which pins belong
//! together, which converters serve them, which amplifier controls make up
//! each sound device's mixer, and what to write to the pins.
//!
//! This is a pure model of what FreeBSD 15.1's `hdaa_configure()`
//! (`sys/dev/sound/pci/hda/hdaa.c`) decides. It takes what the codec
//! reports ([`Inputs`], read from a live codec by [`read_inputs`] or built
//! by a test) and runs the same passes in the same order:
//!
//! 1. widget parse (`hdaa_widget_parse`) with the built-in patches
//!    (`hdaa_patch`) and the type and name pass (`hdaa_audio_postprocess`);
//! 2. amplifier controls (`hdaa_audio_ctl_parse`);
//! 3. `disable_nonaudio` and `disable_useless`;
//! 4. pin associations (`hdaa_audio_as_parse`);
//! 5. the tree (`hdaa_audio_build_tree`): the traces from pins to
//!    converters, the second converter pair, and the monitor and beep paths;
//! 6. `disable_unas`, `disable_notselected`, `disable_useless`,
//!    `disable_crossas`, `disable_useless`;
//! 7. channels (`hdaa_audio_bind_as`), signal source names
//!    (`hdaa_audio_assign_names`), sound devices (`hdaa_prepare_pcms`);
//! 8. mixer assignment (`hdaa_audio_assign_mixers`);
//! 9. pin controls (`hdaa_audio_prepare_pin_ctrl`) and the commit
//!    (`hdaa_audio_ctl_commit`, the selector part of
//!    `hdaa_audio_widget_commit`);
//! 10. each sound device's name and its OSS mixer as attach leaves it
//!     (`hdaa_pcm_probe`, `hdaa_audio_ctl_ossmixer_init`, the mixer core's
//!     defaults, `hdaa_audio_ctl_set_defaults`).
//!
//! It does not write to a codec; [`Config`] holds the words to write
//! (pin controls, selector choices, amplifier gains) for the driver to
//! send.
//!
//! Left out on purpose, with the reason: the per-codec connection and
//! widget tweaks of `hdaa_patch` for codecs the project has no hardware
//! for (AD1983, AD1986A, AD1981HD, ALC269, CX2058x, VT1708S); the
//! board-specific quirk rows (GPIO and enable lines for named laptops and
//! boards) and pin patches but for the machines in `parse::gpio_for` and
//! `parse::pin_groups`;
//! device hints (`hdaa_local_patch`); and `hdaa_patch_direct`,
//! which pokes vendor registers. None of them applies to Realtek ALC1220
//! with subsystem 0x1458a0c3, the codec this model is proven against.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "node numbers are eight bits, OSS device numbers are below 25, \
              percentages are at most 100, and amplifier fields are seven bits"
)]

mod ctl;
mod dump;
mod gpio;
mod jack;
mod mixer;
mod model;
mod names;
mod parse;
mod passes;
mod pins;
mod read;
mod trace;

#[cfg(test)]
mod tests;

use alloc::string::String;
use alloc::vec::Vec;

pub use dump::{bits_text, gpio_config_text, gpio_state_text, pin_config_text, quirks_text};
pub use gpio::GpioPins;
pub use jack::Presence;
pub use model::{
    AmpRegister, AmpSetting, Assoc, Bind, Chan, Conn, Ctl, Dir, Location, MAX_DEPTH, Mixer, Nid,
    Pcm, Pin, Widget, oss,
};
pub use pins::{JackSense, pin_ctrl};
pub use read::read_inputs;

/// Quirk bits (`HDAA_QUIRK_*`).
pub mod quirk {
    /// Software PCM volume.
    pub const SOFT_PCM_VOLUME: u32 = 1 << 9;
    /// Fixed sample rate.
    pub const FIXED_RATE: u32 = 1 << 10;
    /// Offer only stereo and wider formats.
    pub const FORCE_STEREO: u32 = 1 << 11;
    /// External amplifier enable is inverted.
    pub const EAPD_INVERTED: u32 = 1 << 12;
    /// Jack sense is inverted.
    pub const SENSE_INVERTED: u32 = 1 << 14;
    /// Input reference voltage 50%.
    pub const IVREF50: u32 = 1 << 26;
    /// Input reference voltage 80%.
    pub const IVREF80: u32 = 1 << 27;
    /// Input reference voltage 100%.
    pub const IVREF100: u32 = 1 << 28;
    /// Output reference voltage 50%.
    pub const OVREF50: u32 = 1 << 29;
    /// Output reference voltage 80%.
    pub const OVREF80: u32 = 1 << 30;
    /// Output reference voltage 100%.
    pub const OVREF100: u32 = 1 << 31;
    /// Any input reference voltage.
    pub const IVREF: u32 = IVREF50 | IVREF80 | IVREF100;
    /// Any output reference voltage.
    pub const OVREF: u32 = OVREF50 | OVREF80 | OVREF100;
}

/// One widget as the codec reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawWidget {
    /// Node number.
    pub nid: Nid,
    /// Audio widget capabilities.
    pub caps: u32,
    /// Connection list, expanded.
    pub conns: Vec<Nid>,
    /// Output amplifier capabilities, read only if `caps` has the amplifier
    /// override bit (else 0, and the function group's apply).
    pub out_amp_cap: u32,
    /// Input amplifier capabilities, likewise.
    pub in_amp_cap: u32,
    /// Supported stream formats, read only if `caps` has the format
    /// override bit.
    pub stream_formats: u32,
    /// Supported PCM sizes and rates, likewise.
    pub pcm_size_rate: u32,
    /// Stripe control response shifted down by 20 (converters with the
    /// stripe bit), else 0.
    pub stripe_cap: u8,
    /// Pin registers, for a pin complex.
    pub pin: Option<RawPin>,
}

/// A pin's registers as the codec reports them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawPin {
    /// Default configuration.
    pub config: u32,
    /// Pin capabilities.
    pub cap: u32,
    /// Pin widget control, as found.
    pub ctrl: u32,
    /// The external amplifier register's response, read only if the pin
    /// capabilities say it has one.
    pub eapd: u32,
}

/// Everything the configuration needs to know about a function group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    /// The function group's node number.
    pub afg: Nid,
    /// Vendor and device as `vendor << 16 | device`.
    pub codec_id: u32,
    /// The codec's subsystem ID.
    pub subsystem: u32,
    /// The controller's subsystem as `subdevice << 16 | subvendor` (the
    /// quirk tables' "card").
    pub card_id: u32,
    /// The codec's marketing name (`Realtek ALC1220`), which prefixes every
    /// sound device name.
    pub codec_name: String,
    /// The function group's default supported stream formats.
    pub stream_formats: u32,
    /// The function group's default supported PCM sizes and rates.
    pub pcm_size_rate: u32,
    /// The function group's default output amplifier capabilities.
    pub out_amp_cap: u32,
    /// The function group's default input amplifier capabilities.
    pub in_amp_cap: u32,
    /// The widgets, in node order, nodes consecutive from the first.
    pub widgets: Vec<RawWidget>,
}

/// The configuration of one audio function group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The codec's vendor and device.
    pub codec_id: u32,
    /// The codec's subsystem.
    pub subsystem: u32,
    /// Quirk bits in force ([`quirk`]).
    pub quirks: u32,
    /// What the general purpose pins are to do, three bits for each
    /// ([`gpio`]); 0 leaves them as the firmware did.
    pub gpio: u32,
    /// First widget's node number.
    pub first_nid: Nid,
    /// All widgets, enabled or not, in node order.
    pub widgets: Vec<Widget>,
    /// All amplifier controls.
    pub ctls: Vec<Ctl>,
    /// All associations, in order of their numbers.
    pub assocs: Vec<Assoc>,
    /// All channels.
    pub chans: Vec<Chan>,
    /// The sound devices.
    pub pcms: Vec<Pcm>,
    /// Each sound device's mixer state, which the setters change.
    pub(crate) mix: Vec<mixer::MixState>,
    pub(crate) codec_name: String,
    pub(crate) afg_stream_formats: u32,
    pub(crate) afg_pcm_size_rate: u32,
    /// Recursive steps taken so far; see [`Config::spend`].
    pub(crate) steps: u32,
}

/// The most recursive steps a whole configuration may take. The traces
/// recurse to a fixed depth over connection lists the codec supplies; a
/// hostile graph could make that exponential, so the model stops looking
/// (and so finds nothing more) after this many. Real codecs use a few
/// thousand.
const STEP_LIMIT: u32 = 1 << 20;

impl Config {
    /// Counts one recursive step; false once the budget is gone.
    pub(crate) fn spend(&mut self) -> bool {
        self.steps = self.steps.saturating_add(1);
        self.steps <= STEP_LIMIT
    }

    /// Runs the passes over `inputs`.
    #[must_use]
    pub fn build(inputs: &Inputs) -> Self {
        let mut c = Self::parse(inputs);
        c.ctl_parse();
        c.disable_nonaudio();
        c.disable_useless();
        c.as_parse();
        c.build_tree();
        c.disable_unas();
        c.disable_notselected();
        c.disable_useless();
        c.disable_crossas();
        c.disable_useless();
        c.bind_as();
        c.assign_names();
        c.prepare_pcms();
        c.assign_mixers();
        c.prepare_pin_ctrl();
        c.commit();
        c.finish_pcms();
        c
    }

    /// The widget with node number `nid`.
    #[must_use]
    pub fn widget(&self, nid: Nid) -> Option<&Widget> {
        self.index_of(nid).map(|i| &self.widgets[i])
    }

    /// The index of node `nid` in [`Config::widgets`].
    #[must_use]
    pub fn index_of(&self, nid: Nid) -> Option<usize> {
        let i = usize::from(nid).checked_sub(usize::from(self.first_nid))?;
        (i < self.widgets.len()).then_some(i)
    }

    /// The path of nodes, pin first, converter last, that carries the signal
    /// of the pin with sequence number `seq` of association `assoc` (the
    /// widgets bound to that pin, followed by the selected or only enabled
    /// connection).
    #[must_use]
    pub fn path(&self, assoc: usize, seq: usize) -> Vec<Nid> {
        trace::path(self, assoc, seq)
    }

    /// The pin control words to write: `(pin, control)` for every pin and
    /// beep input.
    #[must_use]
    pub fn pin_controls(&self) -> Vec<(Nid, u32)> {
        self.widgets
            .iter()
            .filter_map(|w| w.pin.map(|p| (w.nid, p.ctrl)))
            .collect()
    }

    /// The selector choices to write: `(widget, connection index)` for each
    /// widget with a connection list (`hdaa_widget_connection_select`).
    #[must_use]
    pub fn selections(&self) -> Vec<(Nid, usize)> {
        self.widgets
            .iter()
            .filter(|w| !w.conns.is_empty())
            .filter_map(|w| w.selected.map(|s| (w.nid, s)))
            .collect()
    }

    /// Pins worth watching for presence (`hdaa_sense_init` and
    /// `hdaa_presence_handler`): the enabled pins that can detect presence
    /// and whose default configuration does not say jack detection is
    /// unreliable (miscellaneous bit 0).
    #[must_use]
    pub fn jack_sense_candidates(&self) -> Vec<JackSense> {
        pins::jack_sense(self)
    }

    /// The sound devices' control assignment, for a mixer driver: the
    /// controls of widget index `widget` that belong to sound device `pcm`
    /// and serve OSS device `dev`.
    #[must_use]
    pub fn controls_for(&self, pcm: usize, dev: u8) -> Vec<usize> {
        mixer::controls_for(self, pcm, dev)
    }
}
