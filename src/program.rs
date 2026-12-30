use crate::{
    output::Signal,
    render::{Plan, Surface},
};
use pulse_ui::egui::{ColorImage, Context};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Waiting,
    Live,
    Frozen,
    Muted,
}

#[derive(Default, Clone, Copy)]
pub struct Output {
    pub open: bool,
    pub armed: bool,
    pub shortcut: bool,
    pub failed: bool,
    pub size: [usize; 2],
}

pub struct Picture {
    pub image: Arc<Surface>,
    pub preview: Arc<ColorImage>,
}

#[derive(Clone)]
pub struct Status {
    pub mode: Mode,
    pub output: Output,
    pub current: Option<Arc<Picture>>,
    pub fps: f32,
    pub input: [usize; 2],
    pub has_plate: bool,
    pub sample_at: Option<Instant>,
    pub ready: bool,
}

pub struct Request {
    epoch: u64,
    pub plan: Arc<Plan>,
    pub plate: Option<Arc<Surface>>,
}

struct State {
    status: Status,
    plan: Arc<Plan>,
    plate: Option<Arc<Surface>>,
    epoch: u64,
    after: Instant,
}

impl State {
    fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.after = Instant::now();
    }

    fn reset_video(&mut self, mode: Mode) {
        self.invalidate();
        self.status.mode = mode;
        self.status.current = None;
        self.status.ready = false;
        self.status.fps = 0.;
        self.status.sample_at = None;
    }

    fn remove_plate(&mut self) {
        self.plate = None;
        self.status.has_plate = false;
        self.status.sample_at = None;
        if self.plan.needs_room() {
            self.status.output.armed = false;
            self.status.ready = false;
            self.status.current = None;
        }
    }
}

pub struct Program {
    state: Mutex<State>,
    ctx: Context,
    pub window: Signal,
}

