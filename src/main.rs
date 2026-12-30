#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod camera;
mod files;
mod output;
mod panels;
mod program;
mod render;
mod scene;

use anyhow::Result;
use camera::{Camera, Device, Profile};
use files::{Done, Work};
use output::{Scale, Window};
use program::{Mode, Program, Status};
use pulse_ui::{self as ui, Shell, eframe, egui::*, native};
use render::Plan;
use scene::{Book, Fill};
use std::{path::PathBuf, sync::Arc, time::Duration};

fn main() {
    ui::run("Webcam", Studio::new);
}

fn pressed(ctx: &Context, modifiers: Modifiers, key: Key) -> bool {
    ctx.input_mut(|i| {
        let mut pressed = false;
        i.events.retain(|event| {
            if let Event::Key {
                key: k,
                pressed: true,
                modifiers: m,
                repeat,
                ..
            } = event
                && *k == key
                && m.matches_exact(modifiers)
            {
                pressed |= !repeat;
                return false;
            }
            true
        });
        pressed
    })
}

enum Confirmation {
    Replace(String),
    Remove(usize),
}

struct Studio {
    shell: Shell,
    page: usize,
    program: Arc<Program>,
    devices: Vec<Device>,
    selected: Option<usize>,
    profile: Profile,
    camera: Option<Camera>,
    plan: Plan,
    previous: Option<Plan>,
    guides: bool,
    texture: Option<TextureHandle>,
    displayed: Option<Arc<ColorImage>>,
    window: Option<Window>,
    scale: Scale,
    scenes: Result<Book, String>,
    name: String,
    confirm: Option<Confirmation>,
    work: Option<Work>,
    last_snapshot: Option<PathBuf>,
    issue: Option<String>,
    closing: bool,
    closed: bool,
}

impl Studio {
    fn new(cc: &eframe::CreationContext<'_>, shell: Shell) -> Self {
        let scenes = Book::open(&shell.dir.join("scenes.json")).map_err(|e| format!("{e:#}"));
        Self {
            shell,
            page: 0,
            program: Program::new(&cc.egui_ctx),
            devices: Vec::new(),
            selected: None,
            profile: Profile::default(),
            camera: None,
            plan: Plan::default(),
            previous: None,
            guides: false,
            texture: None,
            displayed: None,
            window: None,
            scale: Scale::default(),
            scenes,
            name: String::new(),
            confirm: None,
            work: None,
            last_snapshot: None,
            issue: None,
            closing: false,
            closed: false,
        }
    }

    fn work(&mut self, result: Result<Work>) {
        match result {
            Ok(work) => self.work = Some(work),
            Err(e) => self.issue = Some(format!("{e:#}")),
        }
    }

    fn find(&mut self) {
        if self.work.is_some() || self.camera.is_some() {
            return;
        }
        self.devices.clear();
        self.selected = None;
        self.issue = None;
        self.work(Work::devices());
    }

    fn start(&mut self, ctx: &Context) {
        if self.camera.is_some() || self.closing {
            return;
        }
        let Some(device) = self.selected.and_then(|i| self.devices.get(i)) else {
            return;
        };
        self.issue = None;
        match Camera::start(device.clone(), self.profile, self.program.clone()) {
            Ok(camera) => {
                self.camera = Some(camera);
                ctx.send_viewport_cmd(ViewportCommand::Title("Camera on  •  Rusty Webcam".into()));
            }
            Err(e) => {
                self.issue = Some(format!("Start failed. Check Windows camera access: {e:#}"))
            }
        }
    }

    fn stop(&self) {
        if let Some(camera) = &self.camera {
            camera.stop();
        }
    }

    fn toggle_freeze(&self) {
        if self.program.status().mode == Mode::Frozen {
            self.program.resume();
        } else {
            self.program.freeze();
        }
    }

    fn toggle_mute(&self) {
        if self.program.status().mode == Mode::Muted {
            self.program.resume();
        } else {
            self.program.mute();
        }
    }

