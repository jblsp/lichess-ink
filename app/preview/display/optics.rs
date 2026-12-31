//! Simulated optical residue for the timed desktop preview.
//!
//! These coefficients are provisional and uncalibrated. They reproduce the
//! direction and accumulation of partial-update residue without attempting a
//! physical waveform model. Only completed simulated presentations advance
//! this state, and reader display behavior never depends on it.

/// Shade step of the 16-gray Libra 2 path (`gray_lut(16)`).
const SHADE_STEP: i32 = 17;
const SHADES: usize = 16;

/// Residual shade is generated with separate lightening and darkening gains so
/// each direction can be fitted independently later.
const LIGHTENING_GAIN_PER_MILLE: i32 = 1000;
const DARKENING_GAIN_PER_MILLE: i32 = 1000;

/// Fraction of a previous driven-pixel error kept when the pixel is driven
/// again. Changing the Ghosting slider does not rescale stored error.
const RETENTION_PER_MILLE: i32 = 500;

/// Retention for pixels held at the same shade inside a genuine partial update.
/// Start with no recovery; lower this once a Libra 2 sequence establishes one.
const HELD_RETENTION_PER_MILLE: i32 = 1000;

/// Disappearing contrasts below this byte difference do not add edge residue.
/// One 16-gray step keeps uniform fills and faint texture noise out.
const EDGE_CONTRAST_THRESHOLD: i32 = 17;
const ORTHOGONAL_NEIGHBORS: i32 = 4;

const fn scaled(magnitude: i32, gain_per_mille: i32) -> i32 {
    (magnitude * gain_per_mille + 500) / 1000
}

const fn build_response() -> [[i16; SHADES]; SHADES] {
    let mut table = [[0; SHADES]; SHADES];
    let mut old = 0;
    while old < SHADES {
        let mut new = 0;
        while new < SHADES {
            let levels = new as i32 - old as i32;
            let shade_delta = levels.abs() * SHADE_STEP;
            table[old][new] = if levels > 0 {
                -scaled(shade_delta, LIGHTENING_GAIN_PER_MILLE) as i16
            } else if levels < 0 {
                scaled(shade_delta, DARKENING_GAIN_PER_MILLE) as i16
            } else {
                0
            };
            new += 1;
        }
        old += 1;
    }
    table
}

/// Signed residual shade in bytes for one transition. A lightening transition
/// is dark residue and a darkening transition is light residue.
const RESPONSE: [[i16; SHADES]; SHADES] = build_response();

pub(super) fn response(levels: u16, old_target: u8, new_target: u8) -> i32 {
    if old_target == new_target {
        return 0;
    }
    if levels == 16 {
        let old = usize::from(old_target / SHADE_STEP as u8).min(SHADES - 1);
        let new = usize::from(new_target / SHADE_STEP as u8).min(SHADES - 1);
        return i32::from(RESPONSE[old][new]);
    }
    let delta = i32::from(new_target) - i32::from(old_target);
    if delta > 0 {
        -scaled(delta, LIGHTENING_GAIN_PER_MILLE)
    } else {
        scaled(-delta, DARKENING_GAIN_PER_MILLE)
    }
}

fn round_div(numerator: i32, denominator: i32) -> i32 {
    let half = denominator / 2;
    if numerator >= 0 {
        (numerator + half) / denominator
    } else {
        -((-numerator + half) / denominator)
    }
}

/// One completed partial transition on a driven pixel.
pub(super) fn displayed(
    levels: u16,
    ghost: u8,
    old_displayed: u8,
    old_target: u8,
    new_target: u8,
    edge_error: i32,
) -> u8 {
    if ghost == 0 {
        return new_target;
    }
    // Stored error is already in displayed shades, so the slider applies only
    // to this transition's response and edge term.
    let old_error = i32::from(old_displayed) - i32::from(old_target);
    let transition = response(levels, old_target, new_target);
    let strength = i32::from(ghost) * 10;
    let numerator = RETENTION_PER_MILLE * old_error + strength * (transition + edge_error);
    let error = round_div(numerator, 1000);
    (i32::from(new_target) + error).clamp(0, 255) as u8
}

/// A held pixel inside a modeled partial update keeps the residue already
/// displayed unless held-pixel recovery has been calibrated.
pub(super) fn held(ghost: u8, old_displayed: u8, old_target: u8, new_target: u8) -> u8 {
    if ghost == 0 {
        return new_target;
    }
    let old_error = i32::from(old_displayed) - i32::from(old_target);
    let error = round_div(HELD_RETENTION_PER_MILLE * old_error, 1000);
    (i32::from(new_target) + error).clamp(0, 255) as u8
}

