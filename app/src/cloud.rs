//! Lichess cloud evaluation state. The network client lives in `account_io`;
//! this module owns the shared values rendered by the dev tools and device UI.
use shakmaty::{
    CastlingMode, Chess, Color, Position, Square, fen::Fen, san::SanPlus, uci::UciMove,
};
use std::{collections::VecDeque, fmt, sync::Arc};

const CACHE_CAPACITY: usize = 64;
const PV_LIMIT: usize = 16;

/// Evaluation in centipawns or moves to mate, from White's point of view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Score {
    Cp(i32),
    Mate(i32),
}

impl Score {
    /// Portion of the evaluation bar occupied by White, in `0.0..=1.0`.
    ///
    /// Uses the logistic win-probability curve documented for Lichess/fishnet,
    /// with a small margin so a non-mate centipawn advantage never hides a side.
    pub fn white_share(self) -> f32 {
        match self {
            Self::Mate(moves) => {
                if moves > 0 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Cp(cp) => {
                let cp = cp.clamp(-10_000, 10_000) as f32;
                let probability = 50.0 + 50.0 * (2.0 / (1.0 + (-0.003_682_08 * cp).exp()) - 1.0);
                (probability / 100.0).clamp(0.02, 0.98)
            }
        }
    }
}

impl fmt::Display for Score {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Cp(cp) => {
                // Lichess web: Math.round(cp / 10) / 10, clamped to ±99.
                let tenths = (cp.clamp(-9_900, 9_900) + 5).div_euclid(10);
                if tenths == 0 {
                    f.write_str("0.0")
                } else if tenths > 0 {
                    write!(f, "+{}.{}", tenths / 10, tenths % 10)
                } else {
                    let tenths = -tenths;
                    write!(f, "-{}.{}", tenths / 10, tenths % 10)
                }
            }
            Self::Mate(moves) => {
                if moves > 0 {
                    write!(f, "#{moves}")
                } else {
                    write!(f, "#-{}", -moves)
                }
            }
        }
    }
}

/// Where the analysis engine's evaluation comes from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum EngineSource {
    #[default]
    Cloud,
    Clockwork,
    Stockfish19Small,
}

impl EngineSource {
    pub const ALL: [Self; 3] = [Self::Cloud, Self::Stockfish19Small, Self::Clockwork];
    pub const LOCAL: [Self; 2] = [Self::Stockfish19Small, Self::Clockwork];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cloud => "Lichess Cloud",
            Self::Clockwork => "Clockwork",
            Self::Stockfish19Small => "Stockfish 19 SmallNet",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Cloud => "Cloud",
            Self::Clockwork => "Clockwork",
            Self::Stockfish19Small => "SF 19 SmallNet",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Cloud => "cloud",
            Self::Clockwork => "clockwork",
            Self::Stockfish19Small => "stockfish-19-smallnet",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.key() == value)
    }

    pub fn binary_name(self) -> Option<&'static str> {
        match self {
            Self::Cloud => None,
            Self::Clockwork => Some("clockwork"),
            Self::Stockfish19Small => Some("stockfish-19-smallnet"),
        }
    }

    pub fn is_local(self) -> bool {
        !matches!(self, Self::Cloud)
    }
}

/// Lichess search-time slider values visible on the reader. The list is
/// bounded because the engine must idle outside a search on one ARM core.
pub const SEARCH_SECONDS: [u32; 10] = [1, 2, 4, 6, 8, 10, 12, 15, 20, 30];
pub const HASH_MB_VALUES: [u32; 5] = [4, 8, 16, 32, 64];
pub const MULTIPV_MAX: u8 = 5;
pub const THREADS_MAX: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingKind {
    SearchTime,
    MultiPv,
    Threads,
    Memory,
}

impl SettingKind {
    pub const ALL: [Self; 4] = [Self::SearchTime, Self::MultiPv, Self::Threads, Self::Memory];

