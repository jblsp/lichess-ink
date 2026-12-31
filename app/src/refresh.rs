use crate::{Region, Screen};

/// Changed regions in one completed panel update. Repeated or overlapping
/// rectangles count each square at most once. This is not a ghosting model.
#[derive(Default)]
pub struct RefreshDamage {
    squares: u64,
    ui: u64,
    status: bool,
}

impl RefreshDamage {
    /// Include only regions that actually changed relative to the displayed
    /// image, not rendered frames, redraw requests or dropped worker results.
    pub fn include(&mut self, screen: Screen, region: Region) {
        let overlaps = |other: Region| {
            region.x < other.right
                && other.x < region.right
                && region.y < other.bottom
                && other.y < region.bottom
        };
        self.status |= overlaps(Region {
            bottom: screen.status_height(),
            ..screen.bounds()
        });
        if screen.side() == 0 {
            return;
        }
        for i in 0..64 {
            if overlaps(screen.tile(i % 8, i / 8)) {
                self.include_square(i);
            }
        }
    }

    /// Include a changed display square in row-major order after checking its pixels.
    pub fn include_square(&mut self, index: usize) {
        if index < 64 {
            self.squares |= 1 << index;
        }
    }

    /// Include one fixed 8x8 UI grid cell (0..64). The screen partition is
    /// deliberately independent of board and navigation geometry.
    pub fn include_ui_cell(&mut self, index: usize) {
        if index < 64 {
            self.ui |= 1 << index;
        }
    }

    pub fn include_status(&mut self) {
        self.status = true;
    }
}

/// Bounded, allocation-free cleaning debt, owned by the presentation event loop.
/// Debt survives session changes and cancellation; only completed cleaning clears
/// it. Thresholds are uncalibrated and deliberately exclude the status strip.
pub struct RefreshPolicy {
    squares: [u16; 64],
    ui: [u16; 64],
    status: u16,
    requested: bool,
}

impl Default for RefreshPolicy {
    fn default() -> Self {
        Self {
            squares: [0; 64],
            ui: [0; 64],
            status: 0,
            // Establish a clean display on entry, before interactive play.
            requested: true,
        }
    }
}

impl RefreshPolicy {
    pub fn peak_updates(&self) -> u16 {
        self.squares.iter().copied().max().unwrap_or(0)
    }

    pub fn ui_peak_updates(&self) -> u16 {
        self.ui.iter().copied().max().unwrap_or(0)
    }

    pub fn status_updates(&self) -> u16 {
        self.status
    }

    pub fn due(&self, threshold: u16) -> bool {
        threshold > 0 && self.peak_updates() >= threshold
    }

    pub fn ui_due(&self, threshold: u16) -> bool {
        threshold > 0 && self.ui_peak_updates() >= threshold
    }

    /// Explicit manual refresh or app resume, independent of routine debt.
    pub fn request_clean(&mut self) {
        self.requested = true;
    }

    /// Recheck immediately before submitting a panel operation. A boundary is
    /// an explicit session transition, completed untimed move or puzzle, never
    /// inactivity or the opponent's turn. Selection, dragging, promotion and
    /// live timed games (including time scrambles) must pass false. Once
    /// submitted, a hardware operation must not be assumed cancellable.
    pub fn should_clean(&self, threshold: u16, boundary: bool) -> bool {
        self.requested || (boundary && self.due(threshold))
    }

