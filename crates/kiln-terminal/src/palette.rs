//! The xterm 256 colour table, so a shell's `ESC[38;5;n` resolves to a real
//! RGB value instead of being flattened to the theme's own colours.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// The sixteen colours a terminal starts with, tuned for a dark bench rather
/// than the washed-out VGA originals.
const BASE: [Rgb; 16] = [
    Rgb::new(0x14, 0x18, 0x17),
    Rgb::new(0xe2, 0x68, 0x5f),
    Rgb::new(0x62, 0xc9, 0x8c),
    Rgb::new(0xe2, 0xb0, 0x4f),
    Rgb::new(0x7d, 0xa7, 0xd8),
    Rgb::new(0xb0, 0x8c, 0xd8),
    Rgb::new(0x57, 0xc9, 0xa3),
    Rgb::new(0xc9, 0xd1, 0xcb),
    Rgb::new(0x6d, 0x77, 0x72),
    Rgb::new(0xf0, 0x8a, 0x80),
    Rgb::new(0x86, 0xd8, 0xa8),
    Rgb::new(0xf2, 0xc4, 0x6f),
    Rgb::new(0x96, 0xba, 0xe6),
    Rgb::new(0xc7, 0xa6, 0xe6),
    Rgb::new(0x74, 0xda, 0xb4),
    Rgb::new(0xef, 0xf3, 0xef),
];

/// Resolve an xterm palette index (0-255).
pub fn indexed_rgb(index: u8) -> Rgb {
    match index {
        0..=15 => BASE[index as usize],
        16..=231 => {
            let index = index - 16;
            let steps = [0x00, 0x5f, 0x87, 0xaf, 0xd7, 0xff];
            Rgb::new(
                steps[(index / 36) as usize],
                steps[((index % 36) / 6) as usize],
                steps[(index % 6) as usize],
            )
        }
        _ => {
            let level = 8 + (index - 232) * 10;
            Rgb::new(level, level, level)
        }
    }
}

/// Resolve a colour from the emulator against the theme's own default, so
/// `ESC[39m` text inherits the palette instead of a hardcoded white or black.
pub fn resolve(color: vt100::Color, default: Rgb) -> Rgb {
    match color {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => Rgb::new(r, g, b),
        vt100::Color::Idx(index) => indexed_rgb(index),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_colour_cube_starts_at_the_first_step() {
        assert_eq!(indexed_rgb(16), Rgb::new(0, 0, 0));
        assert_eq!(indexed_rgb(17), Rgb::new(0, 0, 0x5f));
        assert_eq!(indexed_rgb(21), Rgb::new(0, 0, 0xff));
    }

    #[test]
    fn the_grayscale_ramp_ends_on_white() {
        assert_eq!(indexed_rgb(232), Rgb::new(8, 8, 8));
        assert_eq!(indexed_rgb(255), Rgb::new(238, 238, 238));
    }

    #[test]
    fn the_ansi_reds_are_theme_reds() {
        assert_eq!(indexed_rgb(1), Rgb::new(0xe2, 0x68, 0x5f));
    }

    #[test]
    fn the_default_colour_falls_back_to_the_theme() {
        let theme = Rgb::new(1, 2, 3);
        assert_eq!(resolve(vt100::Color::Default, theme), theme);
        assert_eq!(
            resolve(vt100::Color::Rgb(9, 8, 7), theme),
            Rgb::new(9, 8, 7)
        );
        assert_eq!(
            resolve(vt100::Color::Idx(1), theme),
            Rgb::new(0xe2, 0x68, 0x5f)
        );
    }
}