    pub fn label(self) -> &'static str {
        match self {
            Self::SearchTime => "Search time",
            Self::MultiPv => "Multiple lines",
            Self::Threads => "Threads",
            Self::Memory => "Memory",
        }
    }

    pub fn count(self) -> usize {
        match self {
            Self::SearchTime => SEARCH_SECONDS.len(),
            Self::MultiPv => MULTIPV_MAX as usize,
            Self::Threads => THREADS_MAX as usize,
            Self::Memory => HASH_MB_VALUES.len(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsHit {
    Close,
    Engine(EngineSource),
    EngineDropdown,
    Slider(SettingKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalConfig {
    pub movetime_ms: u32,
    pub multipv: u8,
    pub threads: u8,
    pub hash_mb: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineSettings {
    /// Local engine used whenever Lichess Cloud is unavailable or has no eval.
    pub local_engine: EngineSource,
    pub search_secs: u32,
    pub multipv: u8,
    pub threads: u8,
    pub hash_mb: u32,
}

impl Default for EngineSettings {
    fn default() -> Self {
        Self::for_device(None)
    }
}

impl EngineSettings {
    /// The adapter supplies a measured model default before applying saved settings.
    pub fn for_device(validated_threads: Option<u8>) -> Self {
        Self {
            local_engine: EngineSource::Stockfish19Small,
            search_secs: 1,
            multipv: 1,
            threads: validated_threads
                .filter(|n| (1..=THREADS_MAX).contains(n))
                .unwrap_or(1),
            hash_mb: 8,
        }
    }

    pub fn normalized(mut self) -> Self {
        let defaults = Self::default();
        if !self.local_engine.is_local() {
            self.local_engine = defaults.local_engine;
        }
        if !SEARCH_SECONDS.contains(&self.search_secs) {
            self.search_secs = defaults.search_secs;
        }
        if !(1..=MULTIPV_MAX).contains(&self.multipv) {
            self.multipv = defaults.multipv;
        }
        if !(1..=THREADS_MAX).contains(&self.threads) {
            self.threads = defaults.threads;
        }
        if !HASH_MB_VALUES.contains(&self.hash_mb) {
            self.hash_mb = defaults.hash_mb;
        }
        self
    }

    pub fn local_config(self) -> LocalConfig {
        let settings = self.normalized();
        LocalConfig {
            movetime_ms: settings.search_secs * 1000,
            multipv: settings.multipv,
            threads: settings.threads,
            hash_mb: settings.hash_mb,
        }
    }

    pub fn slider_index(self, kind: SettingKind) -> usize {
        match kind {
            SettingKind::SearchTime => SEARCH_SECONDS
                .iter()
                .position(|value| *value >= self.search_secs)
                .unwrap_or(SEARCH_SECONDS.len() - 1),
            SettingKind::MultiPv => usize::from(self.multipv.saturating_sub(1)),
            SettingKind::Threads => usize::from(self.threads.saturating_sub(1)),
            SettingKind::Memory => HASH_MB_VALUES
                .iter()
                .position(|value| *value >= self.hash_mb)
                .unwrap_or(HASH_MB_VALUES.len() - 1),
        }
    }

    pub fn with_slider_index(self, kind: SettingKind, index: usize) -> Self {
        let index = index.min(kind.count().saturating_sub(1));
        match kind {
            SettingKind::SearchTime => Self {
                search_secs: SEARCH_SECONDS[index],
                ..self
            },
            SettingKind::MultiPv => Self {
                multipv: index as u8 + 1,
                ..self
            },
            SettingKind::Threads => Self {
                threads: index as u8 + 1,
                ..self
            },
            SettingKind::Memory => Self {
                hash_mb: HASH_MB_VALUES[index],
                ..self
            },
        }
    }

    pub(crate) fn slider_value(self, kind: SettingKind, buffer: &mut [u8; 16]) -> &str {
        use std::io::Write;
        let mut remaining = &mut buffer[..];
        match kind {
            SettingKind::SearchTime => write!(remaining, "{}s", self.search_secs),
            SettingKind::MultiPv => write!(remaining, "{} / {}", self.multipv, MULTIPV_MAX),
            SettingKind::Threads => write!(remaining, "{}", self.threads),
            SettingKind::Memory => write!(remaining, "{} MB", self.hash_mb),
        }
        .expect("a u32 and unit fit in 16 bytes");
        let unused = remaining.len();
        std::str::from_utf8(&buffer[..buffer.len() - unused]).expect("ASCII setting label")
    }
}

/// One local UCI search target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalRequest {
    pub source: EngineSource,
    pub fen: String,
    pub config: LocalConfig,
    /// Search without the configured time limit until stopped or replaced.
    pub infinite: bool,
}

/// Asynchronous result from the local engine worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalUpdate {
    Info {
        source: EngineSource,
        fen: String,
        config: LocalConfig,
        eval: Arc<CloudEval>,
    },
    Finished {
        source: EngineSource,
        fen: String,
        config: LocalConfig,
    },
    Failed {
        source: EngineSource,
        fen: String,
        config: LocalConfig,
    },
}

/// What the local engine worker should be doing for the current analysis view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalSync {
    /// Engine is off or Cloud is selected: release the local process.
    Inactive,
    /// Local source is active, but this position is complete or failed.
    Idle,
    /// Search this position with the selected local engine.
    Analyze(LocalRequest),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PvLine {
    pub score: Score,
    pub pv: Vec<String>,
    /// First move of this line as board squares, when the line has a legal move.
    pub first: Option<(Square, Square)>,
}

/// One cloud or local evaluation, already converted to SAN for display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudEval {
    pub depth: u32,
    pub knodes: u64,
    pub score: Score,
    pub pv: Vec<String>,
    pub lines: Vec<PvLine>,
}

impl CloudEval {
    fn convert(
        fen: &str,
        depth: u32,
        knodes: u64,
        raw: &[(Option<i32>, Option<i32>, String)],
        side_to_move: bool,
    ) -> Option<Self> {
        let position = fen
            .trim()
            .parse::<Fen>()
            .ok()?
            .into_position::<Chess>(CastlingMode::Standard)
            .ok()?;
        let flip = side_to_move && position.turn() == Color::Black;
        let mut lines = Vec::with_capacity(raw.len());
        for (index, (cp, mate, moves)) in raw.iter().enumerate() {
            let score = match (cp, mate) {
                (_, Some(mate)) => Score::Mate(if flip { -*mate } else { *mate }),
                (Some(cp), None) => Score::Cp(if flip { -*cp } else { *cp }),
                (None, None) => {
                    if index == 0 {
                        return None;
                    }
                    continue;
                }
            };
            let mut position = position.clone();
            let mut pv = Vec::new();
            let mut first = None;
            for token in moves.split_whitespace().take(PV_LIMIT) {
                let Ok(uci) = UciMove::from_ascii(token.as_bytes()) else {
                    break;
                };
                let Ok(move_) = uci.to_move(&position) else {
                    break;
                };
                if first.is_none() {
                    first = uci.from().zip(uci.to());
                }
                pv.push(SanPlus::from_move(position.clone(), move_).to_string());
                position.play_unchecked(move_);
            }
            if pv.is_empty() {
                if lines.is_empty() {
                    return None;
                }
                continue;
            }
            lines.push(PvLine { score, pv, first });
        }
        let first = lines.first()?.clone();
        Some(Self {
            depth,
            knodes,
            score: first.score,
            pv: first.pv,
            lines,
        })
    }

    /// Convert a Lichess cloud-eval payload into a displayable value.
    ///
    /// Lichess emits Chess960-compatible castling UCI (`e1h1`), which shakmaty
    /// parses as a king-to-rook castle when the castling right is present.
    pub fn from_parts(
        fen: &str,
        depth: u32,
        knodes: u64,
        cp: Option<i32>,
        mate: Option<i32>,
        moves: &str,
    ) -> Option<Self> {
        Self::convert(fen, depth, knodes, &[(cp, mate, moves.to_owned())], false)
    }

    /// Convert several white-perspective cloud lines at one depth.
    pub fn from_lines(
        fen: &str,
        depth: u32,
        knodes: u64,
        lines: &[(Option<i32>, Option<i32>, String)],
    ) -> Option<Self> {
        Self::convert(fen, depth, knodes, lines, false)
    }

    /// Convert a UCI `info` line's side-to-move score into the white-perspective
    /// value used by the interface. UCI reports cp/mate from the side to move.
    pub fn from_uci(
        fen: &str,
        depth: u32,
        nodes: u64,
        cp: Option<i32>,
        mate: Option<i32>,
        moves: &str,
    ) -> Option<Self> {
        Self::from_uci_lines(fen, depth, nodes, &[(cp, mate, moves.to_owned())])
    }

    /// Convert the collected UCI lines of one depth to white perspective.
    pub fn from_uci_lines(
        fen: &str,
        depth: u32,
        nodes: u64,
        lines: &[(Option<i32>, Option<i32>, String)],
    ) -> Option<Self> {
        Self::convert(fen, depth, nodes / 1000, lines, true)
    }
}

/// Result of a cloud evaluation request for one FEN.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudResult {
    Found(Arc<CloudEval>),
    /// Lichess has no cached evaluation for this position (HTTP 404).
    NotFound,
    /// Offline, HTTP error, malformed reply or timeout.
    Failed,
}

/// Visible engine state for the current analysis position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EngineState {
    #[default]
    Off,
    Loading,
    Missing,
    Failed,
    Ready(Arc<CloudEval>),
}

/// The evaluation gauge's current visual values. `gray` blends the bar toward
/// neutral gray for the quick fade when analysis disappears.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarView {
    pub share: f32,
    pub gray: f32,
}

