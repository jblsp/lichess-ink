// Ten digits, colon, AM/PM, battery outline and five Wi-Fi and six cellular states.
pub(super) const DESIGN_HEIGHT: usize = 32;
pub(super) const COLON: usize = 10;
pub(super) const AM: usize = 11;
pub(super) const PM: usize = 12;
pub(super) const BATTERY: usize = 13;
pub(super) const WIFI: usize = 14;
pub(super) const CELL: usize = 19;
pub(super) const SMALL: usize = CELL + 6;
pub(super) const COUNT: usize = SMALL + 10;

pub(super) fn units(id: usize) -> usize {
    match id {
        0..=9 => 11,
        SMALL.. => 9,
        COLON => 5,
        AM | PM => 32,
        WIFI..CELL => 38,
        _ => 44,
    }
}