/// Contrast lost between this driven pixel and one neighbor. Only boundaries
/// that disappear contribute; uniform interiors and newly appearing edges stay
/// at zero.
pub(super) fn lost_contrast(
    old_target: u8,
    new_target: u8,
    neighbor_old: u8,
    neighbor_new: u8,
) -> i32 {
    if old_target == new_target {
        return 0;
    }
    let old_contrast = (i32::from(old_target) - i32::from(neighbor_old)).abs();
    let new_contrast = (i32::from(new_target) - i32::from(neighbor_new)).abs();
    if old_contrast > EDGE_CONTRAST_THRESHOLD && old_contrast > new_contrast {
        old_contrast - new_contrast
    } else {
        0
    }
}

/// Extra residue on a driven pixel at disappearing high-contrast boundaries.
/// `lost` is the sum over the available orthogonal neighbors, clipped at the
/// screen bounds by the caller.
pub(super) fn edge_error(old_target: u8, new_target: u8, lost: i32) -> i32 {
    if lost == 0 || old_target == new_target {
        return 0;
    }
    let direction = if new_target > old_target { -1 } else { 1 };
    direction * round_div(lost, ORTHOGONAL_NEIGHBORS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_is_neutral_on_equal_shades_and_signed_by_direction() {
        for level in 0..SHADES {
            let shade = (level as i32 * SHADE_STEP) as u8;
            assert_eq!(response(16, shade, shade), 0);
        }
        // An erased black shape initially darkens white.
        assert_eq!(response(16, 0, 255), -255);
        // A black shape over white leaves light residue.
        assert_eq!(response(16, 255, 0), 255);
        // Intermediate grays keep independent table entries.
        assert_eq!(response(16, 17, 170), -153);
        assert_eq!(response(16, 170, 17), 153);
        // Compact fallback for other level counts uses the same sign policy.
        assert_eq!(response(2, 0, 255), -255);
        assert_eq!(response(2, 255, 0), 255);
        assert_eq!(response(256, 100, 40), 60);
        assert_eq!(response(256, 40, 100), -60);
        assert_eq!(RESPONSE[0][15], -255);
        assert_eq!(RESPONSE[15][0], 255);
    }

    #[test]
    fn recurrence_rounds_once_and_clamps() {
        // First transition from a clean white target at 20% strength.
        assert_eq!(displayed(16, 20, 255, 255, 0, 0), 51);
        // Retained error and new transition are combined before rounding.
        // old_error = 235 - 255 = -20; retained = -10; transition +255 * .08 = 20.4
        // numerator = 500*(-20) + 80*(255) = 10400 -> 10.4 -> 10
        assert_eq!(displayed(16, 8, 235, 255, 0, 0), 10);
        // Mid-gray targets clamp against both ends of the byte range.
        assert_eq!(displayed(16, 60, 0, 0, 255, -1000), 0);
        assert_eq!(displayed(16, 60, 255, 255, 0, 1000), 255);
        // Ghosting zero always shows the exact target.
        assert_eq!(displayed(16, 0, 12, 255, 0, -255), 0);
    }

    #[test]
    fn held_pixels_keep_their_residue_without_decaying() {
        assert_eq!(held(20, 51, 0, 0), 51);
        assert_eq!(held(20, 229, 255, 255), 229);
        assert_eq!(held(0, 51, 0, 0), 0);
    }

    #[test]
    fn repeated_reversals_are_bounded() {
        let mut displayed_shade = 0;
        let mut target = 0u8;
        for step in 0..1000 {
            let next = if step % 2 == 0 { 255 } else { 0 };
            displayed_shade = displayed(16, 60, displayed_shade, target, next, 0);
            target = next;
            assert!((0..=255).contains(&displayed_shade));
        }
        // Bounded accumulation must still keep the repeated reversal visible.
        assert!(displayed_shade != target);
    }

    #[test]
    fn edge_residue_is_zero_in_uniform_interiors_and_follows_lost_contrast() {
        // Uniform erasure: both old and new contrast are zero.
        assert_eq!(lost_contrast(0, 255, 0, 255), 0);
        // Disappearing black shape against white: old contrast 255, new 0.
        assert_eq!(lost_contrast(0, 255, 255, 255), 255);
        // Newly appearing black shape: old contrast 0, new 255.
        assert_eq!(lost_contrast(255, 0, 255, 255), 0);
        // One 16-gray step alone is not a high-contrast boundary.
        assert_eq!(lost_contrast(0, 17, 17, 17), 0);
        // Direction follows the pixel's transition: lightening darkens,
        // darkening lightens.
        assert_eq!(edge_error(0, 255, 255), -64);
        assert_eq!(edge_error(255, 0, 255), 64);
        // Halo clipped to one neighbor still contributes.
        assert_eq!(edge_error(0, 255, 255 * 2), -128);
        assert_eq!(edge_error(0, 255, 0), 0);
    }
}