impl Default for BarView {
    fn default() -> Self {
        Self {
            share: 0.5,
            gray: 1.0,
        }
    }
}

/// Move numbering for the position at the start of a displayed continuation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoveNumber {
    pub fullmove: u32,
    pub black_to_move: bool,
}

impl Default for MoveNumber {
    fn default() -> Self {
        Self {
            fullmove: 1,
            black_to_move: false,
        }
    }
}

/// The go-deeper control shown in the engine strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeeperAction {
    Go,
    Stop,
}

/// Owned snapshot passed to render workers. Never includes the FEN cache.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineView {
    pub enabled: bool,
    pub source: EngineSource,
    pub state: EngineState,
    /// Opponent-to-move evaluation for the strip, off outside threat mode.
    pub threat: EngineState,
    pub bar: BarView,
    pub flipped: bool,
    pub settings: EngineSettings,
    pub move_number: MoveNumber,
    pub settings_open: bool,
    pub settings_dropdown_open: bool,
    pub settings_pressed: Option<SettingsHit>,
    pub settings_button_pressed: bool,
    /// Threat mode availability, active state and press feedback.
    pub threat_available: bool,
    pub threat_active: bool,
    pub threat_button_pressed: bool,
    /// Continuation move under the pointer as `(line row, move index)`.
    pub pv_pressed: Option<(usize, usize)>,
    /// Go-deeper availability, active search and press feedback.
    pub deeper_available: bool,
    pub deeper_active: bool,
    pub deeper_button_pressed: bool,
}

