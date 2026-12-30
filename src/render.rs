use crate::scene::{Background, Color, Fill, Filter, Framing, Look, Mask};
use anyhow::Result;
use pulse_ui::egui::{Color32, ColorImage};
use rayon::{ThreadPool, ThreadPoolBuilder, prelude::*};
use std::{path::PathBuf, sync::Arc};

// Top-down BGRA throughout, including the native clean window's DIB.
pub type Pixel = [u8; 4];

pub struct Surface {
    pub size: [usize; 2],
    pub pixels: Vec<Pixel>,
}

impl Surface {
    fn blank([w, h]: [usize; 2]) -> Self {
        Self {
            size: [w, h],
            pixels: vec![[0; 4]; w * h],
        }
    }

    pub fn thumbnail(&self) -> Arc<ColorImage> {
        let [w, h] = self.size;
        let step = w.max(h).div_ceil(960);
        let size = [w.div_ceil(step), h.div_ceil(step)];
        let mut pixels = Vec::with_capacity(size[0] * size[1]);
        for row in self.pixels.chunks_exact(w).step_by(step) {
            pixels.extend(
                row.iter()
                    .step_by(step)
                    .map(|&[b, g, r, _]| Color32::from_rgb(r, g, b)),
            );
        }
        Arc::new(ColorImage::new(size, pixels))
    }
}

pub struct Photo {
    pub path: PathBuf,
    pub image: Surface,
}

#[derive(Clone, Default)]
pub struct Plan {
    pub look: Look,
    pub photo: Option<Arc<Photo>>,
}

impl Plan {
    pub fn needs_room(&self) -> bool {
        self.look.background.fill != Fill::Original && self.look.background.mask == Mask::Room
    }
}

#[derive(Clone, Copy)]
struct Span {
    a: usize,
    b: usize,
    mix: u32,
}

struct Map {
    x: Vec<Span>,
    y: Vec<Span>,
}

struct Axis {
    count: usize,
    stride: usize,
    flip: bool,
    start: usize,
    end: usize,
}

impl Axis {
    fn new(count: usize, stride: usize, flip: bool, low: u8, high: u8) -> Self {
        Self {
            count,
            stride,
            flip,
            start: count * low as usize / 100,
            end: count - count * high as usize / 100,
        }
    }

    fn length(&self) -> f64 {
        (self.end - self.start) as f64
    }

    fn spans(&self, n: usize, visible: f64, pan: f32) -> Vec<Span> {
        let offset = self.start as f64 + (self.length() - visible) * f64::from(pan) / 100.;
        let index = |i| if self.flip { self.count - 1 - i } else { i } * self.stride;
        (0..n)
            .map(|i| {
                let sample = (offset + (i as f64 + 0.5) * visible / n as f64 - 0.5)
                    .clamp(self.start as f64, (self.end - 1) as f64);
                let a = sample as usize;
                Span {
                    a: index(a),
                    b: index((a + 1).min(self.end - 1)),
                    mix: (sample.fract() * 256.).round() as u32,
                }
            })
            .collect()
    }
}

struct View {
    x: Axis,
    y: Axis,
    visible: [f64; 2],
}

impl View {
    fn new([sw, sh]: [usize; 2], [w, h]: [usize; 2], f: &Framing) -> Self {
        let (horizontal, vertical) = match f.quarter_turns {
            1 => ((sh, sw, true), (sw, 1, false)),
            2 => ((sw, 1, true), (sh, sw, true)),
            3 => ((sh, sw, false), (sw, 1, true)),
            _ => ((sw, 1, false), (sh, sw, false)),
        };
        let x = Axis::new(
            horizontal.0,
            horizontal.1,
            horizontal.2 ^ f.mirror,
            f.left,
            f.right,
        );
        let y = Axis::new(vertical.0, vertical.1, vertical.2, f.top, f.bottom);
        let scale = (x.length() / w as f64).min(y.length() / h as f64) * 100. / f.zoom as f64;
        Self {
            x,
            y,
            visible: [w as f64 * scale, h as f64 * scale],
        }
    }
}

pub fn pan(look: &mut Look, source: [usize; 2], drag: [f32; 2]) {
    let f = &mut look.framing;
    let view = View::new(source, look.canvas.size(), f);
    for (i, (axis, pan)) in [(&view.x, &mut f.pan_x), (&view.y, &mut f.pan_y)]
        .into_iter()
        .enumerate()
    {
        let overflow = axis.length() - view.visible[i];
        if overflow > 0.001 {
            // Pan is a percentage of hidden pixels; drag is a fraction of visible pixels.
            let change = f64::from(drag[i]) * view.visible[i] * 100. / overflow;
            *pan = (*pan - change as f32).clamp(0., 100.);
        }
    }
}

