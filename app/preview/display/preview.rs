use super::*;

use ink_protocol::{MAX_HEIGHT, WIDTH_RANGE};
pub(super) struct ResizeDrag {
    origin: Pos2,
    rect: Rect,
    screen: Screen,
    device: Device,
    custom: (usize, usize),
}

impl Display {
    pub fn reset_preview_size(&mut self) {
        self.manual = None;
    }
}

const GRIP_SIZE: f32 = 16.;

fn grip(rect: Rect) -> Rect {
    Rect::from_min_size(rect.max, Vec2::splat(GRIP_SIZE))
}

pub(super) fn paint_grip(ui: &Ui, rect: Rect) {
    let corner = grip(rect);
    if ui.rect_contains_pointer(corner) {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
    }
    let p = corner.min + Vec2::splat(2.);
    for d in [4., 8., 12.] {
        ui.painter().line_segment(
            [p + vec2(d, 0.), p + vec2(0., d)],
            Stroke::new(1_f32, ui.visuals().text_color()),
        );
    }
}

impl Lab {
    pub(crate) fn resize_preview(&mut self, ui: &mut Ui) -> bool {
        let Some(texture) = &self.display.texture else {
            return false;
        };
        let (pressed, down, released, pos, cancel) = ui.input(|i| {
            let p = &i.pointer;
            (
                p.primary_pressed(),
                p.primary_down(),
                p.primary_released(),
                p.interact_pos(),
                !i.focused || i.key_pressed(Key::Escape) || i.events.contains(&Event::PointerGone),
            )
        });
        if pressed
            && let Some(rect) = self.display.viewport
            && rect.is_positive()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin()).or(pos)
            && grip(rect).contains(origin)
            && ui.ctx().layer_id_at(origin) == Some(ui.layer_id())
        {
            self.display.resize = Some(ResizeDrag {
                origin,
                rect,
                screen: self.screen(),
                device: self.device,
                custom: self.custom_size,
            });
        }
        let Some(drag) = &self.display.resize else {
            return false;
        };
        let previous = drag.screen;
        let Some(pos) = pos.filter(|_| !cancel && (down || released)) else {
            self.device = drag.device;
            self.custom_size = drag.custom;
            self.display.resize = None;
            self.display.suppress_history_contact(ui.ctx());
            ui.ctx().request_repaint();
            return false;
        };
        let delta = pos - drag.origin;
        let scale = drag.rect.height() / previous.height as f32;
        let pixels = vec2(previous.width as f32, previous.height as f32) + delta / scale;
        let width = (pixels.x.round() as usize).clamp(*WIDTH_RANGE.start(), *WIDTH_RANGE.end());
        let height = (pixels.y.round() as usize).clamp(width + 1, MAX_HEIGHT);
        let size = vec2(width as f32, height as f32) * scale;
        let rect = Rect::from_min_size(drag.rect.min, size);
        if delta != Vec2::ZERO || self.device == Device::Custom {
            self.device = Device::Custom;
            self.custom_size = (width, height);
        }
        // Stretch the existing upload during motion. Rebuild the framebuffer once on release.
        ui.painter().image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        paint_grip(ui, rect);
        ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
        if released {
            if previous != self.screen() {
                self.display.manual =
                    Some(rect.translate(-ui.available_rect_before_wrap().min.to_vec2()));
                self.update_layout(previous);
            }
            self.display.resize = None;
            ui.ctx().request_repaint();
        }
        true
    }
}

pub(super) fn preview(
    ui: &mut Ui,
    texture: &TextureHandle,
    sense: Sense,
    manual: Option<Rect>,
) -> Response {
    let mut area = ui.available_rect_before_wrap();
    area.max = (area.max - Vec2::splat(GRIP_SIZE)).max(area.min);
    let size = texture.size_vec2();
    let fit = (area.width() / size.x).min(area.height() / size.y);
    let rect = if let Some(rect) = manual {
        let scaled = size * fit.min(rect.height() / size.y);
        let min = (area.min + rect.min.to_vec2()).min(area.max - scaled);
        Rect::from_min_size(min, scaled)
    } else {
        Rect::from_center_size(area.center(), size * fit)
    };
    ui.put(
        rect,
        Image::new(texture)
            .fit_to_exact_size(rect.size())
            .sense(sense),
    )
}