impl EngineView {
    pub(crate) fn showing_threat(&self) -> bool {
        self.threat_active && matches!(self.threat, EngineState::Ready(_))
    }

    /// Keep the real position's score and PV until the threat has a result.
    pub(crate) fn strip_state(&self) -> &EngineState {
        if self.showing_threat() {
            &self.threat
        } else {
            &self.state
        }
    }

    pub fn score(&self) -> Option<Score> {
        match &self.state {
            EngineState::Ready(eval) => Some(eval.score),
            _ => None,
        }
    }

    pub fn depth(&self) -> Option<u32> {
        match &self.state {
            EngineState::Ready(eval) => Some(eval.depth),
            _ => None,
        }
    }

    pub fn pv(&self) -> &[String] {
        match &self.state {
            EngineState::Ready(eval) => &eval.pv,
            _ => &[],
        }
    }

    pub fn lines(&self) -> &[PvLine] {
        match &self.state {
            EngineState::Ready(eval) => &eval.lines,
            _ => &[],
        }
    }

    /// Lichess offers go deeper for a local evaluation below depth 245, then
    /// replaces the plus with a stop control while the deeper search runs.
    pub fn deeper_action(&self) -> Option<DeeperAction> {
        if self.threat_active || !self.enabled || !self.source.is_local() {
            return None;
        }
        let EngineState::Ready(eval) = &self.state else {
            return None;
        };
        if self.deeper_active {
            Some(DeeperAction::Stop)
        } else if self.deeper_available && eval.depth < 245 {
            Some(DeeperAction::Go)
        } else {
            None
        }
    }
}

#[derive(Clone)]
struct Cached {
    fen: String,
    eval: Option<Arc<CloudEval>>,
}

struct Pending {
    fen: String,
    multipv: u8,
    obsolete: bool,
}

/// Bounded cache plus the single in-flight cloud request.
///
/// Lichess asks clients to make one request at a time, so a newer position
/// waits for the in-flight reply; the caller re-syncs afterwards and only
/// then requests the latest position, coalescing intermediate moves.
pub(crate) struct Cloud {
    multipv: u8,
    failed: Option<String>,
    pending: Option<Pending>,
    cache: VecDeque<Cached>,
}

impl Default for Cloud {
    fn default() -> Self {
        Self {
            multipv: 1,
            failed: None,
            pending: None,
            cache: VecDeque::new(),
        }
    }
}

impl Cloud {
    pub fn set_multipv(&mut self, multipv: u8) {
        if self.multipv == multipv {
            return;
        }
        self.multipv = multipv;
        if let Some(pending) = &mut self.pending {
            pending.obsolete = true;
        }
        self.cache.clear();
        self.retry();
    }

