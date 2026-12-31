pub(super) struct StatusPreview {
    pub enabled: bool,
    pub time: bool,
}
impl Default for StatusPreview {
    fn default() -> Self {
        Self {
            enabled: true,
            time: true,
        }
    }
}
impl StatusPreview {
    pub fn initial_readings(&self) -> lichess_ink::StatusLine {
        let [cellular, wifi, battery] = ink_protocol::Settings::default().levels;
        lichess_ink::StatusLine {
            cellular,
            wifi,
            battery,
            time: None,
        }
    }
}
