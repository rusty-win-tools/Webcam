#[path = "pictures.rs"]
mod pictures;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusty_webcam_engine::{
    bridge,
    camera::{self, Device, Profile},
    output::{Scale, Window},
    program::{Mode, Program},
    render::{self, Plan, Surface},
    scene::{Book, Fill, Look},
    video::Video,
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::Arc,
    thread::{self, JoinHandle},
    time::Instant,
};

enum Completed {
    Devices(Vec<Device>),
    Background(Plan),
    Snapshot(PathBuf),
}

pub struct Engine {
    context: bridge::Context,
    program: Arc<Program>,
    camera: Option<Video>,
    devices: Vec<Device>,
    discovery: u64,
    plan: Plan,
    previous: Option<Plan>,
    window: Option<Window>,
    scale: Scale,
    snapshot_id: u64,
    staged: Option<Arc<Surface>>,
    job_id: u64,
    job: Option<JoinHandle<Result<Completed>>>,
}

impl Default for Engine {
    fn default() -> Self {
        let context = bridge::Context::default();
        Self {
            program: Program::new(&context),
            context,
            camera: None,
            devices: Vec::new(),
            discovery: 0,
            plan: Plan::default(),
            previous: None,
            window: None,
            scale: Scale::Fit,
            snapshot_id: 0,
            staged: None,
            job_id: 0,
            job: None,
        }
    }
}

fn confirm(request: &Value) -> Result<()> {
    ensure!(
        request["confirmed"] == true,
        "Review and confirm this action first."
    );
    Ok(())
}

fn selected_scene(request: &Value, book: &Book) -> Result<usize> {
    let name = request["name"].as_str().context("Choose a saved scene.")?;
    let index = book
        .find(name)
        .context("That scene no longer exists. Reload Scenes.")?;
    let expected: Look = serde_json::from_value(request["expected"].clone())?;
    ensure!(
        book.presets[index].look == expected,
        "This scene changed. Reload Scenes first."
    );
    Ok(index)
}

impl Engine {
    fn stop(&mut self) {
        self.staged = None;
        self.program.arm(false);
        self.program.end();
        self.camera = None;
    }

    fn begin_snapshot(&mut self) -> Result<u64> {
        let status = self.program.status();
        ensure!(status.ready, "Wait for a processed picture first.");
        let frame = status.current.context("No processed picture.")?;
        self.snapshot_id = self.snapshot_id.wrapping_add(1);
        self.staged = Some(frame.image.clone());
        Ok(self.snapshot_id)
    }

    fn take_snapshot(&mut self, request: &Value) -> Result<Arc<Surface>> {
        confirm(request)?;
        ensure!(
            request["ticket"].as_u64() == Some(self.snapshot_id) && self.program.status().ready,
            "This snapshot is no longer available. Try again."
        );
        self.staged.take().context("Choose Snapshot first.")
    }

    fn configure(&mut self, next: Plan, replace: bool) -> Result<()> {
        ensure!(
            !matches!(self.program.status().mode, Mode::Frozen | Mode::Muted),
            "Resume video before editing a look."
        );
        next.look.validate()?;
        let b = &next.look.background;
        if b.fill == Fill::Photo {
            ensure!(
                next.photo
                    .as_ref()
                    .is_some_and(|photo| b.file.as_ref() == Some(&photo.path)),
                "Choose a background photo first."
            );
        }
        let resize = self.plan.look.canvas != next.look.canvas;
        if replace || resize || next.look.background != self.plan.look.background {
            self.program.arm(false);
        }
        if resize
            && self.program.status().output.open
            && let Some(window) = &self.window
        {
            window.show(next.look.canvas.size(), self.scale)?;
        }
        self.program.configure(next.clone());
        let previous = std::mem::replace(&mut self.plan, next);
        if replace {
            self.previous = Some(previous);
        }
        Ok(())
    }

