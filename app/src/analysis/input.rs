//! Meaning of a contact, retained across worker updates and delayed delivery.
use super::*;
use crate::Point;

#[derive(Clone)]
pub(crate) struct Target {
    control: Option<Pressed>,
    cursor: usize,
    meaning: Meaning,
}

#[derive(Clone)]
enum Meaning {
    Board,
    Outside { dismiss: bool },
    Control,
    Slider(usize),
    Deeper(DeeperAction),
    // Keep the original line without copying its SAN strings. Only the prefix
    // through the tapped move determines what the gesture would play.
    Variation(Arc<CloudEval>),
}

fn variation(eval: &CloudEval, row: usize) -> &[String] {
    if row == 0 {
        &eval.pv
    } else {
        eval.lines.get(row).map_or(&[], |line| line.pv.as_slice())
    }
}

impl Target {
    pub(crate) fn is_board(&self) -> bool {
        matches!(self.meaning, Meaning::Board)
    }

    pub(crate) fn valid(&self, analysis: &Analysis) -> bool {
        if !self.is_board() && self.cursor != analysis.history.cursor {
            return false;
        }
        match (&self.meaning, self.control) {
            (Meaning::Deeper(action), _) => analysis.engine().deeper_action() == Some(*action),
            (Meaning::Variation(old), Some(Pressed::Pv((row, index)))) => {
                let EngineState::Ready(current) = &analysis.engine.state else {
                    return false;
                };
                variation(old, row)
                    .get(..=index)
                    .is_some_and(|prefix| variation(current, row).get(..=index) == Some(prefix))
            }
            _ => true,
        }
    }

    pub(crate) fn accepts_tap(
        &self,
        analysis: &Analysis,
        screen: Screen,
        from: Point,
        at: Point,
    ) -> bool {
        if self.is_board() {
            let board = screen.for_analysis();
            return board.locate(from.0, from.1) == board.locate(at.0, at.1);
        }
        if analysis.control_at(screen, at).map(|(control, _)| control) != self.control {
            return false;
        }
        match (&self.meaning, self.control) {
            (Meaning::Slider(index), Some(Pressed::Settings(SettingsHit::Slider(kind)))) => {
                SettingsLayout::new(screen).slider(kind).index(at.0) == *index
            }
            (Meaning::Outside { dismiss }, _) => {
                analysis.dismisses_layer(screen, at) == *dismiss && !analysis.board_hit(screen, at)
            }
            _ => true,
        }
    }
}

impl Analysis {
    pub(super) fn invalidate_contacts(&mut self) {
        self.release();
        self.input_revision = self.input_revision.wrapping_add(1);
    }

    pub(super) fn input_layer(&self) -> impl PartialEq + use<> {
        (
            self.settings_open,
            self.settings_dropdown_open,
            self.options_open,
            self.menu_open,
            self.board.flipped,
            self.annotating(),
        )
    }

    fn board_hit(&self, screen: Screen, (x, y): Point) -> bool {
        !self.modal_open() && !self.menu_open && Layout::new(screen).board.contains(x, y)
    }

    fn dismisses_layer(&self, screen: Screen, (x, y): Point) -> bool {
        self.menu_open
            || self.settings_dropdown_open
            || (self.settings_open && !SettingsLayout::new(screen).frame.bounds.contains(x, y))
            || (self.options_open && !OptionsLayout::new(screen).frame.bounds.contains(x, y))
    }

    pub(crate) fn capture(&mut self, screen: Screen, point: Point) -> (Target, Option<Region>) {
        let hit = self.control_at(screen, point);
        let control = hit.map(|(control, _)| control);
        self.pressed = control.filter(|p| *p != Pressed::Evaluation);
        let meaning = match control {
            Some(Pressed::Pv(_)) => {
                let EngineState::Ready(eval) = &self.engine.state else {
                    unreachable!("PV hit requires an evaluation");
                };
                Meaning::Variation(eval.clone())
            }
            Some(Pressed::Deeper) => Meaning::Deeper(
                self.engine()
                    .deeper_action()
                    .expect("visible deeper action"),
            ),
            Some(Pressed::Settings(SettingsHit::Slider(kind))) => {
                Meaning::Slider(SettingsLayout::new(screen).slider(kind).index(point.0))
            }
            Some(_) => Meaning::Control,
            None if self.board_hit(screen, point) => Meaning::Board,
            None => Meaning::Outside {
                dismiss: self.dismisses_layer(screen, point),
            },
        };
        (
            Target {
                control,
                cursor: self.history.cursor,
                meaning,
            },
            hit.map(|(_, region)| region),
        )
    }

    fn control_at(&self, screen: Screen, point: crate::Point) -> Option<(Pressed, Region)> {
        let (x, y) = point;
        if self.options_open {
            return OptionsLayout::new(screen)
                .hit(x, y)
                .map(|(hit, r)| (Pressed::Options(hit), r));
        }
        if self.menu_open {
            return options::menu_hit(screen, point).map(|(hit, r)| (Pressed::Menu(hit), r));
        }
        if self.settings_open {
            return SettingsLayout::new(screen)
                .hit(x, y, self.settings_dropdown_open)
                .map(|(hit, r)| (Pressed::Settings(hit), r));
        }
        self.page_control(screen, &Layout::new(screen), point)
    }

    pub(super) fn page_control(
        &self,
        screen: Screen,
        layout: &Layout,
        point: crate::Point,
    ) -> Option<(Pressed, Region)> {
        let (x, y) = point;
        if layout.engine.contains(x, y) {
            let toggle = layout.engine_toggle(screen);
            if toggle.contains(x, y) {
                return Some((Pressed::Evaluation, toggle));
            }
            if let Some(threat) = layout
                .engine_threat(screen, self.threat_available())
                .filter(|r| r.contains(x, y))
            {
                return Some((Pressed::Threat, threat));
            }
            let cog = layout.settings_toggle(screen);
            if cog.contains(x, y) {
                return Some((Pressed::SettingsButton, cog));
            }
            let engine = self.engine();
            if let Some(deeper) = layout
                .engine_deeper(screen, &engine)
                .filter(|r| r.contains(x, y))
            {
                return Some((Pressed::Deeper, deeper));
            }
            return render::pv_hit(&engine, screen, layout, point)
                .map(|(hit, r)| (Pressed::Pv(hit), r));
        }
        self.history
            .control_at(screen, layout, point)
            .map(|(hit, r)| (Pressed::History(hit), r))
    }

    pub fn press(&mut self, screen: &Screen, point: crate::Point) -> bool {
        let old = self.pressed;
        self.capture(*screen, point);
        self.pressed != old
    }

    pub fn release(&mut self) -> bool {
        self.pressed.take().is_some()
    }

    pub(super) fn play_pv(&mut self, row: usize, index: usize) -> bool {
        let EngineState::Ready(eval) = &self.engine.state else {
            return false;
        };
        let pv = variation(eval, row);
        if index >= pv.len() {
            return false;
        }
        let mut position = self.board.position().clone();
        let mut moves = Vec::with_capacity(index + 1);
        for san in &pv[..=index] {
            let Ok(san) = san.parse::<SanPlus>() else {
                return false;
            };
            let Ok(m) = san.san.to_move(&position) else {
                return false;
            };
            position.play_unchecked(m);
            moves.push(m);
        }
        self.invalidate_contacts();
        self.board.play_variation(&moves);
        self.sync_history(true);
        true
    }
}