impl Map {
    fn new(source: [usize; 2], [w, h]: [usize; 2], f: &Framing) -> Self {
        let view = View::new(source, [w, h], f);
        Self {
            x: view.x.spans(w, view.visible[0], f.pan_x),
            y: view.y.spans(h, view.visible[1], f.pan_y),
        }
    }

    #[inline]
    fn sample(&self, image: &Surface, x: usize, y: usize) -> Pixel {
        let (u, v) = (self.x[x], self.y[y]);
        let p = &image.pixels;
        let a = p[u.a + v.a];
        if u.mix == 0 && v.mix == 0 {
            return a;
        }
        let (b, c, d) = (p[u.b + v.a], p[u.a + v.b], p[u.b + v.b]);
        let mix = |a: u32, b: u32, t: u32| a * (256 - t) + b * t;
        std::array::from_fn(|i| {
            let ab = mix(a[i] as u32, b[i] as u32, u.mix);
            let cd = mix(c[i] as u32, d[i] as u32, u.mix);
            ((mix(ab, cd, v.mix) + 32768) >> 16) as u8
        })
    }
}

struct Grade {
    lut: [[u8; 256]; 3],
    saturation: i32,
}

impl Grade {
    fn new(c: Color) -> Self {
        let (shift, contrast, saturation) = match c.filter {
            Filter::Natural => ([0, 0, 0], 100, 100),
            Filter::Warm => ([-18, 4, 14], 98, 106),
            Filter::Cool => ([18, 5, -10], 103, 95),
            Filter::Vivid => ([0, 0, 0], 114, 132),
            Filter::Mono => ([0, 0, 0], 104, 0),
            Filter::Film => ([-3, 4, 11], 88, 72),
        };
        let warmth = c.warmth as i32;
        let lut = std::array::from_fn(|channel| {
            let bias = [-warmth, 0, warmth][channel] + c.light as i32 + shift[channel];
            std::array::from_fn(|v| {
                let luma = (v as i32 - 128) * c.contrast as i32 * contrast / 10_000;
                (luma + 128 + bias).clamp(0, 255) as u8
            })
        });
        Self {
            lut,
            saturation: c.saturation as i32 * saturation / 100,
        }
    }

    #[inline]
    fn apply(&self, input: Pixel) -> Pixel {
        let mut p = [
            self.lut[0][input[0] as usize],
            self.lut[1][input[1] as usize],
            self.lut[2][input[2] as usize],
            255,
        ];
        if self.saturation != 100 {
            let gray = (19 * p[0] as i32 + 183 * p[1] as i32 + 54 * p[2] as i32 + 128) >> 8;
            for v in &mut p[..3] {
                *v = (gray + (*v as i32 - gray) * self.saturation / 100).clamp(0, 255) as u8;
            }
        }
        p
    }
}

fn bgra([r, g, b]: [u8; 3]) -> Pixel {
    [b, g, r, 255]
}

fn blend(a: Pixel, b: Pixel, alpha: u32) -> Pixel {
    let mut out = [255; 4];
    for i in 0..3 {
        out[i] = ((u32::from(a[i]) * alpha + u32::from(b[i]) * (255 - alpha) + 127) / 255) as u8;
    }
    out
}

fn feather(amount: f32) -> u32 {
    let u = amount.clamp(0., 1.);
    (u * u * (3. - 2. * u) * 255. + 0.5) as u32
}

// Normalize away brightness and a neutral offset before comparing hues.
fn chroma([b, g, r, _]: Pixel) -> Option<[u8; 3]> {
    let lo = b.min(g).min(r);
    let range = b.max(g).max(r) - lo;
    (range >= 20).then(|| [b, g, r].map(|v| ((v - lo) as u32 * 255 / range as u32) as u8))
}

fn difference(a: [u8; 3], b: [u8; 3]) -> f32 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2])) as f32
}

fn matte(
    options: &Background,
    input: Pixel,
    room: Option<Pixel>,
    key: Option<[u8; 3]>,
    x: f32,
    y: f32,
) -> u32 {
    let softness = f32::from(options.softness);
    let delta = match options.mask {
        Mask::Oval => {
            let u = (x - options.center_x as f32) / options.radius_x as f32;
            let v = (y - options.center_y as f32) / options.radius_y as f32;
            return feather((1. - u * u - v * v) * 100. / softness);
        }
        Mask::Room => {
            let Some([b, g, r, _]) = room else {
                return 0;
            };
            difference([input[0], input[1], input[2]], [b, g, r])
        }
        Mask::Chroma => {
            let (Some(target), Some(sample)) = (key, chroma(input)) else {
                return 255;
            };
            difference(target, sample)
        }
    };
    feather((delta - f32::from(options.tolerance)) / softness)
}

