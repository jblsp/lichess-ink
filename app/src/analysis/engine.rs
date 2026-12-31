//! Search selection, lifetime and cache validity shared by every analysis host.
use super::*;
use std::collections::VecDeque;

pub(super) const LOCAL_CACHE_CAPACITY: usize = 64;
const FAILED_CAPACITY: usize = 8;

struct LocalCached {
    source: EngineSource,
    fen: String,
    eval: Arc<CloudEval>,
    complete: bool,
}

pub(super) struct Engine {
    pub(super) fen: String,
    pub(super) settings: EngineSettings,
    pub(super) enabled: bool,
    pub(super) source: EngineSource,
    pub(super) state: EngineState,
    pub(super) deeper: bool,
    threat: Option<String>,
    cloud: Cloud,
    // The entire cache is invalidated on any search configuration change.
    local_cache: VecDeque<LocalCached>,
    local_failed: Vec<(EngineSource, String)>,
    desired: LocalSync,
    dispatched: bool,
}

impl Engine {
    pub(super) fn new(fen: String) -> Self {
        Self {
            fen,
            settings: EngineSettings::default(),
            enabled: true,
            source: EngineSource::Cloud,
            state: EngineState::Loading,
            deeper: false,
            threat: None,
            cloud: Cloud::default(),
            local_cache: VecDeque::new(),
            local_failed: Vec::new(),
            desired: LocalSync::Inactive,
            dispatched: false,
        }
    }

    pub(super) fn set_position(&mut self, fen: String) {
        self.finish_deeper();
        self.threat = None;
        self.local_failed.clear();
        self.cloud.retry();
        self.fen = fen;
        self.resolve();
    }

    pub(super) fn set_settings(&mut self, settings: EngineSettings) -> bool {
        let settings = settings.normalized();
        if self.settings == settings {
            return false;
        }
        self.finish_deeper();
        if self.settings.local_config() != settings.local_config() {
            self.local_cache.clear();
        }
        self.local_failed.clear();
        self.settings = settings;
        self.cloud.set_multipv(settings.multipv);
        self.resolve();
        true
    }

    pub(super) fn toggle(&mut self) {
        self.enabled = !self.enabled;
        if self.enabled {
            self.local_failed.clear();
        } else {
            self.threat = None;
            self.finish_deeper();
        }
        self.cloud.retry();
        self.resolve();
    }

    fn resolve(&mut self) {
        let local = self.settings.local_engine;
        let (source, state) = if !self.enabled {
            if let Some(eval) = self.cloud.cached_eval(&self.fen) {
                (EngineSource::Cloud, EngineState::Ready(eval.clone()))
            } else if let Some(eval) = self.local_cached(local, &self.fen) {
                (local, EngineState::Ready(eval))
            } else {
                (EngineSource::Cloud, EngineState::Off)
            }
        } else {
            match self.cloud.position_state(&self.fen) {
                EngineState::Ready(eval) => (EngineSource::Cloud, EngineState::Ready(eval)),
                EngineState::Failed | EngineState::Missing => (local, self.local_state(&self.fen)),
                EngineState::Off | EngineState::Loading => {
                    (EngineSource::Cloud, EngineState::Loading)
                }
            }
        };
        if source != self.source {
            self.finish_deeper();
        }
        self.source = source;
        self.state = state;
        self.select_local();
    }

    pub(super) fn sync_cloud(&mut self) -> Option<String> {
        if !self.enabled || self.source != EngineSource::Cloud || self.state != EngineState::Loading
        {
            return None;
        }
        self.cloud.sync(&self.fen)
    }

    pub(super) fn apply_cloud(&mut self, fen: String, multi_pv: u8, result: CloudResult) -> bool {
        if !self.cloud.apply(fen, multi_pv, result, &self.fen) {
            return false;
        }
        self.resolve();
        true
    }

    pub(super) fn cancel_cloud(&mut self) {
        if self.cloud.cancel(&self.fen) {
            self.resolve();
        }
    }

    pub(super) fn retry_cloud(&mut self) {
        if self.enabled {
            self.local_failed.clear();
            self.cloud.retry();
            self.resolve();
        }
    }

    pub(super) fn local_eval_complete(&self) -> bool {
        self.enabled && self.source.is_local() && self.complete(&self.fen)
    }

    fn complete(&self, fen: &str) -> bool {
        self.local_cache.iter().any(|entry| {
            entry.source == self.settings.local_engine && entry.fen == fen && entry.complete
        })
    }

    pub(super) fn start_deeper(&mut self) {
        if self.threat.is_some()
            || !self.local_eval_complete()
            || !matches!(&self.state, EngineState::Ready(eval) if eval.depth < 245)
        {
            return;
        }
        self.deeper = true;
        self.set_complete(false);
        self.select_local();
    }

    fn set_complete(&mut self, complete: bool) {
        if let Some(entry) = self
            .local_cache
            .iter_mut()
            .find(|entry| entry.source == self.source && entry.fen == self.fen)
        {
            entry.complete = complete;
        }
    }

    fn finish_deeper(&mut self) {
        if self.deeper {
            self.deeper = false;
            self.set_complete(true);
        }
    }

    pub(super) fn stop_deeper(&mut self) {
        self.finish_deeper();
        self.select_local();
    }

    pub(super) fn threat_active(&self) -> bool {
        self.threat.is_some()
    }

    pub(super) fn toggle_threat(&mut self) {
        self.finish_deeper();
        if self.threat.take().is_none() {
            // The same opponent-to-move position as Lichess, without en passant.
            let mut parts = self.fen.split_ascii_whitespace();
            if let (Some(board), Some(turn), Some(castling), Some(_), Some(half), Some(full)) = (
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
            ) {
                let opponent = if turn == "w" { "b" } else { "w" };
                self.threat = Some(format!("{board} {opponent} {castling} - {half} {full}"));
            }
        }
        self.select_local();
    }