    fn show_output(&mut self) {
        if self.closing {
            return;
        }
        if self.window.is_none() {
            match Window::new(self.program.clone()) {
                Ok(window) => self.window = Some(window),
                Err(e) => {
                    self.issue = Some(format!(
                        "Cannot open clean output: {e}. Close other output windows and retry."
                    ));
                    return;
                }
            }
        }
        if let Err(e) = self
            .window
            .as_ref()
            .unwrap()
            .show(self.plan.look.canvas.size(), self.scale)
        {
            self.issue = Some(format!("Cannot show output: {e}. Reopen the clean window."));
            self.window = None;
        }
    }

    fn close_output(&mut self) {
        if let Some(window) = &self.window
            && let Err(e) = window.hide()
        {
            self.issue = Some(format!("Cannot hide the output: {e}"));
            self.window = None;
        }
    }

    fn snapshot(&mut self, frame: &eframe::Frame, choose: bool) {
        if self.closing || self.work.is_some() {
            return;
        }
        let status = self.program.status();
        if !status.ready {
            return;
        }
        if let Some(picture) = status.current {
            let folder = (!choose).then(|| self.shell.dir.join("Snapshots"));
            self.work(Work::snapshot(frame, picture.image.clone(), folder));
        }
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some(camera) = &mut self.camera {
            if let Some(result) = camera.finished() {
                self.camera = None;
                ctx.send_viewport_cmd(ViewportCommand::Title("Rusty Webcam".into()));
                if let Err(e) = result {
                    self.issue = Some(format!("Camera stopped. {e:#}"));
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if let Some(work) = &self.work {
            if work.finished() {
                match self.work.take().unwrap().result() {
                    Ok(Done::Cameras(list)) => {
                        self.devices = list;
                        self.selected = None;
                    }
                    Ok(Done::Background(photo, scene)) => {
                        let mut look = scene.unwrap_or_else(|| self.plan.look.clone());
                        look.background.file = Some(photo.path.clone());
                        look.background.fill = Fill::Photo;
                        self.replace_plan(Plan {
                            look,
                            photo: Some(photo),
                        });
                    }
                    Ok(Done::Snapshot(path)) => {
                        self.shell
                            .notice(format!("Snapshot saved  ·  {}", path.display()));
                        self.last_snapshot = Some(path);
                    }
                    Ok(Done::Cancelled) => {}
                    Err(e) => {
                        self.issue = Some(format!("{e:#}"));
                        self.closing = false;
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(75));
            }
        }
    }

    fn closing(&mut self, ctx: &Context) {
        if self.closed {
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.closing = true;
            self.confirm = None;
            self.stop();
            self.close_output();
        }
        if self.closing && self.camera.is_none() && self.work.is_none() {
            self.closed = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn shortcut(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let ctrl = |key| pressed(ctx, Modifiers::CTRL, key);
        if ctrl(Key::M) {
            self.toggle_mute();
        }
        if ctrl(Key::F) {
            self.toggle_freeze();
        }
        if ctrl(Key::S) {
            self.snapshot(frame, false);
        }
        if pressed(ctx, Modifiers::CTRL | Modifiers::SHIFT, Key::S) {
            self.snapshot(frame, true);
        }
        if ctrl(Key::Q) {
            self.stop();
        }
        if self.camera.is_some() && pressed(ctx, Modifiers::NONE, Key::Escape) {
            self.program.mute();
        }
        for (page, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
            .into_iter()
            .enumerate()
        {
            if ctrl(key) {
                self.page = page;
            }
        }
        match ui::dropped(ctx).as_slice() {
            [] => {}
            [_] if self.work.is_some()
                || matches!(self.program.status().mode, Mode::Muted | Mode::Frozen) =>
            {
                self.shell.notice("Finish the current operation and resume the preview before dropping a background.");
            }
            [path] => {
                self.page = 1;
                self.work(Work::background(frame, Some(path.clone()), None));
            }
            _ => self.shell.notice("Choose one background image at a time."),
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let state = self.program.status();
        let stopping = self.camera.as_ref().is_some_and(Camera::stopping);
        ui::header(ui, "Camera", |ui| {
            if self.camera.is_some() {
                if ui
                    .add_enabled(
                        !stopping,
                        Button::new(RichText::new("Stop").color(t.danger)),
                    )
                    .on_hover_text("Release camera   Ctrl+Q")
                    .clicked()
                {
                    self.stop();
                }
                let mute = if state.mode == Mode::Muted {
                    "Unmute"
                } else {
                    "Mute"
                };
                if ui
                    .add_enabled(!stopping, Button::new(mute))
                    .on_hover_text("Black video; camera stays on   Ctrl+M")
                    .clicked()
                {
                    self.toggle_mute();
                }
                let freeze = if state.mode == Mode::Frozen {
                    "Resume"
                } else {
                    "Freeze"
                };
                if ui
                    .add_enabled(state.ready, Button::new(freeze))
                    .on_hover_text("Hold the current picture   Ctrl+F")
                    .clicked()
                {
                    self.toggle_freeze();
                }
                let (label, color) = match state.mode {
                    Mode::Off => ("Stopping", t.sub),
                    Mode::Waiting => ("Waiting for video", t.warning),
                    Mode::Live => ("●  Live", t.series[0]),
                    Mode::Frozen => ("●  Frozen", t.warning),
                    Mode::Muted => ("●  Muted", t.danger),
                };
                ui.label(RichText::new(label).font(ui::bold(15.)).color(color));
            } else {
                if ui
                    .add_enabled_ui(
                        self.selected.is_some() && self.work.is_none() && !self.closing,
                        |ui| ui::primary(ui, t, "Start camera"),
                    )
                    .inner
                    .clicked()
                {
                    self.start(ui.ctx());
                }
                ui::badge(ui, t, "Camera off");
            }
        });
        ui.horizontal(|ui| {
            if let Some(work) = &self.work {
                ui.spinner();
                ui.label(format!("{}…", work.label));
            } else if self.camera.is_none() {
                let find = if self.devices.is_empty() {
                    "Find cameras"
                } else {
                    "Refresh"
                };
                if ui.button(find).clicked() {
                    self.find();
                }
                let name = self
                    .selected
                    .and_then(|index| self.devices.get(index))
                    .map_or("Choose a camera", |device| device.name.as_str());
                let width = (ui.available_width() - 190.).max(180.);
                ui.add_enabled_ui(!self.devices.is_empty(), |ui| {
                    ComboBox::from_id_salt("device")
                        .width(width)
                        .truncate()
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            ui.set_max_width(width);
                            for (index, device) in self.devices.iter().enumerate() {
                                ui.selectable_value(
                                    &mut self.selected,
                                    Some(index),
                                    format!("{}  ·  {}", index + 1, device.name),
                                );
                            }
                        });
                });
                ComboBox::from_id_salt("input mode")
                    .width(165.)
                    .selected_text(self.profile.label())
                    .show_ui(ui, |ui| {
                        for profile in Profile::ALL {
                            ui.selectable_value(&mut self.profile, profile, profile.label());
                        }
                    })
                    .response
                    .on_hover_text("Input preference. Shared leaves format control to Windows.");
            } else if let Some(device) = self.selected.and_then(|index| self.devices.get(index)) {
                ui.label(ui::small(
                    t,
                    if matches!(state.mode, Mode::Muted | Mode::Frozen) {
                        "Camera still on   ·   Stop to release"
                    } else {
                        "Video only   ·   No microphone"
                    },
                ));
                ui.add(Label::new(&device.name).truncate())
                    .on_hover_text(&device.name);
            }
        });
        if let Some(issue) = &self.issue {
            let dismiss = ui
                .horizontal(|ui| {
                    let close = ui::glyph_button(ui, "\u{e711}", "Dismiss").clicked();
                    ScrollArea::vertical()
                        .max_height(75.)
                        .id_salt("problem")
                        .show(ui, |ui| {
                            ui.add(Label::new(RichText::new(issue).color(t.danger)).wrap());
                        });
                    close
                })
                .inner;
            if dismiss {
                self.issue = None;
            }
        }
    }

    fn preview(&mut self, ui: &mut Ui, status: &Status, height: f32) {
        let t = self.shell.t;
        if let Some(image) = status.current.as_ref().map(|p| p.preview.clone()) {
            if self
                .displayed
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, &image))
            {
                if let Some(texture) = &mut self.texture {
                    texture.set(image.clone(), TextureOptions::LINEAR);
                } else {
                    self.texture = Some(ui.ctx().load_texture(
                        "Camera preview",
                        image.clone(),
                        TextureOptions::LINEAR,
                    ));
                }
                self.displayed = Some(image);
            }
        } else {
            self.displayed = None;
            self.texture = None;
        }
        let draggable = self.page == 0 && status.mode == Mode::Live && self.work.is_none();
        let (rect, response) = ui.allocate_exact_size(
            vec2(ui.available_width(), height),
            if draggable {
                Sense::drag()
            } else {
                Sense::hover()
            },
        );
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let dark = self.texture.is_some() || status.mode == Mode::Muted;
        p.rect_filled(rect, 10, if dark { Color32::BLACK } else { t.panel });
        if let Some(texture) = &self.texture {
            let src = texture.size_vec2();
            let scale = (rect.width() / src.x).min(rect.height() / src.y);
            let picture = Rect::from_center_size(rect.center(), src * scale);
            p.image(
                texture.id(),
                picture,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
            if self.guides && self.page == 0 {
                let line = Stroke::new(1_f32, Color32::from_white_alpha(140));
                for fraction in [1. / 3., 2. / 3.] {
                    p.hline(
                        picture.x_range(),
                        picture.top() + picture.height() * fraction,
                        line,
                    );
                    p.vline(
                        picture.left() + picture.width() * fraction,
                        picture.y_range(),
                        line,
                    );
                }
            }
            if draggable {
                if response.dragged() {
                    let delta = response.drag_delta() / picture.size();
                    render::pan(&mut self.plan.look, status.input, [delta.x, delta.y]);
                }
                response
                    .on_hover_cursor(CursorIcon::Grab)
                    .on_hover_text("Drag to frame a cropped or zoomed picture.");
            }
        } else {
            let (heading, hint) = match status.mode {
                Mode::Muted => ("Video muted", "Camera on. Both views are black."),
                Mode::Waiting => ("Starting video", "Waiting for a fresh camera frame"),
                Mode::Off if self.devices.is_empty() => (
                    "Private until you start",
                    "Find cameras to list available devices",
                ),
                Mode::Off if self.selected.is_none() => (
                    "Choose a video source",
                    "Select a camera above, then press Start",
                ),
                Mode::Off => ("Camera ready", "Start camera to preview video"),
                _ => ("Preparing preview", "Waiting for the next frame"),
            };
            let ink = if dark { Color32::WHITE } else { t.ink };
            let sub = if dark { Color32::LIGHT_GRAY } else { t.sub };
            p.text(
                rect.center() - vec2(0., 38.),
                Align2::CENTER_CENTER,
                "\u{e722}",
                ui::symbol(28.),
                t.accent,
            );
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                heading,
                ui::bold(18.),
                ink,
            );
            p.text(
                rect.center() + vec2(0., 27.),
                Align2::CENTER_CENTER,
                hint,
                FontId::proportional(13.),
                sub,
            );
        }
        p.rect_stroke(rect, 10, Stroke::new(1_f32, t.line), StrokeKind::Inside);
    }

    fn monitor(&mut self, ui: &mut Ui, frame: &eframe::Frame, status: &Status, height: f32) {
        let t = self.shell.t;
        self.preview(ui, status, (height - 165.).clamp(155., 850.));
        let [w, h] = self.plan.look.canvas.size();
        let [iw, ih] = status.input;
        let detail = if iw > 0 {
            format!(
                "{iw} × {ih} in    ·    {w} × {h} out    ·    {:.0} fps",
                status.fps
            )
        } else {
            format!("{w} × {h} out    ·    Video only")
        };
        ui.label(ui::small(t, detail));
        ui.horizontal_wrapped(|ui| {
            let snapshot = status.ready && self.work.is_none();
            if ui
                .add_enabled(snapshot, Button::new("Snapshot"))
                .on_hover_text("Save full-size PNG   Ctrl+S")
                .clicked()
            {
                self.snapshot(frame, false);
            }
            if ui
                .add_enabled(snapshot, Button::new("Save as…"))
                .on_hover_text("Save PNG elsewhere   Ctrl+Shift+S")
                .clicked()
            {
                self.snapshot(frame, true);
            }
            if let Some(path) = &self.last_snapshot
                && ui
                    .button("Show last")
                    .on_hover_text(path.display().to_string())
                    .clicked()
                && let Err(e) = native::reveal(path)
            {
                self.issue = Some(format!(
                    "Cannot show the last snapshot. Check the file location: {e}"
                ));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if !status.output.open {
                if ui.button("Open clean output").clicked() {
                    self.show_output();
                }
                if ui.button("OBS setup").clicked() {
                    self.page = 4;
                }
            } else {
                let on = status.output.armed;
                if ui
                    .add_enabled_ui(on || (status.ready && !status.output.failed), |ui| {
                        ui::primary(ui, t, if on { "Blank output" } else { "Send picture" })
                    })
                    .inner
                    .clicked()
                {
                    self.program.arm(!on);
                }
                if ui.button("Close output").clicked() {
                    self.close_output();
                }
            }
        });
        let (color, message) = if status.output.failed {
            (t.danger, "Output failed. Close it and retry at Fit size.")
        } else if status.output.armed && status.mode == Mode::Muted {
            (t.warning, "Output black. Unmute sends live video.")
        } else if status.output.armed && status.mode == Mode::Frozen {
            (t.warning, "Sending a frozen picture to clean output.")
        } else if status.output.armed && status.current.is_none() {
            (t.warning, "Output armed. Waiting for video.")
        } else if status.output.armed {
            (t.series[0], "●  Sending to clean output")
        } else if status.output.open {
            (t.sub, "Output black. Send picture when ready.")
        } else {
            (t.sub, "Clean output off. Camera preview stays local.")
        };
        ui.label(RichText::new(message).size(13.).color(color));
    }

    fn workspace(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let t = self.shell.t;
        let status = self.program.status();
        let height = ui.available_height().max(315.);
        let right = (ui.available_width() * 0.39).clamp(292., 385.);
        let left = ui.available_width() - right - ui.spacing().item_spacing.x - 12.;
        ScrollArea::vertical()
            .id_salt("workspace")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(left);
                        self.monitor(ui, frame, &status, height);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(right);
                        ui::panel(ui, t, |ui| {
                            ScrollArea::vertical()
                                .id_salt(("controls", self.page))
                                .auto_shrink([false, false])
                                .max_height(height - 38.)
                                .show(ui, |ui| {
                                    let hold = matches!(status.mode, Mode::Muted | Mode::Frozen);
                                    if hold && self.page != 4 {
                                        ui.colored_label(
                                            t.warning,
                                            "Resume video to edit this picture.",
                                        );
                                    }
                                    ui.add_enabled_ui(
                                        self.page == 4 || (!hold && self.work.is_none()),
                                        |ui| match self.page {
                                            0 => self.framing(ui),
                                            1 => self.background(ui, frame, &status),
                                            2 => self.color(ui),
                                            3 => self.scene_panel(ui, frame),
                                            _ => self.output_panel(ui, &status),
                                        },
                                    );
                                });
                        });
                    });
                });
            });
    }
}

impl eframe::App for Studio {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        let before = self.plan.clone();
        self.poll(ctx);
        self.closing(ctx);
        if self.confirm.is_none() && !self.closing {
            self.shortcut(ctx, frame);
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e722}", "Framing"),
                ("\u{e91b}", "Background"),
                ("\u{e790}", "Color"),
                ("\u{e8a9}", "Scenes"),
                ("\u{e7f4}", "Output"),
            ],
            "Ctrl+M   Mute video\nCtrl+F   Freeze\nCtrl+S   Snapshot",
        );
        ui::body(self.shell.t).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            ui.add_enabled_ui(!self.closing, |ui| {
                self.toolbar(ui);
                self.workspace(ui, frame);
            });
        });
        self.confirm_scene(ctx);
        if before.look != self.plan.look
            || before.photo.as_ref().map(Arc::as_ptr) != self.plan.photo.as_ref().map(Arc::as_ptr)
        {
            self.program.configure(self.plan.clone());
            if before.look.canvas != self.plan.look.canvas && self.program.status().output.open {
                self.show_output();
                self.shell
                    .notice("Canvas changed. Check the clean window and send the picture again.");
            }
        }
        self.shell.finish(ctx);
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.stop();
        self.program.end();
    }
}
