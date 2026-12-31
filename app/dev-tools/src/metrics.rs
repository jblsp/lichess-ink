use super::*;
const WINDOW: usize = 120;
pub fn show(intervals: &[f32], ui: &mut Ui) {
    if let Some(&ms) = intervals.last() {
        ui.monospace(format!("{:.1} FPS · {ms:.1} ms", 1000. / ms))
                .on_hover_text("Most recent app-preview update interval, including idle time. Excludes desktop UI updates, GPU presentation and physical panel refresh.");
    } else {
        ui.weak("Interact with the app to collect frames");
    }
    let ceiling = intervals
        .iter()
        .map(|ms| 1000. / ms)
        .fold(1., f32::max)
        .ceil();
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::hover());
    response.on_hover_text(format!(
            "Last {} app-preview intervals · 0–{ceiling:.0} FPS · newest at right. Includes idle time; no slow-frame cutoff.",
            intervals.len()
        ));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2., ui.visuals().extreme_bg_color);
    let step = rect.width() / WINDOW as f32;
    for (i, &ms) in intervals.iter().rev().enumerate() {
        let x = rect.right() - (i as f32 + 0.5) * step;
        let y = rect.bottom() - rect.height() * (1000. / ms / ceiling);
        painter.vline(
            x,
            y..=rect.bottom(),
            Stroke::new(step.max(1.), ui.visuals().text_color()),
        );
    }
}