impl Program {
    pub fn new(ctx: &Context) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                status: Status {
                    mode: Mode::Off,
                    output: Output::default(),
                    current: None,
                    fps: 0.,
                    input: [0; 2],
                    has_plate: false,
                    sample_at: None,
                    ready: false,
                },
                plan: Arc::default(),
                plate: None,
                epoch: 0,
                after: Instant::now(),
            }),
            ctx: ctx.clone(),
            window: Signal::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.window.repaint();
        self.ctx.request_repaint();
    }

    pub fn status(&self) -> Status {
        self.lock().status.clone()
    }

    pub fn begin(&self) {
        self.update(|s| {
            s.reset_video(Mode::Waiting);
            s.status.output.armed = false;
            s.status.input = [0; 2];
            s.remove_plate();
        });
    }

    pub fn end(&self) {
        self.update(|s| {
            s.reset_video(Mode::Off);
            s.status.output.armed = false;
            s.status.input = [0; 2];
            s.remove_plate();
        });
    }

    pub fn mute(&self) {
        self.update(|s| {
            if s.status.mode != Mode::Off {
                s.reset_video(Mode::Muted);
            }
        });
    }

    pub fn freeze(&self) {
        self.update(|s| {
            if s.status.mode == Mode::Live && s.status.ready {
                s.invalidate();
                s.status.mode = Mode::Frozen;
            }
        });
    }

    pub fn resume(&self) {
        self.update(|s| {
            if matches!(s.status.mode, Mode::Muted | Mode::Frozen) {
                s.reset_video(Mode::Waiting);
            }
        });
    }

    pub fn configure(&self, plan: Plan) {
        self.update(|s| {
            s.invalidate();
            if s.plan.look.canvas != plan.look.canvas || (plan.needs_room() && s.plate.is_none()) {
                s.status.output.armed = false;
                s.status.current = None;
            }
            if !plan.needs_room() {
                s.status.sample_at = None;
            }
            if s.status.mode == Mode::Frozen {
                s.status.output.armed = false;
                s.reset_video(Mode::Muted);
            }
            s.status.ready = false;
            s.plan = Arc::new(plan);
        });
    }

    pub fn start_plate(&self) {
        self.update(|s| {
            if s.status.mode == Mode::Live && s.plan.needs_room() {
                s.invalidate();
                s.status.output.armed = false;
                s.status.ready = false;
                s.status.sample_at = Some(Instant::now() + Duration::from_secs(3));
            }
        });
    }

    pub fn clear_plate(&self) {
        self.update(|s| {
            s.invalidate();
            s.remove_plate();
        });
    }

    pub fn processing(&self) -> bool {
        matches!(self.lock().status.mode, Mode::Waiting | Mode::Live)
    }

    pub fn request(&self, arrived: Instant, source: &Arc<Surface>) -> Option<Request> {
        let mut s = self.lock();
        if arrived < s.after || !matches!(s.status.mode, Mode::Waiting | Mode::Live) {
            return None;
        }
        if s.plate.as_ref().is_some_and(|p| p.size != source.size) {
            s.remove_plate();
            self.window.repaint();
        }
        s.status.input = source.size;
        if let Some(deadline) = s.status.sample_at
            && arrived >= deadline
        {
            s.plate = Some(source.clone());
            s.status.has_plate = true;
            s.status.sample_at = None;
        }
        Some(Request {
            epoch: s.epoch,
            plan: s.plan.clone(),
            plate: s.plate.clone(),
        })
    }

    pub fn publish(&self, request: Request, image: Surface, fps: f32) {
        let picture = Arc::new(Picture {
            preview: image.thumbnail(),
            image: Arc::new(image),
        });
        let send = {
            let mut s = self.lock();
            // Mute, freeze, stop and scene changes invalidate work already in flight.
            if request.epoch != s.epoch || !matches!(s.status.mode, Mode::Waiting | Mode::Live) {
                return;
            }
            s.status.mode = Mode::Live;
            s.status.fps = fps;
            s.status.current = Some(picture);
            s.status.ready =
                s.status.sample_at.is_none() && (!s.plan.needs_room() || s.status.has_plate);
            s.status.output.armed
        };
        if send {
            self.window.repaint();
        }
        self.ctx.request_repaint();
    }

    pub fn open_output(&self, shortcut: bool, size: [usize; 2]) {
        self.update(|s| {
            s.status.output = Output {
                open: true,
                shortcut,
                size,
                ..Output::default()
            };
        });
    }

    pub fn close_output(&self) {
        self.update(|s| s.status.output = Output::default());
    }

    pub fn paint_failed(&self) {
        let mut s = self.lock();
        s.status.output.failed = true;
        s.status.output.armed = false;
        drop(s);
        self.ctx.request_repaint();
    }

    pub fn arm(&self, send: bool) {
        self.update(|s| {
            let status = &mut s.status;
            status.output.armed =
                send && status.output.open && !status.output.failed && status.ready;
        });
    }

    pub fn present(&self) -> Option<Arc<Surface>> {
        let s = self.lock();
        if !s.status.output.open || !s.status.output.armed {
            return None;
        }
        s.status
            .current
            .as_ref()
            .map(|picture| picture.image.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Fill, Mask};

    fn frame(color: u8) -> Surface {
        Surface {
            size: [4, 3],
            pixels: vec![[color, 0, 0, 255]; 12],
        }
    }

    #[test]
    fn late_frames_cannot_replace_frozen_muted_or_stopped_output() {
        let p = Program::new(&Context::default());
        let raw = Arc::new(frame(1));
        let offer = |n| p.publish(p.request(Instant::now(), &raw).unwrap(), frame(n), 30.);
        p.open_output(true, [4, 3]);
        p.begin();
        offer(1);
        assert!(p.present().is_none());
        p.arm(true);
        let pending = p.request(Instant::now(), &raw).unwrap();
        p.freeze();
        p.publish(pending, frame(2), 30.);
        assert_eq!(p.present().unwrap().pixels[0][0], 1);
        let stale = Instant::now() - Duration::from_millis(1);
        p.resume();
        assert!(p.request(stale, &raw).is_none());
        offer(3);
        let pending = p.request(Instant::now(), &raw).unwrap();
        p.mute();
        p.publish(pending, frame(4), 30.);
        assert!(p.present().is_none());
        assert!(p.status().current.is_none());
        p.resume();
        offer(5);
        assert_eq!(p.present().unwrap().pixels[0][0], 5);
        let pending = p.request(Instant::now(), &raw).unwrap();
        p.end();
        p.begin();
        p.publish(pending, frame(6), 30.);
        assert!(!p.status().ready);
        offer(7);
        assert!(p.present().is_none());
    }

    #[test]
    fn sampling_is_explicit_disarms_output_and_drops_the_plate_on_stop() {
        let p = Program::new(&Context::default());
        let mut plan = Plan::default();
        plan.look.background.fill = Fill::Gradient;
        plan.look.background.mask = Mask::Room;
        p.configure(plan);
        p.open_output(false, [4, 3]);
        p.begin();
        let raw = Arc::new(frame(1));
        p.publish(p.request(Instant::now(), &raw).unwrap(), frame(2), 30.);
        p.arm(true);
        assert!(p.present().is_none());
        p.start_plate();
        let request = p
            .request(Instant::now() + Duration::from_secs(4), &raw)
            .unwrap();
        assert!(Arc::ptr_eq(request.plate.as_ref().unwrap(), &raw));
        p.publish(request, frame(3), 30.);
        assert!(p.present().is_none());
        p.arm(true);
        assert!(p.present().is_some());
        p.end();
        assert!(!p.status().has_plate);
        assert_eq!(Arc::strong_count(&raw), 1);
    }
}
