use super::*;

fn preset_buttons(ui: &mut Ui) -> Option<Preset> {
    let mut clicked = None;
    ui.group(|ui| {
        ui.label("Apply preset");
        ui.horizontal(|ui| {
            for (preset, label) in [
                (Preset::Native, "Native"),
                (Preset::Libra2, "Libra 2"),
                (Preset::Colour, "Libra Colour"),
            ] {
                if ui.button(label).clicked() {
                    clicked = Some(preset);
                }
            }
        });
    });
    ui.separator();
    clicked
}

impl SettingsUi {
    fn controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().slider_width = 92.;

        section(ui, "Performance", |ui| {
            if let Some(preset) = preset_buttons(ui) {
                let next = preset.performance();
                self.settings.performance = next;
            }
            let s = &mut self.settings.performance;
            ui.label("Simulated CPU clock (MHz)");
            ui.add(Slider::new(&mut s.clock_mhz, 100..=Performance::UNLIMITED)
                .step_by(10.)
                .custom_formatter(|v, _| if v as u16 == Performance::UNLIMITED {
                    "Unlimited".into()
                } else { format!("{v:.0}") })
                .custom_parser(|text| {
                    let text = text.trim();
                    if text.eq_ignore_ascii_case("Unlimited") {
                        Some(f64::from(Performance::UNLIMITED))
                    } else {
                        text.parse().ok()
                    }
                }))
                .on_hover_text("Simulated timing model, not the host clock or cycle-accurate CPU emulation. 1000 MHz uses estimated Kobo Libra 2 CPU timings. Unlimited removes the CPU limit. Render worker count is separate.");
            ui.weak(format!(
                "{} render worker{}",
                s.workers,
                if s.workers == 1 { "" } else { "s" }
            ));
            ui.label(if self.calibration.is_empty() {
                "Calibrating host…"
            } else {
                "Host calibration complete"
            })
            .on_hover_text(&self.calibration);
            ui.add(
                Slider::new(&mut s.input, 0..=500)
                    .suffix(" ms")
                    .text("Touch delay"),
            );
            ui.add(Slider::new(&mut s.fps, 0..=60).text("FPS cap"))
                .on_hover_text("Limits simulated preview updates, not the desktop UI. 0 removes the cap. Panel latency still applies.");
        });
        section(ui, "E-ink", |ui| {
            if let Some(preset) = preset_buttons(ui) {
                let next = preset.eink();
                self.settings.eink = next;
            }
            let s = &mut self.settings.eink;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut s.panel, Panel::Monochrome, "Black & white");
                ui.selectable_value(&mut s.panel, Panel::Color, "Color");
            });
            if s.panel == Panel::Color {
                ui.weak("Color test · half-resolution hues");
            }
            ui.horizontal(|ui| {
                ui.label("Levels");
                for n in [2, 4, 16, 256] {
                    ui.selectable_value(&mut s.levels, n, n.to_string());
                }
            });
            ui.add(
                Slider::new(&mut s.partial, 0..=1500)
                    .suffix(" ms")
                    .text("Partial"),
            );
            ui.add(
                Slider::new(&mut s.full, 0..=2500)
                    .suffix(" ms")
                    .text("Full"),
            );
            ui.add(Slider::new(&mut s.interval, 0..=50).text("Clean threshold"))
                .on_hover_text(
                    "Uncalibrated repeated updates per board square or UI grid cell before cleaning is due. Board debt cleans after an untimed move, puzzle completion or session change; UI debt cleans at a settled page or dialog transition outside typing. Never during a gesture or live timed game. Status-only updates do not count. 0 disables routine cleaning.",
                );
            ui.add(
                Slider::new(&mut s.ghost, 0..=60)
                    .suffix("%")
                    .text("Ghosting"),
            );
            ui.checkbox(&mut s.flash, "Flash on full refresh");
            ui.checkbox(&mut self.settings.highlight, "Highlight changed pixels");
            ui.checkbox(&mut self.settings.chart, "Display test");
            if self.settings.chart {
                ui.checkbox(&mut self.settings.animate, "Moving test bar");
            }
            if ui.button("Full refresh").clicked() {
                self.events.push(Input::Clean);
            }
        });
    }
}
#[test]
fn preset_buttons_only_write_their_section_once() {
    let ctx = Context::default();
    let mut display = SettingsUi::default();
    let frame = |display: &mut SettingsUi, events| {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 1000.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    display.controls(ui);
                });
            },
        )
    };
    let click = |display: &mut SettingsUi, label: &str, row: usize| {
        let output = frame(display, vec![]);
        let centers: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let Shape::Text(text) = &shape.shape
                    && text.galley.text() == label
                {
                    Some(text.pos + text.galley.size() / 2.)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(centers.len(), 2);
        let pos = centers[row];
        for pressed in [true, false] {
            frame(
                display,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    };
    frame(&mut display, vec![]);
    display.settings.eink.flash = true;
    display.settings.eink.ghost = 19;
    let custom_panel = display.settings.eink;
    click(&mut display, "Libra Colour", 0);
    assert!(display.settings.performance == Preset::Colour.performance());
    assert!(display.settings.eink == custom_panel);
    display.settings.performance.clock_mhz = 750;
    display.settings.performance.input = 123;
    let custom_speed = display.settings.performance;
    click(&mut display, "Libra 2", 1);
    assert!(display.settings.eink == Preset::Libra2.eink());
    assert!(display.settings.performance == custom_speed);
    click(&mut display, "Native", 0);
    assert!(display.settings.eink == Preset::Libra2.eink());

    click(&mut display, "Native", 1);
}
pub fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    ui.separator();
    heading(ui, title, body);
}
fn heading(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    CollapsingHeader::new(RichText::new(title).strong())
        .default_open(true)
        .show(ui, body);
}
pub struct SettingsUi {
    pub settings: Settings,
    pub events: Vec<Input>,
    pub calibration: String,
    pub samples: [u8; 3],
}
impl Default for SettingsUi {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            events: vec![],
            calibration: String::new(),
            samples: Settings::default().levels.map(Option::unwrap_or_default),
        }
    }
}
impl SettingsUi {
    pub fn sidebar(&mut self, ui: &mut Ui, running: bool, signed: bool) {
        let s = &mut self.settings;
        heading(ui, "Resolution", |ui| {
            let names = DEVICES.map(|device| {
                let (name, w, h) = device.spec(s.custom);
                if device == Device::Custom {
                    name.to_owned()
                } else {
                    format!("{name}   {w} × {h}")
                }
            });
            let mut index = DEVICES.iter().position(|&d| d == s.device).unwrap();
            pick(ui, "resolution", &mut index, &names);
            s.device = DEVICES[index];
            let (_, mut width, mut height) = s.device.spec(s.custom);
            let custom = s.device == Device::Custom;
            ui.add_enabled_ui(custom, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Width");
                    ui.add(
                        DragValue::new(&mut width)
                            .range(ink_protocol::WIDTH_RANGE)
                            .update_while_editing(false),
                    );
                    ui.label("Height");
                    ui.add(
                        DragValue::new(&mut height)
                            .range(width + 1..=ink_protocol::MAX_HEIGHT)
                            .update_while_editing(false),
                    );
                });
            });
            if custom {
                s.custom = (width, height);
            }
        });
        section(ui, "App", |ui| {
            ui.checkbox(&mut s.offline, "Offline (mock network)");
            ui.weak("Mock account");
            ui.horizontal(|ui| {
                for (label, value) in [("Mock sign in", true), ("Mock sign out", false)] {
                    if ui
                        .add_enabled(running && signed != value, Button::new(label))
                        .clicked()
                    {
                        self.events.push(Input::Mock(value));
                    }
                }
            });
            heading(ui, "Status line", |ui| {
                ui.checkbox(&mut s.status, "Enable status line");
                ui.add_enabled_ui(s.status, |ui| {
                    ui.checkbox(&mut s.clock, "Local time");
                    ui.weak("Simulated readings");
                    Grid::new("status-values").show(ui, |ui| {
                        for ((label, reading), sample) in ["Cellular", "Wi-Fi", "Battery"]
                            .into_iter()
                            .zip(&mut s.levels)
                            .zip(&mut self.samples)
                        {
                            let mut visible = reading.is_some();
                            ui.checkbox(&mut visible, label);
                            ui.spacing_mut().slider_width = 83.;
                            ui.add_enabled(visible, Slider::new(sample, 0..=100).suffix("%"));
                            *reading = visible.then_some(*sample);
                            ui.end_row();
                        }
                    });
                });
            });
        });
        self.controls(ui);
    }
}
fn pick(ui: &mut Ui, id: &str, idx: &mut usize, options: &[String]) {
    ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .selected_text(&options[*idx])
        .show_ui(ui, |ui| {
            for (i, s) in options.iter().enumerate() {
                ui.selectable_value(idx, i, s);
            }
        });
}
