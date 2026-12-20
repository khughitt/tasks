//! Activity-driven node styling for exported Mermaid and DOT dependency graphs.

use crate::activity::ActivityParts;
use crate::palette::Rgb;

const NEUTRAL_BASE: Rgb = Rgb {
    r: 0x80,
    g: 0x80,
    b: 0x80,
};
const COLD_FILL: Rgb = Rgb {
    r: 0xd2,
    g: 0xd2,
    b: 0xd2,
};
const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };
const WHITE: Rgb = Rgb {
    r: 0xff,
    g: 0xff,
    b: 0xff,
};
pub(super) const BORDER: Rgb = Rgb {
    r: 0x62,
    g: 0x62,
    b: 0x62,
};
const FRACTIONS: [f64; 4] = [0.0, 0.33, 0.67, 1.0];
const PREFERRED_INKS: [Rgb; 4] = [
    Rgb {
        r: 0x55,
        g: 0x55,
        b: 0x55,
    },
    Rgb {
        r: 0x35,
        g: 0x35,
        b: 0x35,
    },
    Rgb {
        r: 0x15,
        g: 0x15,
        b: 0x15,
    },
    BLACK,
];
const WIDTHS: [u8; 3] = [1, 3, 5];
const MIN_LABEL_CONTRAST: f64 = 4.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct NodeStyle {
    pub(super) fill: Rgb,
    pub(super) ink: Rgb,
    pub(super) bold: bool,
    pub(super) width: u8,
}

pub(super) fn hex(color: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

pub(super) fn levels(parts: ActivityParts) -> (usize, usize) {
    let direct = match parts.direct.0 {
        0..=7 => 0,
        8..=63 => 1,
        64..=191 => 2,
        192..=255 => 3,
    };
    let neighbor = match parts.neighbor.0 {
        0..=95 => 0,
        96..=159 => 1,
        160..=255 => 2,
    };
    (direct, neighbor)
}

pub(super) fn styles(base: Option<Rgb>) -> [[NodeStyle; 3]; 4] {
    let hot = base.unwrap_or(NEUTRAL_BASE).with_lightness(0.80);
    std::array::from_fn(|i| {
        let fill = COLD_FILL.mix(hot, FRACTIONS[i]);
        let ink = label_ink(fill, PREFERRED_INKS[i]);
        let bold = i == 3;
        std::array::from_fn(|j| NodeStyle {
            fill,
            ink,
            bold,
            width: WIDTHS[j],
        })
    })
}

fn label_ink(fill: Rgb, preferred: Rgb) -> Rgb {
    if preferred.contrast_ratio(fill) >= MIN_LABEL_CONTRAST {
        return preferred;
    }
    if WHITE.contrast_ratio(fill) >= BLACK.contrast_ratio(fill) {
        WHITE
    } else {
        BLACK
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Activity;

    fn at(direct: u8, neighbor: u8) -> (usize, usize) {
        levels(ActivityParts {
            direct: Activity(direct),
            neighbor: Activity(neighbor),
        })
    }

    fn hex(s: &str) -> Rgb {
        Rgb::parse_hex(s).unwrap()
    }

    #[test]
    fn graph_style_thresholds_and_contrast() {
        assert_eq!(
            [0, 7, 8, 9, 63, 64, 65, 191, 192, 193, 255].map(|d| at(d, 0).0),
            [0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3]
        );
        assert_eq!(
            [0, 95, 96, 97, 159, 160, 161, 191].map(|n| at(0, n).1),
            [0, 0, 1, 1, 1, 2, 2, 2]
        );

        // Drive all twelve cross-products of direct x neighbor bands.
        let direct_samples = [0u8, 8, 64, 192];
        let neighbor_samples = [0u8, 96, 160];
        for (i, &d) in direct_samples.iter().enumerate() {
            for (j, &n) in neighbor_samples.iter().enumerate() {
                assert_eq!(at(d, n), (i, j), "d={d}, n={n}");
            }
        }

        assert_eq!(styles(None), styles(Rgb::parse_hex("#808080")));
        assert_eq!(styles(Rgb::parse_hex("#aa8c0e"))[3][0].fill, hex("#dabb50"));

        let white = hex("#ffffff");
        let dark = hex("#0d1117");
        let black = hex("#000000");
        let cold_fill = hex("#d2d2d2");
        let fractions = [0.0, 0.33, 0.67, 1.0];

        assert!(BORDER.contrast_ratio(white) >= 3.0);
        assert!(BORDER.contrast_ratio(dark) >= 3.0);

        for base_hex in ["#aa8c0e", "#808080", "#2f63e1", "#d72633", "#774ee0"] {
            let base = hex(base_hex);
            let hot = base.with_lightness(0.80);
            let table = styles(Some(base));
            for i in 0..4 {
                let expected_fill = cold_fill.mix(hot, fractions[i]);
                for j in 0..3 {
                    let s = table[i][j];
                    assert_eq!(s.fill, expected_fill, "{base_hex} [{i}][{j}]");
                    assert_eq!(s.width, [1, 3, 5][j], "{base_hex} [{i}][{j}]");
                    assert_eq!(s.bold, i == 3, "{base_hex} [{i}][{j}]");
                    assert!(
                        s.ink.contrast_ratio(s.fill) >= 4.5,
                        "{base_hex} [{i}][{j}] ink contrast"
                    );
                    assert!(
                        BORDER.contrast_ratio(s.fill) >= 3.0,
                        "{base_hex} [{i}][{j}] border contrast"
                    );
                    // Fill, ink, and weight stay constant across nearby widths.
                    assert_eq!(s.fill, table[i][0].fill);
                    assert_eq!(s.ink, table[i][0].ink);
                    assert_eq!(s.bold, table[i][0].bold);
                    // Width stays constant across direct levels.
                    assert_eq!(s.width, table[0][j].width);
                }
            }
        }

        // Additional extreme inputs: black, white, and saturated RGB primaries & secondaries.
        for extreme in [
            "#000000", "#ffffff", "#ff0000", "#00ff00", "#0000ff", "#ffff00", "#00ffff", "#ff00ff",
        ] {
            let table = styles(Some(hex(extreme)));
            for row in &table {
                for s in row {
                    assert!(
                        s.ink.contrast_ratio(s.fill) >= 4.5,
                        "{extreme}: ink={:?} fill={:?}",
                        s.ink,
                        s.fill
                    );
                }
            }
        }

        // Fallback tie/repair behavior of label_ink.
        assert_eq!(label_ink(black, black), white);
        assert_eq!(label_ink(white, white), black);
    }
}