fn despill(mut p: Pixel, key: Pixel) -> Pixel {
    let k = if key[0] > key[1] && key[0] > key[2] {
        0
    } else if key[1] > key[2] {
        1
    } else {
        2
    };
    p[k] = p[k].min(p[(k + 1) % 3].max(p[(k + 2) % 3]));
    p
}

// A reduced, filtered second copy of the actual camera image is sampled
// behind the matte. This avoids a full-size convolution on each frame.
fn blurred(source: &Surface, f: &Framing, size: [usize; 2], radius: u8, grade: &Grade) -> Surface {
    let small = size.map(|s| s.div_ceil(6));
    let [w, h] = small;
    let map = Map::new(source.size, small, f);
    let down = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
        image::Rgba(grade.apply(map.sample(source, x as usize, y as usize)))
    });
    let blur = image::imageops::fast_blur(&down, f32::from(radius));
    Surface {
        size: small,
        pixels: blur.as_raw().as_chunks::<4>().0.to_vec(),
    }
}

pub struct Renderer(ThreadPool);

impl Renderer {
    pub fn new() -> Result<Self> {
        let cores = std::thread::available_parallelism().map_or(2, usize::from);
        let pool = ThreadPoolBuilder::new()
            .num_threads(cores.saturating_sub(1).clamp(1, 4))
            .thread_name(|n| format!("Webcam filter {n}"))
            .build()?;
        Ok(Self(pool))
    }

    pub fn render(&self, source: &Surface, plan: &Plan, room: Option<&Surface>) -> Surface {
        self.render_to(source, plan, room, plan.look.canvas.size())
    }