    fn scene(&self, request: &Value) -> Result<Plan> {
        let look = match request["source"].as_str() {
            Some("swap") => return self.previous.clone().context("Apply a scene first."),
            Some("reset") => Look::default(),
            Some("builtin") => {
                let index: usize = serde_json::from_value(request["index"].clone())?;
                Look::builtins()
                    .get(index)
                    .context("Choose a built-in look.")?
                    .1
                    .clone()
            }
            Some("saved") => {
                let book = Book::open(&crate::data_dir()?.join("scenes.json"))?;
                let index = selected_scene(request, &book)?;
                book.presets[index].look.clone()
            }
            _ => bail!("Choose a scene."),
        };
        Ok(Plan { look, photo: None })
    }

    fn describe_look(&self, result: &mut Value) {
        result["look"] = json!(self.plan.look);
        result["background_preview"] = self
            .plan
            .photo
            .as_deref()
            .map_or(Value::Null, pictures::preview);
    }

    // Keep the command pipe available for mute, blank and stop during image I/O.
    fn begin_job(
        &mut self,
        title: &str,
        work: impl FnOnce() -> Result<Completed> + Send + 'static,
    ) -> Result<Value> {
        ensure!(self.job.is_none(), "Finish the current operation first.");
        self.job = Some(thread::Builder::new().name(title.into()).spawn(work)?);
        self.job_id = self.job_id.wrapping_add(1);
        Ok(json!({"job":self.job_id, "title":title}))
    }

    fn open_photo(&mut self, mut look: Look, paths: Value) -> Result<Value> {
        ensure!(
            !matches!(self.program.status().mode, Mode::Frozen | Mode::Muted),
            "Resume the video before applying a photo."
        );
        self.begin_job("Opening background", move || {
            let photo = Arc::new(pictures::select(&paths)?);
            look.background.file = Some(photo.path.clone());
            look.background.fill = Fill::Photo;
            Ok(Completed::Background(Plan {
                look,
                photo: Some(photo),
            }))
        })
    }

    fn finish_job(&mut self) -> Result<Value> {
        let result = self
            .job
            .take()
            .context("No operation in progress.")?
            .join()
            .map_err(|_| anyhow::anyhow!("Operation interrupted. Please try again."))??;
        match result {
            Completed::Devices(devices) => {
                self.devices = devices;
                let mut data = self.status(false);
                data["devices"] =
                    Value::Array(self.devices.iter().map(|d| json!(d.name)).collect());
                data["discovery"] = json!(self.discovery);
                Ok(data)
            }
            Completed::Background(plan) => {
                self.configure(plan, true)?;
                let mut data = self.status(false);
                self.describe_look(&mut data);
                Ok(data)
            }
            Completed::Snapshot(path) => {
                let mut data = self.status(false);
                data["path"] = json!(path);
                Ok(data)
            }
        }
    }

    fn library(&self, op: &str, request: &Value) -> Result<Value> {
        let path = crate::data_dir()?.join("scenes.json");
        let mut data =
            json!({"builtins":Look::builtins().map(|(name,look)|json!({"name":name,"look":look}))});
        let mut book = match Book::open(&path) {
            Ok(book) => book,
            Err(error) if op == "scenes" => {
                data["error"] = json!(format!(
                    "Scenes are protected. Repair or move scenes.json: {error:#}"
                ));
                return Ok(data);
            }
            Err(error) => return Err(error),
        };
        match op {
            "save" => book.save(
                &path,
                request["name"].as_str().context("Name the scene.")?,
                &self.plan.look,
                false,
            )?,
            "update" | "remove" => {
                confirm(request)?;
                let index = selected_scene(request, &book)?;
                if op == "remove" {
                    book.remove(&path, index)?;
                } else {
                    let name = book.presets[index].name.clone();
                    book.save(&path, &name, &self.plan.look, true)?;
                }
            }
            _ => {}
        }
        data["saved"] = json!(book.presets);
        Ok(data)
    }