    pub(super) fn threat_state(&self) -> EngineState {
        self.threat
            .as_deref()
            .map_or(EngineState::Off, |fen| self.local_state(fen))
    }

    fn local_state(&self, fen: &str) -> EngineState {
        let source = self.settings.local_engine;
        if self.local_has_failed(source, fen) {
            return EngineState::Failed;
        }
        self.local_cached(source, fen)
            .map_or(EngineState::Loading, EngineState::Ready)
    }

    // Recompute only on a transition, never on a repeated frame. An accepted
    // target includes engine, normal/threat FEN, full config and time limit.
    fn select_local(&mut self) {
        let source = self.settings.local_engine;
        let fen = self.threat.as_ref().unwrap_or(&self.fen);
        let desired = if !self.enabled || (self.threat.is_none() && !self.source.is_local()) {
            LocalSync::Inactive
        } else if self.local_has_failed(source, fen) || (!self.deeper && self.complete(fen)) {
            LocalSync::Idle
        } else {
            let config = self.settings.local_config();
            if let LocalSync::Analyze(current) = &mut self.desired
                && current.source == source
                && current.fen == *fen
            {
                // Slider changes and Go deeper reuse the current position.
                if current.config != config || current.infinite != self.deeper {
                    current.config = config;
                    current.infinite = self.deeper;
                    self.dispatched = false;
                }
                return;
            }
            LocalSync::Analyze(LocalRequest {
                source,
                fen: fen.clone(),
                config,
                infinite: self.deeper,
            })
        };
        if desired != self.desired {
            self.desired = desired;
            self.dispatched = false;
        }
    }

    pub(super) fn local(&self) -> &LocalSync {
        &self.desired
    }

    pub(super) fn reset_session(&mut self) {
        self.threat = None;
        self.stop_deeper();
        self.dispatched = false;
    }

    pub(super) fn release_local(&mut self) {
        if self.deeper {
            self.stop_deeper();
        }
        self.dispatched = false;
    }

    pub(super) fn dispatch_local(
        &mut self,
        send: impl FnOnce(&LocalSync) -> bool,
    ) -> Option<LocalUpdate> {
        if self.dispatched {
            return None;
        }
        self.dispatched = send(&self.desired);
        if !self.dispatched
            && let LocalSync::Analyze(request) = &self.desired
        {
            return Some(LocalUpdate::Failed {
                source: request.source,
                fen: request.fen.clone(),
                config: request.config,
            });
        }
        // A rejected stop or release must be retried on the next wake.
        None
    }

    fn local_has_failed(&self, source: EngineSource, fen: &str) -> bool {
        self.local_failed
            .iter()
            .any(|(failed, key)| *failed == source && key == fen)
    }

    pub(super) fn apply_local(&mut self, update: LocalUpdate) -> bool {
        let (source, fen, config, eval, failed) = match update {
            LocalUpdate::Info {
                source,
                fen,
                config,
                eval,
            } => (source, fen, config, Some(eval), false),
            LocalUpdate::Finished {
                source,
                fen,
                config,
            } => (source, fen, config, None, false),
            LocalUpdate::Failed {
                source,
                fen,
                config,
            } => (source, fen, config, None, true),
        };
        if config != self.settings.local_config()
            || source != self.settings.local_engine
            || self.local_has_failed(source, &fen)
            || (self.enabled
                && !matches!(&self.desired, LocalSync::Analyze(target) if target.fen == fen))
            || (!self.enabled && self.fen != fen)
        {
            return false;
        }
        if let Some(eval) = eval {
            let complete = self.complete(&fen);
            self.store_local(source, fen, eval, complete);
            self.resolve();
            return true;
        }
        let deeper = std::mem::take(&mut self.deeper);
        let entry = self
            .local_cache
            .iter()
            .position(|entry| entry.source == source && entry.fen == fen);
        if !failed && let Some(index) = entry {
            let entry = &mut self.local_cache[index];
            let changed = !entry.complete && entry.eval.depth < 245;
            entry.complete = true;
            self.select_local();
            return self.enabled && self.threat.is_none() && (deeper || changed);
        }
        // A search that finished without an evaluation cannot make progress.
        if let Some(index) = entry
            && !self.local_cache[index].complete
        {
            self.local_cache.remove(index);
        }
        self.local_failed.push((source, fen));
        if self.local_failed.len() > FAILED_CAPACITY {
            self.local_failed.remove(0);
        }
        self.resolve();
        true
    }

    pub(super) fn cached_score(&self, fen: &str) -> Option<Score> {
        self.cloud
            .cached_eval(fen)
            .map(|eval| eval.score)
            .or_else(|| {
                self.local_cached(self.settings.local_engine, fen)
                    .map(|eval| eval.score)
            })
    }

    pub(super) fn store_local(
        &mut self,
        source: EngineSource,
        fen: String,
        eval: Arc<CloudEval>,
        complete: bool,
    ) {
        if let Some(index) = self
            .local_cache
            .iter()
            .position(|entry| entry.source == source && entry.fen == fen)
        {
            self.local_cache.remove(index);
        }
        self.local_cache.push_front(LocalCached {
            source,
            fen,
            eval,
            complete,
        });
        self.local_cache.truncate(LOCAL_CACHE_CAPACITY);
    }

    pub(super) fn local_cached(&self, source: EngineSource, fen: &str) -> Option<Arc<CloudEval>> {
        self.local_cache
            .iter()
            .find(|entry| entry.source == source && entry.fen == fen)
            .map(|entry| entry.eval.clone())
    }
}
