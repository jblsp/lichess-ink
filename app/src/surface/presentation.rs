//! Apply display preferences after retained painting. Keep the base image intact
//! for partial redraws, drag restoration and the original colors of chess pieces.
use super::*;

impl Surface {
    pub(super) fn dark(&self) -> bool {
        self.menu.as_ref().is_some_and(|nav| nav.prefs.dark())
    }

    pub(super) fn board_overlays(&self) -> [Option<Region>; 3] {
        let s = self.screen;
        let game = self.game.and_then(|v| v.overlay);
        let local = AnalysisOverlay::new(self.engine.as_ref(), self.chrome)
            .map(|v| v.bounds(s))
            .or_else(|| game.and_then(|v| v.bounds(s)));
        let keyboard = game.and_then(|v| v.keyboard(s)).map(|p| p.bounds);
        let account = self
            .menu
            .as_ref()
            .filter(|nav| nav.shows_board())
            .and_then(|nav| nav.overlay_bounds(s));
        [local, keyboard, account]
    }

    pub fn menu(&mut self, menu: impl Into<Navigation>, s: Screen, changed: impl FnMut(Region)) {
        self.present(menu.into(), changed, |surface, nav, damage| {
            surface.draw_menu(nav, s, damage)
        });
    }

    pub fn game(
        &mut self,
        nav: Navigation,
        view: &GameView,
        s: Screen,
        composite: bool,
        changed: impl FnMut(Region),
    ) {
        self.present(nav, changed, |surface, nav, damage| {
            surface.draw_game(nav, view, s, composite, damage)
        });
    }

    pub fn analysis(
        &mut self,
        nav: Navigation,
        view: &AnalysisView,
        s: Screen,
        composite: bool,
        changed: impl FnMut(Region),
    ) {
        self.present(nav, changed, |surface, nav, damage| {
            surface.draw_analysis(nav, view, s, composite, damage)
        });
    }

    fn present(
        &mut self,
        nav: Navigation,
        mut changed: impl FnMut(Region),
        draw: impl FnOnce(&mut Self, Navigation, &mut dyn FnMut(Region)),
    ) {
        let old = self.menu.as_ref().map(|n| n.prefs).unwrap_or_default();
        let prefs = nav.prefs;
        if !prefs.dark() && prefs.dialog.is_none() {
            self.presented = Vec::new();
            if old.dark() {
                draw(self, nav, &mut |_| {});
                changed(self.screen.bounds());
            } else {
                draw(self, nav, &mut changed);
                prefs.damage(old, self.screen, changed);
            }
            return;
        }

        let mut updates = std::mem::take(&mut self.updates);
        updates.clear();
        draw(self, nav, &mut |r| merge(&mut updates, r));
        let s = self.screen;
        prefs.damage(old, s, |r| merge(&mut updates, r));
        // Opening a light dialog needs a copy only once. Subsequent presses,
        // live clocks and drags copy just the reported damage.
        if self.presented.len() != self.pixels.len() && !updates.contains(&s.bounds()) {
            self.presented.clone_from(&self.pixels);
        } else {
            self.presented.resize(self.pixels.len(), 0);
        }
        let dialog = prefs.bounds(s);
        for &r in &updates {
            self.compose_region(r, prefs.dark());
            if let Some(area) = dialog
                && let Some(clip) = intersection(area, r)
            {
                ui::with_clip(Some(clip), || {
                    prefs.paint(s, &mut self.presented);
                    if prefs.dark() {
                        ui::invert(s, ui::panel_from_area(s, area), &mut self.presented);
                    }
                });
            }
            changed(r);
        }
        self.updates = updates;
    }

    fn compose_region(&mut self, r: Region, dark: bool) {
        let s = self.screen;
        let nav = self.menu.as_ref().unwrap();
        let board = nav.shows_board().then(|| s.board_bounds());
        let gauge = nav
            .shows_analysis()
            .then(|| analysis::Layout::new(s).eval_bar());
        let qr = nav.pairing_qr(s);
        for row in r.rows(s.width) {
            self.presented[row.clone()].copy_from_slice(&self.pixels[row]);
        }
        if !dark {
            return;
        }

        // Preserve the board, the evaluation gauge and the QR code. A menu,
        // keyboard or settings panel covering those areas still uses the theme.
        let [local, keyboard, account] = self.board_overlays();
        let ui_layers = [
            local.map(|area| ui::panel_from_area(s, area)),
            keyboard,
            account,
        ];
        if board.is_some_and(|b| intersection(r, b) == Some(r))
            && ui_layers
                .iter()
                .flatten()
                .all(|&a| intersection(a, r).is_none())
        {
            return;
        }
        ui::invert(s, r, &mut self.presented);
        for area in [board, gauge, qr].into_iter().flatten() {
            let Some(clip) = intersection(r, area) else {
                continue;
            };
            ui::invert(s, clip, &mut self.presented);
            for layer in ui_layers.into_iter().flatten() {
                if let Some(popup) = intersection(clip, layer) {
                    ui::invert(s, popup, &mut self.presented);
                }
            }
        }
    }
}