    /// Call only after successful presentation. Cancelling, dropping or failing
    /// an operation must not acknowledge its cleaning request or its damage.
    pub fn presented(&mut self, damage: RefreshDamage, cleaned: bool) {
        if cleaned {
            self.squares.fill(0);
            self.ui.fill(0);
            self.status = 0;
            self.requested = false;
            return;
        }
        let mut squares = damage.squares;
        while squares != 0 {
            let i = squares.trailing_zeros() as usize;
            self.squares[i] = self.squares[i].saturating_add(1);
            squares &= squares - 1;
        }
        let mut ui = damage.ui;
        while ui != 0 {
            let i = ui.trailing_zeros() as usize;
            self.ui[i] = self.ui[i].saturating_add(1);
            ui &= ui - 1;
        }
        if damage.status {
            self.status = self.status.saturating_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StatusLine;

    fn clean() -> RefreshPolicy {
        let mut policy = RefreshPolicy::default();
        policy.presented(RefreshDamage::default(), true);
        policy
    }

    fn square(screen: Screen, col: usize) -> RefreshDamage {
        let mut damage = RefreshDamage::default();
        damage.include(screen, screen.tile(col, 0));
        damage
    }

    #[test]
    fn entry_manual_and_resume_requests_survive_until_cleaning_completes() {
        let mut policy = RefreshPolicy::default();
        assert!(policy.should_clean(0, false));
        // A cancelled or failed refresh does not call presented; a subsequent
        // partial presentation must not silently acknowledge the request either.
        policy.presented(RefreshDamage::default(), false);
        assert!(policy.should_clean(0, false));
        policy.presented(RefreshDamage::default(), true);
        assert!(!policy.should_clean(0, true));
        for _ in 0..2 {
            policy.request_clean();
            assert!(policy.should_clean(0, false));
            policy.presented(RefreshDamage::default(), true);
            assert!(!policy.should_clean(0, true));
        }
    }

    #[test]
    fn concentrated_updates_wait_for_an_explicit_boundary() {
        let screen = Screen::new(320, 400);
        let mut policy = clean();
        for _ in 0..10 {
            policy.presented(square(screen, 0), false);
        }
        assert_eq!(policy.peak_updates(), 10);
        // Selection, dragging, promotion, live games and time scrambles all
        // deny a boundary. Neither elapsed time nor turn changes alter debt.
        assert!(!policy.should_clean(10, false));
        assert!(policy.should_clean(10, true));
        assert!(!policy.should_clean(0, true));
        assert!(!policy.should_clean(11, true));
        // A revoked boundary retains debt for the next opportunity.
        assert!(!policy.should_clean(10, false));
        assert!(policy.should_clean(10, true));
        policy.presented(RefreshDamage::default(), true);
        assert_eq!(policy.peak_updates(), 0);
        assert!(!policy.should_clean(10, true));
    }

    #[test]
    fn distributed_damage_is_not_a_global_update_counter() {
        let screen = Screen::new(320, 400);
        let mut policy = clean();
        for col in 0..8 {
            policy.presented(square(screen, col), false);
        }
        assert_eq!(policy.peak_updates(), 1);
        assert!(!policy.should_clean(8, true));
    }

    #[test]
    fn status_ticks_do_not_force_board_cleaning_in_either_orientation() {
        for (w, h) in [(1264, 1680), (1680, 1264)] {
            let screen = Screen::new(w, h).with_status(StatusLine {
                time: Some((9, 15)),
                ..Default::default()
            });
            let mut policy = clean();
            for _ in 0..100 {
                let mut damage = RefreshDamage::default();
                damage.include(
                    screen,
                    Region {
                        bottom: screen.status_height(),
                        ..screen.bounds()
                    },
                );
                policy.presented(damage, false);
            }
            assert_eq!(policy.status_updates(), 100);
            assert_eq!(policy.peak_updates(), 0);
            assert!(!policy.should_clean(1, true));
            policy.presented(square(screen, 0), false);
            assert!(policy.should_clean(1, true));
        }
    }

    #[test]
    fn overlapping_regions_and_unchanged_updates_do_not_inflate_debt() {
        let screen = Screen::new(320, 400);
        let mut policy = clean();
        let mut damage = square(screen, 0);
        damage.include(screen, screen.tile(0, 0));
        damage.include(screen, screen.tile(1, 0));
        policy.presented(damage, false);
        policy.presented(RefreshDamage::default(), false);
        assert_eq!(policy.peak_updates(), 1);
        // No debt should be attached to nonexistent status strips or margins.
        let mut margins = RefreshDamage::default();
        margins.include(
            screen,
            Region {
                x: 0,
                y: 0,
                right: 320,
                bottom: 40,
            },
        );
        policy.presented(margins, false);
        assert_eq!(policy.status_updates(), 0);
        assert_eq!(policy.peak_updates(), 1);
    }

    #[test]
    fn ui_damage_cleans_only_at_ui_threshold_and_transitions() {
        let mut policy = clean();
        let cell = |index: usize| {
            let mut damage = RefreshDamage::default();
            damage.include_ui_cell(index);
            damage
        };
        for _ in 0..3 {
            policy.presented(cell(63), false);
        }
        assert_eq!(policy.ui_peak_updates(), 3);
        assert_eq!(policy.peak_updates(), 0);
        assert!(policy.ui_due(3));
        assert!(!policy.ui_due(0));
        assert!(!policy.ui_due(4));
        // UI debt must not make a board frame or board boundary eligible.
        assert!(!policy.due(3));
        assert!(!policy.should_clean(3, true));
        // Status-only, unchanged and invalid cell updates add no UI debt.
        let mut status = RefreshDamage::default();
        status.include_status();
        policy.presented(status, false);
        policy.presented(RefreshDamage::default(), false);
        policy.presented(cell(64), false);
        policy.presented(cell(usize::MAX), false);
        assert_eq!(policy.ui_peak_updates(), 3);
        assert_eq!(policy.status_updates(), 1);
        assert_eq!(policy.peak_updates(), 0);
        // A completed clean clears UI, board and status debt together.
        policy.presented(square(Screen::new(320, 400), 0), false);
        assert!(policy.due(1));
        policy.presented(RefreshDamage::default(), true);
        assert_eq!(policy.ui_peak_updates(), 0);
        assert_eq!(policy.peak_updates(), 0);
        assert_eq!(policy.status_updates(), 0);
    }

    #[test]
    fn ui_cells_count_once_per_completed_update_and_saturate() {
        let mut policy = clean();
        let mut damage = RefreshDamage::default();
        damage.include_ui_cell(7);
        damage.include_ui_cell(7);
        policy.presented(damage, false);
        assert_eq!(policy.ui_peak_updates(), 1);
        for index in [0, 31, 32] {
            let mut damage = RefreshDamage::default();
            damage.include_ui_cell(index);
            policy.presented(damage, false);
        }
        assert_eq!(policy.ui_peak_updates(), 1);
        // Cancellation is simply a missing presented() call and retains debt.
        assert!(policy.ui_due(1));
        let mut saturated = clean();
        for _ in 0..=u16::MAX {
            let mut damage = RefreshDamage::default();
            damage.include_ui_cell(63);
            saturated.presented(damage, false);
        }
        assert_eq!(saturated.ui_peak_updates(), u16::MAX);
        assert!(saturated.ui_due(u16::MAX));
        assert!(!saturated.ui_due(0));
    }

    #[test]
    fn debt_saturates_without_allocating_or_wrapping() {
        let screen = Screen::new(320, 400);
        let mut policy = clean();
        for _ in 0..=u16::MAX {
            policy.presented(
                RefreshDamage {
                    squares: 1,
                    ui: 1,
                    status: true,
                },
                false,
            );
        }
        assert_eq!(policy.peak_updates(), u16::MAX);
        assert_eq!(policy.ui_peak_updates(), u16::MAX);
        assert_eq!(policy.status_updates(), u16::MAX);
        policy.presented(square(screen, 0), false);
        assert!(policy.should_clean(u16::MAX, true));
        assert!(std::mem::size_of::<RefreshPolicy>() <= 260);
    }
}
