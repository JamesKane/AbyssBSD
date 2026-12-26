// SPDX-License-Identifier: BSD-2-Clause
//! Verbs and the parameters they read (specification section 7).

#![allow(
    clippy::cast_possible_truncation,
    reason = "each cast takes one field of a 32-bit word"
)]

/// A response that never came, or came all ones (`HDA_INVALID`).
pub const INVALID: u32 = 0xffff_ffff;

/// A verb to codec `cad`, node `nid`, with a 12-bit verb and an 8-bit
/// payload.
#[must_use]
pub const fn verb12(cad: u8, nid: u8, verb: u16, payload: u8) -> u32 {
    (cad as u32) << 28 | (nid as u32) << 20 | ((verb as u32) & 0xfff) << 8 | payload as u32
}

/// A verb with a 4-bit verb and a 16-bit payload.
#[must_use]
pub const fn verb4(cad: u8, nid: u8, verb: u8, payload: u16) -> u32 {
    (cad as u32) << 28 | (nid as u32) << 20 | ((verb as u32) & 0xf) << 16 | payload as u32
}

/// Get Parameter (`HDA_CMD_GET_PARAMETER`).
#[must_use]
pub const fn get_parameter(cad: u8, nid: u8, param: u8) -> u32 {
    verb12(cad, nid, 0xf00, param)
}

/// Get Connection List Entry, from entry `index`.
#[must_use]
pub const fn get_conn_list_entry(cad: u8, nid: u8, index: u8) -> u32 {
    verb12(cad, nid, 0xf02, index)
}

/// Get Subsystem ID.
#[must_use]
pub const fn get_subsystem_id(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf20, 0)
}

/// Get Pin Configuration Default.
#[must_use]
pub const fn get_config_default(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf1c, 0)
}

/// Set Power State.
#[must_use]
pub const fn set_power_state(cad: u8, nid: u8, state: u8) -> u32 {
    verb12(cad, nid, 0x705, state)
}

/// The D0 power state: fully on.
pub const POWER_D0: u8 = 0;
/// The D3 power state: off.
pub const POWER_D3: u8 = 3;

/// Parameter: vendor and device ID.
pub const PARAM_VENDOR_ID: u8 = 0x00;
/// Parameter: revision and stepping.
pub const PARAM_REVISION_ID: u8 = 0x02;
/// Parameter: the subordinate nodes.
pub const PARAM_SUB_NODE_COUNT: u8 = 0x04;
/// Parameter: a function group's type.
pub const PARAM_FCT_GRP_TYPE: u8 = 0x05;
/// Parameter: an audio widget's capabilities.
pub const PARAM_AUDIO_WIDGET_CAP: u8 = 0x09;
/// Parameter: the length of a connection list.
pub const PARAM_CONN_LIST_LEN: u8 = 0x0e;

/// A `SUB_NODE_COUNT` response: the first node's number.
#[must_use]
pub const fn sub_node_start(r: u32) -> u8 {
    (r >> 16) as u8
}

/// A `SUB_NODE_COUNT` response: how many nodes.
#[must_use]
pub const fn sub_node_total(r: u32) -> u8 {
    r as u8
}

/// A `VENDOR_ID` response: the vendor.
#[must_use]
pub const fn vendor_of(r: u32) -> u16 {
    (r >> 16) as u16
}

/// A `VENDOR_ID` response: the device.
#[must_use]
pub const fn device_of(r: u32) -> u16 {
    r as u16
}

/// A `REVISION_ID` response: the revision and the stepping.
#[must_use]
pub const fn revision_of(r: u32) -> (u8, u8) {
    ((r >> 8) as u8, r as u8)
}

/// A `FCT_GRP_TYPE` response: the node type.
#[must_use]
pub const fn fct_grp_type(r: u32) -> u8 {
    r as u8
}

/// The audio function group's node type.
pub const FCT_GRP_AUDIO: u8 = 0x01;
/// The modem function group's node type.
pub const FCT_GRP_MODEM: u8 = 0x02;