    pub fn position_state(&self, fen: &str) -> EngineState {
        match self.cached(fen) {
            Some(Some(eval)) => EngineState::Ready(eval),
            Some(None) => EngineState::Missing,
            None if self.failed.as_deref() == Some(fen) => EngineState::Failed,
            None => EngineState::Loading,
        }
    }

    /// The lost backend cannot answer. Unblock the newest position even when
    /// the abandoned request was for an earlier one.
    pub fn cancel(&mut self, current: &str) -> bool {
        if self.pending.take().is_none() {
            return false;
        }
        self.failed = Some(current.to_owned());
        true
    }

    pub fn retry(&mut self) {
        self.failed = None;
    }

    fn cached(&self, fen: &str) -> Option<Option<Arc<CloudEval>>> {
        self.cache
            .iter()
            .find(|entry| entry.fen == fen)
            .map(|entry| entry.eval.clone())
    }

    pub fn cached_eval(&self, fen: &str) -> Option<&Arc<CloudEval>> {
        self.cache
            .iter()
            .find(|entry| entry.fen == fen)
            .and_then(|entry| entry.eval.as_ref())
    }

    fn store(&mut self, fen: String, eval: Option<Arc<CloudEval>>) {
        if let Some(index) = self.cache.iter().position(|entry| entry.fen == fen) {
            self.cache.remove(index);
        }
        self.cache.push_front(Cached { fen, eval });
        self.cache.truncate(CACHE_CAPACITY);
    }

    /// Consume exactly the outstanding request. A reply for an earlier position
    /// can still update move annotations unless its search settings changed.
    pub fn apply(&mut self, fen: String, multi_pv: u8, result: CloudResult, current: &str) -> bool {
        let Some(request) = self.pending.as_ref() else {
            return false;
        };
        if request.fen != fen || request.multipv != multi_pv {
            return false;
        }
        let obsolete = request.obsolete;
        self.pending = None;
        if obsolete {
            return false;
        }
        match result {
            CloudResult::Found(eval) => self.store(fen, Some(eval)),
            CloudResult::NotFound => self.store(fen, None),
            CloudResult::Failed if fen == current => self.failed = Some(fen),
            CloudResult::Failed => return false,
        }
        true
    }

