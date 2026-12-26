// SPDX-License-Identifier: BSD-2-Clause
//! The general purpose pins (`hdaa_gpio_commit`): some boards switch an
//! amplifier with one.

/// What a pin is to do (`HDAA_GPIO_*`), three bits for each in
/// [`Config::gpio`](super::Config::gpio). 0 leaves it as it is.
const SET: u32 = 1;
const CLEAR: u32 = 2;
const DISABLE: u32 = 3;
const INPUT: u32 = 4;

/// The word that has pin `pin` drive high (`HDAA_GPIO_SET`).
pub(super) const fn set(pin: u32) -> u32 {
    SET << (3 * pin)
}

/// The pins' registers, a bit for each pin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpioPins {
    pub data: u32,
    pub enable: u32,
    /// Set for an output.
    pub direction: u32,
}

impl GpioPins {
    /// These with `count` pins as `config` says; `None` if it says nothing of
    /// them, and nothing is to be written.
    #[must_use]
    pub fn configured(mut self, config: u32, count: u32) -> Option<Self> {
        /// As many as a word has room for.
        const MOST: u32 = 10;
        if config == 0 || count == 0 {
            return None;
        }
        for pin in 0..count.min(MOST) {
            let bit = 1 << pin;
            match config >> (3 * pin) & 7 {
                SET => {
                    self.data |= bit;
                    self.enable |= bit;
                    self.direction |= bit;
                }
                CLEAR => {
                    self.data &= !bit;
                    self.enable |= bit;
                    self.direction |= bit;
                }
                DISABLE => self.enable &= !bit,
                INPUT => {
                    self.enable |= bit;
                    self.direction &= !bit;
                }
                _ => {}
            }
        }
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_set_drives_high_and_the_others_stay() {
        // The Mac Pro's CS4208 as its firmware leaves it: the first of six
        // pins an output at 0, the others disabled.
        let found = GpioPins {
            data: 0,
            enable: 1,
            direction: 1,
        };
        let now = found.configured(set(0), 6).unwrap();
        assert_eq!((now.data, now.enable, now.direction), (1, 1, 1));
        // One that the firmware left alone.
        let now = GpioPins::default().configured(set(3), 6).unwrap();
        assert_eq!((now.data, now.enable, now.direction), (8, 8, 8));
    }

    #[test]
    fn each_word_does_what_it_says() {
        let all = GpioPins {
            data: 0b1111,
            enable: 0b0111,
            direction: 0b0111,
        };
        let config = CLEAR | DISABLE << 3 | INPUT << 6;
        let now = all.configured(config, 4).unwrap();
        assert_eq!(now.data, 0b1110);
        assert_eq!(now.enable, 0b0101);
        assert_eq!(now.direction, 0b0011);
    }

    #[test]
    fn no_word_or_no_pins_write_nothing() {
        assert_eq!(GpioPins::default().configured(0, 6), None);
        assert_eq!(GpioPins::default().configured(set(0), 0), None);
        // More pins than the word has room for.
        assert!(GpioPins::default().configured(u32::MAX, 255).is_some());
    }
}