/// Supported PCM sizes and rates (parameter 0x0a).
pub const PARAM_SUPP_PCM_SIZE_RATE: u8 = 0x0a;
/// Supported stream formats (parameter 0x0b).
pub const PARAM_SUPP_STREAM_FORMATS: u8 = 0x0b;
/// Pin capabilities (parameter 0x0c).
pub const PARAM_PIN_CAP: u8 = 0x0c;
/// Input amplifier capabilities (parameter 0x0d).
pub const PARAM_INPUT_AMP_CAP: u8 = 0x0d;
/// Output amplifier capabilities (parameter 0x12).
pub const PARAM_OUTPUT_AMP_CAP: u8 = 0x12;

/// Get pin widget control (verb 0xf07).
#[must_use]
pub const fn get_pin_widget_control(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf07, 0)
}

/// Get the external amplifier and balanced-output control (verb 0xf0c).
#[must_use]
pub const fn get_eapd_btl(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf0c, 0)
}

/// Get stripe control (verb 0xf24).
#[must_use]
pub const fn get_stripe_control(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf24, 0)
}

/// The parameter that counts the general purpose pins (0x11).
pub const PARAM_GPIO_COUNT: u8 = 0x11;

/// How many input-only, output-only and bidirectional general purpose pins
/// the response to [`PARAM_GPIO_COUNT`] names: `(inputs, outputs, bidirectional)`.
#[must_use]
pub const fn gpio_counts(r: u32) -> (u32, u32, u32) {
    ((r >> 16) & 0xff, (r >> 8) & 0xff, r & 0xff)
}

/// Get the input pins' data (verb 0xf10).
#[must_use]
pub const fn get_gpi_data(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf10, 0)
}

/// Get the output pins' data (verb 0xf14).
#[must_use]
pub const fn get_gpo_data(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf14, 0)
}

/// Get the bidirectional pins' data (verb 0xf15).
#[must_use]
pub const fn get_gpio_data(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf15, 0)
}

/// Get which bidirectional pins are enabled (verb 0xf16).
#[must_use]
pub const fn get_gpio_enable_mask(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf16, 0)
}

/// Get the bidirectional pins' direction (verb 0xf17).
#[must_use]
pub const fn get_gpio_direction(cad: u8, nid: u8) -> u32 {
    verb12(cad, nid, 0xf17, 0)
}

/// Writes the general purpose pins' data (`HDA_CMD_VERB_SET_GPIO_DATA`).
#[must_use]
pub const fn set_gpio_data(cad: u8, nid: u8, data: u8) -> u32 {
    verb12(cad, nid, 0x715, data)
}

/// Writes which of them are enabled (`HDA_CMD_VERB_SET_GPIO_ENABLE_MASK`).
#[must_use]
pub const fn set_gpio_enable_mask(cad: u8, nid: u8, mask: u8) -> u32 {
    verb12(cad, nid, 0x716, mask)
}

/// Writes which of them are outputs (`HDA_CMD_VERB_SET_GPIO_DIRECTION`).
#[must_use]
pub const fn set_gpio_direction(cad: u8, nid: u8, outputs: u8) -> u32 {
    verb12(cad, nid, 0x717, outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbs_encode_as_the_specification_lays_them_out() {
        // Get Parameter, vendor ID, of the root node of codec 2.
        assert_eq!(get_parameter(2, 0, PARAM_VENDOR_ID), 0x200f_0000);
        // Sub node count of node 1 on codec 0.
        assert_eq!(get_parameter(0, 1, PARAM_SUB_NODE_COUNT), 0x001f_0004);
        // Connection list from entry 4 of node 0x14.
        assert_eq!(get_conn_list_entry(0, 0x14, 4), 0x014f_0204);
        assert_eq!(set_power_state(0, 1, POWER_D3), 0x0017_0503);
        // A 4-bit verb (Set Amp Gain/Mute is 3h) carries 16 bits.
        assert_eq!(verb4(0, 2, 3, 0xb035), 0x0023_b035);
    }

    #[test]
    fn responses_split_into_their_fields() {
        assert_eq!(sub_node_start(0x0001_0002), 1);
        assert_eq!(sub_node_total(0x0001_0002), 2);
        assert_eq!(vendor_of(0x1af4_0022), 0x1af4);
        assert_eq!(device_of(0x1af4_0022), 0x0022);
        assert_eq!(revision_of(0x0010_0002), (0, 2));
        // Bit 8 (unsolicited capable) is not part of the type.
        assert_eq!(fct_grp_type(0x0000_0101), FCT_GRP_AUDIO);
    }
}
