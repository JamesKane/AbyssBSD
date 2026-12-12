// SPDX-License-Identifier: BSD-2-Clause
//! Reading [`Inputs`] from a live codec, with the questions `hdaa` asks
//! (`hdaa_audio_parse`, `hdaa_widget_parse`).

use alloc::string::String;
use alloc::vec::Vec;

use super::{Inputs, RawPin, RawWidget};
use crate::graph::{Codec, GraphError, WidgetKind, read_function};
use crate::verb::{self, INVALID};

fn ask(codec: &mut dyn Codec, v: u32) -> Result<u32, GraphError> {
    match codec.command(v) {
        Some(r) if r != INVALID => Ok(r),
        _ => Err(GraphError::NoResponse { verb: v }),
    }
}

/// Reads function group `afg` of codec `cad` into [`Inputs`].
///
/// `codec_name` and `card_id` come from outside the codec (its name table
/// and the controller's PCI subsystem).
///
/// # Errors
///
/// [`GraphError`] when the codec stops answering a question the walk needs.
pub fn read_inputs(
    codec: &mut dyn Codec,
    cad: u8,
    afg: u8,
    codec_name: &str,
    card_id: u32,
) -> Result<Inputs, GraphError> {
    let function = read_function(codec, cad, afg)?;
    let vendor = ask(codec, verb::get_parameter(cad, 0, verb::PARAM_VENDOR_ID))?;
    // The function group's defaults; a codec that does not answer has none.
    let mut param = |p: u8| {
        codec
            .command(verb::get_parameter(cad, afg, p))
            .filter(|&r| r != INVALID)
            .unwrap_or(0)
    };
    let stream_formats = param(verb::PARAM_SUPP_STREAM_FORMATS);
    let pcm_size_rate = param(verb::PARAM_SUPP_PCM_SIZE_RATE);
    let out_amp_cap = param(verb::PARAM_OUTPUT_AMP_CAP);
    let in_amp_cap = param(verb::PARAM_INPUT_AMP_CAP);
    let mut widgets: Vec<RawWidget> = Vec::with_capacity(function.widgets.len());
    for w in &function.widgets {
        let mut raw = RawWidget {
            nid: w.nid,
            caps: w.caps,
            conns: w.connections.clone(),
            ..RawWidget::default()
        };
        let mut get = |p: u8| {
            codec
                .command(verb::get_parameter(cad, w.nid, p))
                .filter(|&r| r != INVALID)
                .unwrap_or(0)
        };
        if w.caps & (1 << 3) != 0 {
            raw.out_amp_cap = get(verb::PARAM_OUTPUT_AMP_CAP);
            raw.in_amp_cap = get(verb::PARAM_INPUT_AMP_CAP);
        }
        if w.caps & (1 << 4) != 0 && matches!(w.kind, WidgetKind::Output | WidgetKind::Input) {
            raw.stream_formats = get(verb::PARAM_SUPP_STREAM_FORMATS);
            raw.pcm_size_rate = get(verb::PARAM_SUPP_PCM_SIZE_RATE);
        }
        if w.caps & (1 << 5) != 0 && matches!(w.kind, WidgetKind::Output | WidgetKind::Input) {
            let r = codec
                .command(verb::get_stripe_control(cad, w.nid))
                .filter(|&r| r != INVALID)
                .unwrap_or(0);
            raw.stripe_cap = (r >> 20) as u8;
        }
        if w.kind == WidgetKind::Pin {
            let cap = codec
                .command(verb::get_parameter(cad, w.nid, verb::PARAM_PIN_CAP))
                .filter(|&r| r != INVALID)
                .unwrap_or(0);
            let ctrl = codec
                .command(verb::get_pin_widget_control(cad, w.nid))
                .filter(|&r| r != INVALID)
                .unwrap_or(0);
            let eapd = if cap & (1 << 16) != 0 {
                codec
                    .command(verb::get_eapd_btl(cad, w.nid))
                    .filter(|&r| r != INVALID)
                    .unwrap_or(0)
            } else {
                0
            };
            raw.pin = Some(RawPin {
                config: w.config_default,
                cap,
                ctrl,
                eapd,
            });
        }
        widgets.push(raw);
    }
    Ok(Inputs {
        afg,
        codec_id: vendor,
        subsystem: function.subsystem,
        card_id,
        codec_name: String::from(codec_name),
        stream_formats,
        pcm_size_rate,
        out_amp_cap,
        in_amp_cap,
        widgets,
    })
}