    fn render_to(
        &self,
        source: &Surface,
        plan: &Plan,
        room: Option<&Surface>,
        size: [usize; 2],
    ) -> Surface {
        let [w, h] = size;
        let opts = &plan.look.background;
        let frame = &plan.look.framing;
        let map = Map::new(source.size, size, frame);
        let grade = Grade::new(plan.look.color);
        let key = chroma(bgra(opts.key));
        let room = room.filter(|image| image.size == source.size && opts.mask == Mask::Room);
        let blur =
            (opts.fill == Fill::Blur).then(|| blurred(source, frame, size, opts.blur, &grade));
        let image = match opts.fill {
            Fill::Photo => plan.photo.as_ref().map(|photo| &photo.image),
            Fill::Blur => blur.as_ref(),
            _ => None,
        }
        .map(|image| (image, Map::new(image.size, size, &Framing::default())));
        let mut out = Surface::blank(size);
        self.0.install(|| {
            out.pixels
                .par_chunks_mut(w)
                .enumerate()
                .for_each(|(y, row)| {
                    let y_pct = (y as f32 + 0.5) * 100. / h as f32;
                    let base = if opts.fill == Fill::Gradient {
                        blend(
                            bgra(opts.bottom),
                            bgra(opts.top),
                            (y * 255 / h.saturating_sub(1).max(1)) as u32,
                        )
                    } else {
                        bgra(opts.top)
                    };
                    for (x, dest) in row.iter_mut().enumerate() {
                        let raw = map.sample(source, x, y);
                        if opts.fill == Fill::Original {
                            *dest = grade.apply(raw);
                            continue;
                        }
                        let x_pct = (x as f32 + 0.5) * 100. / w as f32;
                        let reference = room.map(|r| map.sample(r, x, y));
                        let alpha = matte(opts, raw, reference, key, x_pct, y_pct);
                        if alpha == 255 {
                            *dest = grade.apply(raw);
                            continue;
                        }
                        let back = if let Some((surface, map)) = &image {
                            let p = map.sample(surface, x, y);
                            if p[3] == 255 {
                                p
                            } else {
                                blend(p, base, p[3].into())
                            }
                        } else {
                            base
                        };
                        if alpha == 0 {
                            *dest = back;
                        } else {
                            let front = if opts.mask == Mask::Chroma && opts.despill {
                                despill(raw, bgra(opts.key))
                            } else {
                                raw
                            };
                            *dest = blend(grade.apply(front), back, alpha);
                        }
                    }
                });
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_drag_tracks_the_pointer_even_at_high_zoom_and_ignores_uncropped_axes() {
        let mut look = Look::default();
        let source = [64, 36];
        pan(&mut look, source, [0.3, -0.1]);
        assert_eq!(look.framing, Framing::default());
        look.framing.zoom = 400;
        look.framing.mirror = true;
        let from = Map::new(source, [16, 9], &look.framing);
        pan(&mut look, source, [0.25, 0.]);
        let to = Map::new(source, [16, 9], &look.framing);
        let grid = Surface {
            size: source,
            pixels: (0..64 * 36)
                .map(|i| [(i % 64) as u8, (i / 64) as u8, 0, 255])
                .collect(),
        };
        assert_eq!(from.sample(&grid, 3, 4), to.sample(&grid, 7, 4));
    }

    #[test]
    fn rotation_mirror_crop_and_zoom_transform_actual_pixels() -> Result<()> {
        let engine = Renderer::new()?;
        let source = Surface {
            size: [4, 2],
            pixels: (1..=8).map(|n| [n, 0, 0, 0]).collect(),
        };
        let samples = |frame: Surface| frame.pixels.iter().map(|p| p[0]).collect::<Vec<_>>();
        let mut plan = Plan::default();
        plan.look.framing.quarter_turns = 1;
        assert_eq!(
            samples(engine.render_to(&source, &plan, None, [2, 4])),
            vec![5, 1, 6, 2, 7, 3, 8, 4]
        );
        plan.look.framing.mirror = true;
        plan.look.framing.top = 25;
        plan.look.framing.bottom = 25;
        assert_eq!(
            samples(engine.render_to(&source, &plan, None, [2, 2])),
            vec![2, 6, 3, 7]
        );
        plan.look.framing = Framing {
            zoom: 200,
            pan_x: 100.,
            pan_y: 0.,
            ..Default::default()
        };
        assert_eq!(
            samples(engine.render_to(&source, &plan, None, [2, 1])),
            vec![3, 4]
        );
        Ok(())
    }

    #[test]
    fn key_replaces_green_preserves_subject_and_composites_transparent_photo() -> Result<()> {
        let source = Surface {
            size: [2, 1],
            pixels: vec![[16, 173, 21, 255], [0, 0, 255, 255]],
        };
        let mut plan = Plan::default();
        plan.look.background.mask = Mask::Chroma;
        plan.look.background.fill = Fill::Photo;
        plan.look.background.top = [0; 3];
        plan.photo = Some(Arc::new(Photo {
            path: "test.png".into(),
            image: Surface {
                size: [2, 1],
                pixels: vec![[240, 0, 0, 128]; 2],
            },
        }));
        let result = Renderer::new()?.render_to(&source, &plan, None, source.size);
        assert_eq!(result.pixels, [[120, 0, 0, 255], [0, 0, 255, 255]]);
        Ok(())
    }

    #[test]
    fn room_subtraction_uses_same_transform_as_live_image_and_missing_plate_is_not_raw()
    -> Result<()> {
        let engine = Renderer::new()?;
        let room = Surface {
            size: [2, 1],
            pixels: vec![[90; 4]; 2],
        };
        let live = Surface {
            size: [2, 1],
            pixels: vec![[90; 4], [12, 17, 250, 255]],
        };
        let mut plan = Plan::default();
        plan.look.framing.mirror = true;
        plan.look.background.fill = Fill::Solid;
        plan.look.background.mask = Mask::Room;
        plan.look.background.top = [10, 20, 30];
        let back = [30, 20, 10, 255];
        assert_eq!(
            engine.render_to(&live, &plan, None, [2, 1]).pixels,
            [back, back]
        );
        let result = engine.render_to(&live, &plan, Some(&room), [2, 1]);
        assert_eq!(result.pixels, [live.pixels[1], back]);
        Ok(())
    }

    #[test]
    fn oval_blur_filters_edges_but_keeps_the_subject_and_monochrome_is_neutral() -> Result<()> {
        let mut plan = Plan::default();
        plan.look.color.filter = Filter::Mono;
        plan.look.background.fill = Fill::Blur;
        plan.look.background.blur = 4;
        let source = Surface {
            size: [120, 120],
            pixels: (0..120 * 120)
                .map(|i| {
                    if i / 6 % 2 == 0 {
                        [0, 255, 0, 255]
                    } else {
                        [0; 4]
                    }
                })
                .collect(),
        };
        let out = Renderer::new()?.render_to(&source, &plan, None, source.size);
        let center = out.pixels[60 * 120 + 60];
        assert_eq!(center[0], center[1]);
        assert_eq!(center[1], center[2]);
        assert!(out.pixels[60 * 120][0] < center[0]);
        assert!(out.pixels[60 * 120 + 6][0] > 0);
        Ok(())
    }
}