    fn status(&mut self, include_frame: bool) -> Value {
        let mut result = json!({});
        if let Some(end) = self.camera.as_mut().and_then(Video::finished) {
            self.stop();
            if let Err(error) = end {
                result["error"] = json!(format!("Camera stopped. {error:#}"));
            }
        }
        let changed = include_frame && self.context.changed();
        let status = self.program.status();
        if !status.ready {
            self.staged = None;
        }
        let mode = match status.mode {
            Mode::Off if self.camera.is_some() => "Waiting",
            Mode::Off => "Off",
            Mode::Waiting => "Waiting",
            Mode::Live => "Live",
            Mode::Frozen => "Frozen",
            Mode::Muted => "Muted",
        };
        let output = status.output;
        let deadline = status
            .sample_at
            .map(|at| at.saturating_duration_since(Instant::now()).as_secs_f32());
        result["state"] = json!({
            "mode":mode, "input":status.input, "size":self.plan.look.canvas.size(),
            "fps":status.fps,"ready":status.ready,"has_room":status.has_plate,"sampling":deadline,
            "can_swap":self.previous.is_some(), "has_picture":status.current.is_some(),
            "output":{"open":output.open,"sending":output.armed,"failed":output.failed,"size":output.size,"shortcut":output.shortcut}
        });
        if changed && let Some(picture) = status.current {
            result["frame"] = json!({"size":picture.preview.size,
                "pixels":STANDARD.encode(picture.preview.pixels.as_flattened())});
        }
        result
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        let op = request["op"].as_str().context("Missing camera action.")?;
        if op == "check_job" {
            ensure!(
                request["job"].as_u64() == Some(self.job_id),
                "That operation is no longer available."
            );
            if self.job.as_ref().is_some_and(|job| !job.is_finished()) {
                return Ok(json!({"job": self.job_id}));
            }
            return self.finish_job();
        }
        ensure!(
            self.job.is_none()
                || matches!(
                    op,
                    "poll"
                        | "stop"
                        | "shutdown"
                        | "mute"
                        | "blank"
                        | "close_output"
                        | "cancel_snapshot"
                        | "scenes"
                        | "folder"
                ),
            "Finish the current operation first."
        );
        let mut extra = json!({});
        match op {
            "init" => extra["profiles"] = json!(Profile::ALL.map(Profile::label)),
            "poll" => {}
            "devices" => {
                confirm(request)?;
                ensure!(self.camera.is_none(), "Stop the camera first.");
                self.devices.clear();
                self.discovery = self.discovery.wrapping_add(1);
                return self.begin_job("Finding cameras", || {
                    camera::devices()
                        .map(Completed::Devices)
                        .context("Check Windows camera access and the camera connection")
                });
            }
            "start" => {
                confirm(request)?;
                ensure!(self.camera.is_none(), "Stop the current camera first.");
                ensure!(
                    request["discovery"].as_u64() == Some(self.discovery),
                    "Refresh and select the camera again."
                );
                let device: usize = serde_json::from_value(request["device"].clone())?;
                let profile: usize = serde_json::from_value(request["profile"].clone())?;
                let device = self
                    .devices
                    .get(device)
                    .context("Select a camera first.")?
                    .clone();
                let profile = *Profile::ALL.get(profile).context("Choose an input mode.")?;
                self.program.arm(false);
                self.camera = Some(Video::start(device, profile, self.program.clone())?);
            }
            "stop" => self.stop(),
            "shutdown" => {
                self.stop();
                self.window = None;
            }
            "freeze" => self.program.freeze(),
            "mute" => {
                if self.program.status().mode == Mode::Off && self.camera.is_some() {
                    self.stop();
                } else {
                    self.program.mute();
                }
            }
            "resume" => {
                if self.program.status().output.armed {
                    confirm(request)?;
                }
                self.program.resume();
            }
            "configure" => {
                let look: Look = serde_json::from_value(request["look"].clone())?;
                self.configure(
                    Plan {
                        look,
                        photo: self.plan.photo.clone(),
                    },
                    false,
                )?;
            }
            "pan" => {
                let status = self.program.status();
                ensure!(
                    status.mode == Mode::Live && status.input.iter().all(|n| *n > 0),
                    "Start the live camera first."
                );
                let drag: [f32; 2] = serde_json::from_value(request["drag"].clone())?;
                ensure!(
                    drag.into_iter().all(|n| n.abs() <= 2.),
                    "Drag within the preview."
                );
                let mut next = self.plan.clone();
                render::pan(&mut next.look, status.input, drag);
                self.configure(next, false)?;
            }
            "photo" | "relink" => {
                let look = if op == "relink" {
                    let book = Book::open(&crate::data_dir()?.join("scenes.json"))?;
                    let index = selected_scene(request, &book)?;
                    let stored = book.presets[index].look.clone();
                    ensure!(
                        stored.background.fill == Fill::Photo,
                        "Choose a photo scene."
                    );
                    stored
                } else {
                    self.plan.look.clone()
                };
                return self.open_photo(look, request["paths"].clone());
            }
            "sample" => {
                confirm(request)?;
                ensure!(
                    self.plan.needs_room() && self.program.status().mode == Mode::Live,
                    "Select the room mask with live video first."
                );
                self.program.start_plate();
            }
            "clear_room" => self.program.clear_plate(),
            "apply" => {
                let plan = self.scene(request)?;
                if plan.look.background.fill == Fill::Photo && plan.photo.is_none() {
                    let paths = json!([plan.look.background.file]);
                    return self.open_photo(plan.look, paths);
                }
                self.configure(plan, true)?;
            }
            "scenes" | "save" | "update" | "remove" => {
                extra["library"] = self.library(op, request)?
            }
            "folder" => {
                let dir = crate::data_dir()?;
                let path = match request["kind"].as_str() {
                    Some("scenes") => dir,
                    Some("snapshots") => dir.join("Snapshots"),
                    _ => bail!("Choose the scene or quick snapshots folder."),
                };
                ensure!(
                    path.is_dir(),
                    "The folder is created by the first quick snapshot."
                );
                extra["path"] = json!(path);
            }
            "begin_snapshot" => extra["ticket"] = json!(self.begin_snapshot()?),
            "cancel_snapshot" => {
                if request["ticket"].as_u64() == Some(self.snapshot_id) {
                    self.staged = None;
                }
            }
            "snapshot" => {
                let image = self.take_snapshot(request)?;
                let folder = match request["quick"].as_bool() {
                    Some(true) => None,
                    Some(false) => Some(
                        request["folder"]
                            .as_str()
                            .context("Select a local folder.")?,
                    ),
                    None => bail!("Choose where to save the snapshot."),
                };
                let folder = folder.map(str::to_owned);
                let name = request["name"].as_str().map(str::to_owned);
                return self.begin_job("Saving PNG snapshot", move || {
                    let path = pictures::destination(folder.as_deref(), name.as_deref())?;
                    pictures::save(&image, &path)?;
                    Ok(Completed::Snapshot(path))
                });
            }
            "open_output" => {
                confirm(request)?;
                self.scale = match request["scale"].as_str() {
                    Some("fit") => Scale::Fit,
                    Some("native") => Scale::Native,
                    Some("half") => Scale::Half,
                    _ => bail!("Choose an output size."),
                };
                if self.window.is_none() {
                    self.window = Some(Window::new(self.program.clone())?);
                }
                if let Some(window) = &self.window
                    && let Err(error) = window.show(self.plan.look.canvas.size(), self.scale)
                {
                    self.window = None;
                    return Err(error)
                        .context("Cannot show output. Try reopening the clean window.");
                }
            }
            "close_output" => {
                self.program.arm(false);
                self.window = None;
            }
            "send" => {
                confirm(request)?;
                self.program.arm(true);
                ensure!(
                    self.program.status().output.armed,
                    "Open clean output and wait for a processed picture."
                );
            }
            "blank" => self.program.arm(false),
            _ => bail!("Unknown camera action."),
        }
        let mut result = self.status(matches!(op, "poll" | "freeze"));
        if matches!(op, "init" | "apply") {
            self.describe_look(&mut result);
        } else if op == "pan" {
            result["look"] = json!(self.plan.look);
        }
        if let (Some(target), Value::Object(fields)) = (result.as_object_mut(), extra) {
            target.extend(fields);
        }
        Ok(result)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
        self.window = None;
        if let Some(job) = self.job.take() {
            let _ = job.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_start_discovery_output_or_sampling_without_explicit_consent() {
        let mut engine = Engine::default();
        let init = engine.handle(&json!({"op":"init"})).unwrap();
        assert_eq!(init["state"]["mode"], "Off");
        for op in [
            "devices",
            "start",
            "snapshot",
            "send",
            "sample",
            "open_output",
        ] {
            assert!(engine.handle(&json!({"op":op})).is_err());
        }
        assert!(engine.camera.is_none() && engine.window.is_none());
        assert!(
            engine
                .handle(
                    &json!({"op":"start","confirmed":true,"discovery":1,"device":0,"profile":0})
                )
                .is_err()
        );
    }

    #[test]
    fn processed_thumbnail_is_fresh_and_mute_clears_it() {
        let mut engine = Engine::default();
        let image = || Surface {
            size: [1, 1],
            pixels: vec![[1, 2, 3, 255]],
        };
        engine.program.begin();
        let input = Arc::new(image());
        let request = engine.program.request(Instant::now(), &input).unwrap();
        engine.program.publish(request, image(), 30.);
        let data = engine.handle(&json!({"op":"poll"})).unwrap();
        assert_eq!(data["frame"]["pixels"], STANDARD.encode([1, 2, 3, 255]));
        assert!(
            engine
                .handle(&json!({"op":"poll"}))
                .unwrap()
                .get("frame")
                .is_none()
        );
        assert!(
            engine
                .handle(&json!({"op":"snapshot"}))
                .unwrap_err()
                .to_string()
                .contains("confirm")
        );
        let muted = engine.handle(&json!({"op":"mute"})).unwrap();
        assert_eq!(muted["state"]["has_picture"], false);
        assert!(
            engine
                .handle(&json!({"op":"snapshot","confirmed":true,"quick":true}))
                .is_err()
        );
    }

    #[test]
    fn sharing_requires_a_ready_picture_and_fresh_consent_after_background_changes() {
        let mut engine = Engine::default();
        let image = || Surface {
            size: [1, 1],
            pixels: vec![[5, 10, 20, 255]],
        };
        let send = json!({"op": "send", "confirmed": true});
        engine.program.open_output(false, [1, 1]);
        engine.program.begin();
        assert!(engine.handle(&send).is_err());
        let input = Arc::new(image());
        let request = engine.program.request(Instant::now(), &input).unwrap();
        engine.program.publish(request, image(), 30.);
        assert!(engine.handle(&json!({"op": "send"})).is_err());
        engine.handle(&send).unwrap();
        assert!(engine.program.present().is_some());
        engine.handle(&json!({"op":"freeze"})).unwrap();
        assert!(engine.handle(&json!({"op":"resume"})).is_err());
        engine
            .handle(&json!({"op":"resume","confirmed":true}))
            .unwrap();
        assert!(engine.program.present().is_none());
        let mut next = engine.plan.look.clone();
        next.background.fill = Fill::Blur;
        engine
            .handle(&json!({"op":"configure","look":next}))
            .unwrap();
        let fresh = engine.program.request(Instant::now(), &input).unwrap();
        engine.program.publish(fresh, image(), 30.);
        assert!(engine.program.present().is_none());
        engine.handle(&send).unwrap();
        assert!(engine.program.present().is_some());
        engine.handle(&json!({"op":"stop"})).unwrap();
        assert!(engine.program.present().is_none());
    }

    #[test]
    fn save_dialog_pins_the_clicked_frame_and_mute_cancels_the_reservation() -> Result<()> {
        let mut engine = Engine::default();
        let image = |color| Surface {
            size: [1, 1],
            pixels: vec![[color, 0, 0, 255]],
        };
        engine.program.begin();
        let raw = Arc::new(image(7));
        let publish = |program: &Program, color| {
            program.publish(
                program.request(Instant::now(), &raw).unwrap(),
                image(color),
                30.,
            );
        };
        publish(&engine.program, 12);
        let first = engine.begin_snapshot()?;
        publish(&engine.program, 33);
        assert!(engine.take_snapshot(&json!({"ticket":first})).is_err());
        let selected = engine.take_snapshot(&json!({"ticket":first,"confirmed":true}))?;
        assert_eq!(selected.pixels[0][0], 12);
        let second = engine.begin_snapshot()?;
        assert!(
            engine
                .take_snapshot(&json!({"ticket":first,"confirmed":true}))
                .is_err()
        );
        engine.handle(&json!({"op":"mute"}))?;
        assert!(engine.staged.is_none());
        assert!(
            engine
                .take_snapshot(&json!({"ticket":second,"confirmed":true}))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn handoff_applies_one_background_only_and_never_starts_or_shares() -> Result<()> {
        let file = tempfile::Builder::new()
            .suffix(".png")
            .tempfile_in(".")?
            .into_temp_path();
        let path = std::env::current_dir()?.join(file.file_name().unwrap());
        image::RgbImage::from_pixel(4, 3, image::Rgb([20, 30, 40])).save(&file)?;
        let original = std::fs::read(&file)?;
        let mut engine = Engine::default();
        let base = engine.handle(&json!({"op":"apply","source":"builtin","index":1}))?;
        engine.handle(&json!({"op":"photo","paths":[path]}))?;
        let data = engine.finish_job()?;
        assert_eq!(data["look"]["background"]["fill"], "Photo");
        assert_eq!(data["look"]["framing"], base["look"]["framing"]);
        assert_eq!(data["background_preview"]["size"], json!([4, 3]));
        engine.handle(&json!({"op":"photo","paths":[path,path]}))?;
        assert!(engine.finish_job().is_err());
        assert_eq!(data["look"], json!(engine.plan.look));
        assert!(engine.camera.is_none() && engine.window.is_none());
        assert_eq!(engine.discovery, 0);
        assert!(!engine.program.status().output.armed);
        assert_eq!(std::fs::read(file)?, original);
        Ok(())
    }

    #[test]
    fn background_worker_keeps_safety_controls_available_and_rejects_stale_jobs() -> Result<()> {
        let mut engine = Engine::default();
        let (release, wait) = std::sync::mpsc::channel();
        engine.program.begin();
        let started = engine.begin_job("Opening background", move || {
            wait.recv()?;
            Ok(Completed::Background(Plan::default()))
        })?;
        let pending = json!({"op":"check_job","job":started["job"]});
        assert_eq!(engine.handle(&pending)?["job"], started["job"]);
        assert!(engine.handle(&json!({"op":"check_job","job":0})).is_err());
        assert!(
            engine
                .handle(&json!({"op":"apply","source":"reset"}))
                .is_err()
        );
        let muted = engine.handle(&json!({"op":"mute"}))?;
        assert_eq!(muted["state"]["mode"], "Muted");
        engine.handle(&json!({"op":"blank"}))?;
        release.send(())?;
        assert!(engine.finish_job().is_err());
        assert!(engine.previous.is_none());
        assert!(engine.handle(&pending).is_err());
        engine.handle(&json!({"op":"stop"}))?;
        Ok(())
    }

    #[test]
    fn invalid_look_does_not_replace_current_or_previous_scene() {
        let mut engine = Engine::default();
        let first = engine
            .handle(&json!({"op":"apply","source":"builtin","index":2}))
            .unwrap();
        let mut bad = first["look"].clone();
        bad["framing"]["zoom"] = json!(0);
        assert!(
            engine
                .handle(&json!({"op":"configure","look":bad}))
                .is_err()
        );
        assert_eq!(json!(engine.plan.look), first["look"]);
        let swapped = engine
            .handle(&json!({"op":"apply","source":"swap"}))
            .unwrap();
        assert_eq!(swapped["look"], json!(Look::default()));
    }
}
