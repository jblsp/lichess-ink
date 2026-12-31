use super::*;
use ink_protocol::{Frame as Report, Settings};
impl Display {
    pub(crate) fn configure(&mut self, s: Settings, clean: bool) -> bool {
        let fast = self.fast_path();
        let reset = self.performance != s.performance;
        let redraw = clean
            || self.eink != s.eink
            || self.highlight != s.highlight
            || self.animate != s.animate;
        let quantizer_changed = self.eink.levels != s.eink.levels;
        self.performance = s.performance;
        self.eink = s.eink;
        self.highlight = s.highlight;
        self.animate = s.animate;
        let fast_changed = fast != self.fast_path();
        // A new quantizer must also be applied to unchanged raw pixels.
        // Native patches replace the raw surface and bypass simulated optics.
        if quantizer_changed || fast_changed {
            self.reset_optics();
        }
        if clean {
            self.cleaning.request_clean();
        }
        if reset || fast_changed {
            self.clear();
            true
        } else {
            self.redraw |= redraw;
            redraw
        }
    }
    pub(crate) fn report(&self, f: &mut Report) {
        f.intervals = self.metrics.samples();

        let input = self.tap_ms.map_or("Waiting for a gesture".into(), |v| {
            format!("Input → preview  {v:.2} ms")
        });
        f.stats = vec![
            format!(
                "{input}\nRules {:.3} ms   Render {:.3} ms   Prep {:.3} ms",
                self.input_ms, self.render_ms, self.process_ms
            ),
            format!(
                "Board peak {}   UI peak {}   Status {}\nBoard due {}   UI due {}",
                self.cleaning.peak_updates(),
                self.cleaning.ui_peak_updates(),
                self.cleaning.status_updates(),
                self.cleaning.due(self.eink.interval),
                self.cleaning.ui_due(self.eink.interval)
            ),
            format!(
                "Area {:.1}%   Patches {}   Payload {} B",
                self.dirty_pct, self.upload_count, self.upload_bytes
            ),
        ];
        if !self.fast_path() || self.chart {
            f.stats[0].push_str(&format!(
                "\nSimulated CPU {:.2} ms   Queue {:.2} ms   Panel {:.2} ms\nWorkers busy {}/{}",
                self.cpu_ms,
                self.queue_ms,
                self.panel_ms,
                self.workers.busy(),
                self.performance.workers
            ));
        }
    }
}
