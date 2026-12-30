use crate::{
    Confirmation, Studio,
    files::Work,
    output::Scale,
    program::{Mode, Status},
    render::Plan,
    scene::{Aspect, Color, Fill, Filter, Framing, Look, Mask, Resolution},
};
use pulse_ui::{self as ui, eframe, egui::*, native};
use std::{ops::RangeInclusive, time::Instant};

fn slider<T: emath::Numeric>(
    ui: &mut Ui,
    title: &str,
    value: &mut T,
    range: RangeInclusive<T>,
    suffix: &'static str,
) {
    ui.horizontal(|ui| {
        ui.add_sized([79., 28.], Label::new(title).halign(Align::Min));
        ui.spacing_mut().slider_width = (ui.available_width() - 69.).max(65.);
        ui.add(Slider::new(value, range).suffix(suffix).max_decimals(0));
    });
}

fn options<T: PartialEq + Copy>(ui: &mut Ui, selected: &mut T, items: &[(T, &str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 8.;
        ui.spacing_mut().item_spacing.x = 5.;
        for &(value, name) in items {
            ui.selectable_value(selected, value, name);
        }
    });
}

impl Studio {
    pub(super) fn framing(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let canvas = &mut self.plan.look.canvas;
        let framing = &mut self.plan.look.framing;
        ui.label(ui::section("Frame the shot"));
        ui.label(ui::small(t, "Canvas ratio and short side"));
        options(
            ui,
            &mut canvas.aspect,
            &[
                (Aspect::Wide, "16:9"),
                (Aspect::Classic, "4:3"),
                (Aspect::Square, "1:1"),
                (Aspect::Tall, "9:16"),
            ],
        );
        options(
            ui,
            &mut canvas.resolution,
            &[
                (Resolution::Small, "360 px"),
                (Resolution::Hd, "720 px"),
                (Resolution::Full, "1080 px"),
            ],
        );
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut framing.mirror, "Mirror")
                .on_hover_text("Applies to preview, output and PNG");
            if ui
                .button(format!("Rotate  {}°", framing.quarter_turns as u16 * 90))
                .clicked()
            {
                framing.quarter_turns = (framing.quarter_turns + 1) % 4;
            }
        });
        slider(ui, "Zoom", &mut framing.zoom, 100..=400, "%");
        slider(ui, "Across", &mut framing.pan_x, 0.0..=100., "%");
        slider(ui, "Down", &mut framing.pan_y, 0.0..=100., "%");
        ui.label(ui::small(
            t,
            "Drag the preview to pan where the zoom or aspect ratio leaves room.",
        ));
        ui.collapsing("Crop edges", |ui| {
            ui.label(ui::small(
                t,
                "Remove a percentage of each edge before filling the canvas.",
            ));
            slider(ui, "Left", &mut framing.left, 0..=45, "%");
            slider(ui, "Right", &mut framing.right, 0..=45, "%");
            slider(ui, "Top", &mut framing.top, 0..=45, "%");
            slider(ui, "Bottom", &mut framing.bottom, 0..=45, "%");
        });
        ui.checkbox(&mut self.guides, "Preview grid only");
        if ui.button("Reset framing").clicked() {
            *framing = Framing::default();
        }
    }

    pub(super) fn color(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let c = &mut self.plan.look.color;
        ui.label(ui::section("Color and light"));
        options(
            ui,
            &mut c.filter,
            &[
                (Filter::Natural, "Natural"),
                (Filter::Warm, "Warm"),
                (Filter::Cool, "Cool"),
                (Filter::Vivid, "Vivid"),
                (Filter::Mono, "Mono"),
                (Filter::Film, "Film"),
            ],
        );
        slider(ui, "Light", &mut c.light, -60..=60, "");
        slider(ui, "Contrast", &mut c.contrast, 40..=180, "%");
        slider(ui, "Saturation", &mut c.saturation, 0..=200, "%");
        slider(ui, "Warmth", &mut c.warmth, -50..=50, "");
        ui.label(ui::small(t, "Filters affect the camera, not a replacement photo or studio fill. Color keying uses the original colors."));
        if ui.button("Reset color").clicked() {
            *c = Color::default();
        }
    }

    pub(super) fn background(&mut self, ui: &mut Ui, frame: &eframe::Frame, status: &Status) {
        let t = self.shell.t;
        let b = &mut self.plan.look.background;
        ui.label(ui::section("Background"));
        options(
            ui,
            &mut b.fill,
            &[
                (Fill::Original, "Original"),
                (Fill::Blur, "Blur"),
                (Fill::Solid, "Solid"),
                (Fill::Gradient, "Gradient"),
            ],
        );
        let mut browse = false;
        ui.horizontal(|ui| {
            if let Some(photo) = &self.plan.photo {
                if ui
                    .selectable_label(b.fill == Fill::Photo, "Photo")
                    .clicked()
                {
                    b.fill = Fill::Photo;
                    b.file = Some(photo.path.clone());
                }
                if ui.button("Change…").clicked() {
                    browse = true;
                }
            } else if ui.button("Choose photo…").clicked() {
                browse = true;
            }
        });
        if b.fill == Fill::Photo
            && let Some(path) = &b.file
        {
            ui.add(
                Label::new(ui::small(
                    t,
                    path.file_name().unwrap_or_default().to_string_lossy(),
                ))
                .truncate(),
            )
            .on_hover_text(path.display().to_string());
        }
        if b.fill == Fill::Blur {
            slider(ui, "Blur", &mut b.blur, 1..=14, "");
        }
        if matches!(b.fill, Fill::Solid | Fill::Gradient | Fill::Photo) {
            ui.horizontal_wrapped(|ui| {
                ui.color_edit_button_srgb(&mut b.top);
                ui.label(if b.fill == Fill::Gradient {
                    "Top"
                } else {
                    "Base color"
                });
                if b.fill == Fill::Gradient {
                    ui.color_edit_button_srgb(&mut b.bottom);
                    ui.label("Bottom");
                }
            });
        }
        if b.fill == Fill::Original {
            ui.label(ui::small(t, "Keep the room, soften the edges, or replace the background. Drop a local PNG or JPEG to use it as a backdrop."));
        } else {
            ui.separator();
            ui.label(ui::small(t, "How to separate the foreground"));
            options(
                ui,
                &mut b.mask,
                &[
                    (Mask::Oval, "Oval"),
                    (Mask::Chroma, "Color key"),
                    (Mask::Room, "Room"),
                ],
            );
            match b.mask {
                Mask::Oval => {
                    ui.label(ui::small(t, "A fixed focus area, not person detection."));
                    slider(ui, "Width", &mut b.radius_x, 8..=90, "%");
                    slider(ui, "Height", &mut b.radius_y, 8..=90, "%");
                    slider(ui, "Across", &mut b.center_x, 0..=100, "%");
                    slider(ui, "Down", &mut b.center_y, 0..=100, "%");
                }
                Mask::Chroma => {
                    ui.horizontal_wrapped(|ui| {
                        ui.color_edit_button_srgb(&mut b.key);
                        if ui.button("Green").clicked() {
                            b.key = [0, 255, 0];
                        }
                        if ui.button("Blue").clicked() {
                            b.key = [0, 0, 255];
                        }
                    });
                    let [r, g, blue] = b.key;
                    if r.max(g).max(blue) - r.min(g).min(blue) < 20 {
                        ui.colored_label(t.warning, "Choose a saturated key color.");
                    }
                    ui.label(ui::small(
                        t,
                        "Use an evenly lit colored backdrop. Raise tolerance until it disappears.",
                    ));
                    ui.checkbox(&mut b.despill, "Reduce edge spill");
                }
                Mask::Room => {
                    if let Some(deadline) = status.sample_at {
                        ui.colored_label(
                            t.warning,
                            format!(
                                "Leave the frame  ·  {:.1} s",
                                deadline
                                    .saturating_duration_since(Instant::now())
                                    .as_secs_f32()
                            ),
                        );
                        if ui.button("Cancel sample").clicked() {
                            self.program.clear_plate();
                        }
                    } else {
                        let label = if status.has_plate {
                            "Resample room  ·  3 s"
                        } else {
                            "Sample empty room  ·  3 s"
                        };
                        if ui
                            .add_enabled(status.mode == Mode::Live, Button::new(label))
                            .clicked()
                        {
                            self.program.start_plate();
                        }
                        if status.has_plate && ui.button("Forget room").clicked() {
                            self.program.clear_plate();
                        }
                    }
                    ui.label(ui::small(t, "Start the camera. Sample an empty, steady room. Move out of frame before the countdown ends, then return. This blanks the clean output."));
                }
            }
            if b.mask != Mask::Oval {
                slider(ui, "Tolerance", &mut b.tolerance, 1..=150, "");
            }
            slider(ui, "Softness", &mut b.softness, 1..=75, "");
            ui.label(ui::small(
                t,
                "Check edges before sharing. These effects are not privacy masks.",
            ));
        }
        if browse {
            self.work(Work::background(frame, None, None));
        }
    }

    pub(super) fn replace_plan(&mut self, plan: Plan) {
        if self.program.status().output.armed {
            self.program.arm(false);
            self.shell
                .notice("Preview the new scene, then send the picture again.");
        }
        if plan.needs_room() && !self.program.status().has_plate {
            self.page = 1;
            self.shell
                .notice("Sample an empty room to finish this scene.");
        }
        self.previous = Some(std::mem::replace(&mut self.plan, plan));
    }

    fn recall(&mut self, frame: &eframe::Frame, look: Look) {
        if look.background.fill == Fill::Photo {
            self.work(Work::background(
                frame,
                look.background.file.clone(),
                Some(look),
            ));
        } else {
            self.replace_plan(Plan { look, photo: None });
        }
    }

    fn save_scene(&mut self, name: &str, replace: bool) {
        if let Ok(book) = &mut self.scenes {
            let path = self.shell.dir.join("scenes.json");
            match book.save(&path, name, &self.plan.look, replace) {
                Ok(()) => self.shell.notice("Scene saved on this PC."),
                Err(e) => self.issue = Some(format!("{e:#}")),
            }
        }
    }

    pub(super) fn scene_panel(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let t = self.shell.t;
        ui.label(ui::section("Scenes"));
        ui.label(ui::small(t, "A scene stores framing, canvas, effects and photo path. It never starts the camera or sends video."));
        if self.previous.is_some()
            && ui.button("Swap with previous look").clicked()
            && let Some(plan) = self.previous.take()
        {
            self.replace_plan(plan);
        }
        if let Ok(book) = &self.scenes {
            ui.add(
                TextEdit::singleline(&mut self.name)
                    .char_limit(40)
                    .desired_width(ui.available_width() - 14.)
                    .hint_text("Scene name"),
            );
            let name = self.name.trim().to_owned();
            let replace = book.find(&name).is_some();
            let label = if replace {
                "Update scene…"
            } else {
                "Save current look"
            };
            if ui
                .add_enabled_ui(!name.is_empty(), |ui| ui::primary(ui, t, label))
                .inner
                .clicked()
            {
                if replace {
                    self.confirm = Some(Confirmation::Replace(name));
                } else {
                    self.save_scene(&name, false);
                }
            }
        }
        let mut selected = None;
        match &self.scenes {
            Ok(book) if !book.presets.is_empty() => {
                ui.label(ui::small(t, "My scenes   ·   click to apply"));
                for (index, preset) in book.presets.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui::glyph_button(ui, "\u{e74d}", "Remove scene").clicked() {
                            self.confirm = Some(Confirmation::Remove(index));
                        }
                        let [w, h] = preset.look.canvas.size();
                        let detail = format!("{w} × {h}  ·  {:?}", preset.look.color.filter);
                        if ui::item(ui, t, &preset.name, &detail, preset.look == self.plan.look)
                            .clicked()
                        {
                            self.name.clone_from(&preset.name);
                            selected = Some(preset.look.clone());
                        }
                    });
                }
            }
            Ok(_) => {}
            Err(message) => {
                ui.colored_label(t.danger, message);
                ui.label(ui::small(t, "Saving is disabled to protect scenes.json. Back it up, repair or move it, then reopen Webcam."));
                if ui.button("Show data folder").clicked()
                    && let Err(e) = native::reveal(&self.shell.dir)
                {
                    self.issue = Some(format!("Cannot show data folder: {e}"));
                }
            }
        }
        ui.separator();
        ui.label(ui::small(t, "Built-in looks"));
        for (name, look) in Look::builtins() {
            if ui.selectable_label(look == self.plan.look, name).clicked() {
                self.name.clear();
                selected = Some(look);
            }
        }
        if ui.button("Reset to natural").clicked() {
            self.name.clear();
            selected = Some(Look::default());
        }
        if let Some(look) = selected {
            self.recall(frame, look);
        }
    }

    pub(super) fn confirm_scene(&mut self, ctx: &Context) {
        let Some(action) = self.confirm.take() else {
            return;
        };
        let t = self.shell.t;
        let (title, button) = match &action {
            Confirmation::Replace(name) => (format!("Replace “{name}”?"), "Replace"),
            Confirmation::Remove(_) => ("Remove this saved scene?".to_owned(), "Remove"),
        };
        let close = ui::dialog(ctx, t, &title, |ui| {
            ui.label(
                "This changes the local scene library, not your snapshots or original pictures.",
            );
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    return true;
                }
                if ui.button(RichText::new(button).color(t.danger)).clicked() {
                    match &action {
                        Confirmation::Replace(name) => self.save_scene(name, true),
                        Confirmation::Remove(index) => {
                            if let Ok(book) = &mut self.scenes
                                && let Err(e) =
                                    book.remove(&self.shell.dir.join("scenes.json"), *index)
                            {
                                self.issue = Some(format!("{e:#}"));
                            }
                        }
                    }
                    return true;
                }
                false
            })
            .inner
        });
        if !close {
            self.confirm = Some(action);
        }
    }

    pub(super) fn output_panel(&mut self, ui: &mut Ui, status: &Status) {
        let t = self.shell.t;
        ui.label(ui::section("Clean output"));
        ui.label(ui::small(
            t,
            "Borderless video only. Drag anywhere in the output window to move it.",
        ));
        let previous = self.scale;
        options(
            ui,
            &mut self.scale,
            &[
                (Scale::Fit, "Fit screen"),
                (Scale::Native, "1:1"),
                (Scale::Half, "Half"),
            ],
        );
        if status.output.open {
            let [w, h] = status.output.size;
            ui.label(format!("{w} × {h} px  ·  clean window"));
            if self.scale != previous || ui.button("Center and blank").clicked() {
                self.show_output();
            }
            if status.output.shortcut {
                ui.label(ui::small(t, "Ctrl+Alt+M mutes globally while open."));
            } else {
                ui.colored_label(
                    t.warning,
                    "Ctrl+Alt+M unavailable. Use Mute here or Esc in the clean window.",
                );
            }
        }
        ui.separator();
        ui.label(ui::section("OBS Virtual Camera"));
        for text in [
            "1. Open clean output. It starts black behind your other windows.",
            "2. In OBS, add Window Capture and select Rusty Webcam - Clean Output. Choose Windows Graphics Capture; turn off Capture Cursor.",
            "3. Select Send picture here. Check the OBS preview. Fit the source to the OBS canvas.",
            "4. Start Virtual Camera in OBS. In your meeting app, select OBS Virtual Camera as the camera.",
        ] {
            ui.add(Label::new(text).wrap());
        }
        ui.label(ui::small(t, "Keep the window open and restored. If blank, check Mute, Send picture and the selected window. Try BitBlt instead, or reopen the source in OBS. Stop Virtual Camera in OBS when done."));
        ui.label(ui::small(t, "Webcam installs no driver. Do not select OBS Virtual Camera as the input here: that can create a feedback loop."));
        ui.separator();
        ui.label(ui::section("PNG snapshots"));
        ui.label(ui::small(t, "Snapshot saves to the local Webcam folder. Save as lets you choose another destination."));
        if ui.button("Show snapshots folder").clicked() {
            let path = self.shell.dir.join("Snapshots");
            if !path.exists() {
                self.shell
                    .notice("The folder is created by the first quick snapshot.");
            } else if let Err(e) = native::reveal(&path) {
                self.issue = Some(format!("Cannot open the snapshots folder: {e}"));
            }
        }
    }
}