    pub fn sync(&mut self, current: &str) -> Option<String> {
        if self.pending.is_some() || self.position_state(current) != EngineState::Loading {
            return None;
        }
        self.pending = Some(Pending {
            fen: current.to_owned(),
            multipv: self.multipv,
            obsolete: false,
        });
        Some(current.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_labels_keep_units_and_overwrite_previous_values() {
        let mut buffer = [0; 16];
        let settings = EngineSettings {
            search_secs: 30,
            multipv: 3,
            threads: 4,
            hash_mb: 64,
            ..Default::default()
        };
        for (kind, text) in SettingKind::ALL
            .into_iter()
            .zip(["30s", "3 / 5", "4", "64 MB"])
        {
            assert_eq!(settings.slider_value(kind, &mut buffer), text);
        }
    }

    #[test]
    fn model_thread_defaults_are_conservative_and_valid_user_overrides_win() {
        for model in [None, Some(0), Some(1), Some(THREADS_MAX + 1)] {
            assert_eq!(EngineSettings::for_device(model).threads, 1);
        }
        for validated in 1..=THREADS_MAX {
            let mut settings = EngineSettings::for_device(Some(validated));
            assert_eq!(settings.threads, validated);
            for saved in 1..=THREADS_MAX {
                settings.threads = saved;
                assert_eq!(settings.normalized().local_config().threads, saved);
            }
        }
    }

    #[test]
    fn invalid_search_limits_default_individually_before_conversion() {
        let settings = EngineSettings {
            local_engine: EngineSource::Clockwork,
            search_secs: u32::MAX,
            multipv: 0,
            hash_mb: u32::MAX,
            threads: 2,
        };
        let expected = EngineSettings {
            local_engine: EngineSource::Clockwork,
            threads: 2,
            ..EngineSettings::default()
        };
        assert_eq!(settings.normalized(), expected);
        assert_eq!(settings.local_config(), expected.local_config());
    }

    #[test]
    fn scores_format_from_white_perspective() {
        assert_eq!(Score::Cp(22).to_string(), "+0.2");
        assert_eq!(Score::Cp(0).to_string(), "0.0");
        assert_eq!(Score::Cp(-4).to_string(), "0.0");
        assert_eq!(Score::Cp(-15).to_string(), "-0.1");
        assert_eq!(Score::Cp(-1000).to_string(), "-10.0");
        assert_eq!(Score::Cp(100_000).to_string(), "+99.0");
        assert_eq!(Score::Mate(3).to_string(), "#3");
        assert_eq!(Score::Mate(-2).to_string(), "#-2");
        assert_eq!(Score::Cp(0).white_share(), 0.5);
        assert!(Score::Cp(100).white_share() > 0.5);
        assert!(Score::Cp(-100).white_share() < 0.5);
        assert_eq!(Score::Mate(1).white_share(), 1.0);
        assert_eq!(Score::Mate(-1).white_share(), 0.0);
        assert!((0.02..=0.98).contains(&Score::Cp(100_000).white_share()));
    }

    #[test]
    fn lichess_castling_pv_converts_to_san() {
        let eval = CloudEval::from_parts(
            "rnbqkbnr/pppp1ppp/8/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 1 2",
            70,
            105_848_192,
            Some(18),
            None,
            "b8c6 f1b5 g8f6 e1h1 f6e4 f1e1 e4d6 f3e5",
        )
        .unwrap();
        assert_eq!(eval.depth, 70);
        assert_eq!(eval.score, Score::Cp(18));
        assert_eq!(
            eval.pv,
            ["Nc6", "Bb5", "Nf6", "O-O", "Nxe4", "Re1", "Nd6", "Nxe5"]
        );
    }

    #[test]
    fn one_cloud_request_at_a_time_and_bounded_cache() {
        let mut cloud = Cloud::default();
        let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        let after = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";
        assert_eq!(cloud.sync(start), Some(start.to_owned()));
        assert!(cloud.sync(start).is_none());
        // Moving while the first request is in flight coalesces without overlap.
        assert!(cloud.sync(after).is_none());
        let eval = Arc::new(CloudEval::from_parts(start, 60, 1, Some(20), None, "e2e4").unwrap());
        assert!(cloud.apply(start.to_owned(), 1, CloudResult::Found(eval.clone()), after));
        // The stale reply is cached, but the visible state still belongs to `after`.
        assert_eq!(cloud.position_state(after), EngineState::Loading);
        assert_eq!(cloud.cached_eval(start), Some(&eval));
        assert_eq!(cloud.sync(after), Some(after.to_owned()));
        assert!(cloud.apply(after.to_owned(), 1, CloudResult::NotFound, after));
        assert_eq!(cloud.position_state(after), EngineState::Missing);
        assert!(cloud.sync(after).is_none(), "cache hits do not re-request");
        assert_eq!(cloud.sync(start), None);
        assert_eq!(cloud.position_state(start), EngineState::Ready(eval));
        // Failures are not cached and do not loop on the same position.
        let fresh = "rnbqkbnr/pppppppp/8/8/8/7P/PPPPPPP1/RNBQKBNR b KQkq - 0 1";
        assert_eq!(cloud.sync(fresh), Some(fresh.to_owned()));
        assert!(cloud.apply(fresh.to_owned(), 1, CloudResult::Failed, fresh));
        assert_eq!(cloud.position_state(fresh), EngineState::Failed);
        assert!(cloud.sync(fresh).is_none());
        cloud.retry();
        assert_eq!(cloud.sync(fresh), Some(fresh.to_owned()));
    }

    #[test]
    fn multipv_change_drops_cache_and_ignores_old_reply() {
        let mut cloud = Cloud::default();
        let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        assert_eq!(cloud.sync(fen), Some(fen.to_owned()));
        cloud.set_multipv(3);
        let eval = Arc::new(CloudEval::from_parts(fen, 20, 1, Some(10), None, "e2e4").unwrap());
        assert!(!cloud.apply(fen.to_owned(), 1, CloudResult::Found(eval), fen));
        assert!(cloud.cached_eval(fen).is_none());
        assert_eq!(cloud.sync(fen), Some(fen.to_owned()));
    }

    #[test]
    fn cache_stays_bounded() {
        let mut cloud = Cloud::default();
        for i in 0..(CACHE_CAPACITY * 2) {
            let fen = format!("fen-{i}");
            assert_eq!(cloud.sync(&fen), Some(fen.clone()));
            cloud.apply(fen.clone(), 1, CloudResult::NotFound, &fen);
        }
        assert_eq!(cloud.cache.len(), CACHE_CAPACITY);
        assert!(cloud.cache.iter().all(|entry| entry.fen != "fen-0"));
        assert!(cloud.cache.iter().any(|entry| entry.fen == "fen-127"));
    }
}
