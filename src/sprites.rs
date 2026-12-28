//! Pixel sprites for the Canvas: the Transport icons and the placeholder cover.
//!
//! Every sprite is a 16 by 16 mask, drawn from primitives rather than stored as
//! art, and scaled by whole factors so its pixels land on Fat Pixels.

use crate::canvas::Mask;

/// A filled triangle pointing right.
pub fn play() -> Mask {
    let mut m = Mask::new(16, 16);
    m.poly(&[(3.0, 1.5), (14.0, 8.0), (3.0, 14.5)]);
    m
}

/// Two bars.
pub fn pause() -> Mask {
    let mut m = Mask::new(16, 16);
    m.rect(2, 2, 4, 12);
    m.rect(10, 2, 4, 12);
    m
}

/// A bar on the left and a triangle pointing left.
pub fn prev() -> Mask {
    let mut m = Mask::new(16, 16);
    m.rect(2, 2, 3, 12);
    m.poly(&[(14.0, 1.5), (6.0, 8.0), (14.0, 14.5)]);
    m
}

/// The mirror image of the previous icon.
pub fn next() -> Mask {
    prev().mirrored()
}

/// Two paths crossing, each ending in an arrowhead.
pub fn shuffle() -> Mask {
    let mut m = Mask::new(16, 16);
    m.line(2, 4, 12, 12);
    m.poly(&[(14.5, 14.5), (9.5, 14.5), (14.5, 9.5)]);
    m.line(2, 12, 12, 4);
    m.poly(&[(14.5, 1.5), (9.5, 1.5), (14.5, 6.5)]);
    m
}

/// A loop with an arrowhead at its top right.
pub fn repeat() -> Mask {
    let mut m = Mask::new(16, 16);
    m.line(4, 3, 11, 3);
    m.line(4, 3, 4, 12);
    m.line(4, 12, 12, 12);
    m.line(12, 12, 12, 7);
    m.poly(&[(10.5, 0.5), (15.5, 3.5), (10.5, 6.5)]);
    m
}

/// An eighth note: the cover shown when the Player gives none.
pub fn note() -> Mask {
    let mut m = Mask::new(16, 16);
    m.rect(10, 0, 2, 13);
    m.poly(&[(12.0, 0.5), (16.0, 3.5), (12.0, 7.5)]);
    m.disc(6.5, 13.0, 3.5);
    m
}

/// A 16-bit pixel heart for the RPG HP Bar label.
pub fn heart() -> Mask {
    Mask::from_rows(
        &[
            "................",
            "................",
            "..####....####..",
            ".######..######.",
            "################",
            "################",
            "################",
            ".##############.",
            "..############..",
            "...##########...",
            "....########....",
            ".....######.....",
            "......####......",
            ".......##.......",
            "................",
            "................",
        ],
        '#',
    )
}

/// A 16-bit pixel star for the RPG Level HUD badge.
pub fn star() -> Mask {
    Mask::from_rows(
        &[
            ".......##.......",
            ".......##.......",
            "......####......",
            "......####......",
            ".##############.",
            "..############..",
            "...##########...",
            "....########....",
            "...##########...",
            "...####..####...",
            "..####....####..",
            "..##........##..",
            "................",
            "................",
            "................",
            "................",
        ],
        '#',
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_stay_inside_their_frame_and_are_not_empty() {
        for (name, m) in [
            ("play", play()),
            ("pause", pause()),
            ("prev", prev()),
            ("next", next()),
            ("shuffle", shuffle()),
            ("repeat", repeat()),
            ("note", note()),
            ("heart", heart()),
            ("star", star()),
        ] {
            assert_eq!(m.w, 16, "{name}");
            assert_eq!(m.h, 16, "{name}");
            assert!(m.bits.iter().any(|&b| b), "{name} is empty");
        }
    }

    #[test]
    fn next_is_the_mirror_of_prev() {
        assert_eq!(next().mirrored(), prev());
    }

    #[test]
    fn play_points_right() {
        let m = play();
        assert!(m.get(3, 8));
        assert!(m.get(12, 8));
        assert!(!m.get(13, 8));
        assert!(!m.get(3, 1));
    }
}
