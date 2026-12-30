use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    #[default]
    Wide,
    Classic,
    Square,
    Tall,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    Small,
    #[default]
    Hd,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Canvas {
    pub aspect: Aspect,
    pub resolution: Resolution,
}

impl Canvas {
    pub fn size(self) -> [usize; 2] {
        let short = match self.resolution {
            Resolution::Small => 360,
            Resolution::Hd => 720,
            Resolution::Full => 1080,
        };
        let long = short * 16 / 9;
        match self.aspect {
            Aspect::Wide => [long, short],
            Aspect::Classic => [short * 4 / 3, short],
            Aspect::Square => [short, short],
            Aspect::Tall => [short, long],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Framing {
    pub mirror: bool,
    pub quarter_turns: u8,
    pub zoom: u16,
    pub pan_x: f32,
    pub pan_y: f32,
    pub left: u8,
    pub right: u8,
    pub top: u8,
    pub bottom: u8,
}

impl Default for Framing {
    fn default() -> Self {
        Self {
            mirror: false,
            quarter_turns: 0,
            zoom: 100,
            pan_x: 50.,
            pan_y: 50.,
            left: 0,
            right: 0,
            top: 0,
            bottom: 0,
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Filter {
    #[default]
    Natural,
    Warm,
    Cool,
    Vivid,
    Mono,
    Film,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Color {
    pub filter: Filter,
    pub light: i16,
    pub contrast: u16,
    pub saturation: u16,
    pub warmth: i16,
}

impl Default for Color {
    fn default() -> Self {
        Self {
            filter: Filter::Natural,
            light: 0,
            contrast: 100,
            saturation: 100,
            warmth: 0,
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fill {
    #[default]
    Original,
    Blur,
    Solid,
    Gradient,
    Photo,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mask {
    #[default]
    Oval,
    Chroma,
    Room,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Background {
    pub fill: Fill,
    pub mask: Mask,
    pub blur: u8,
    pub top: [u8; 3],
    pub bottom: [u8; 3],
    pub file: Option<PathBuf>,
    pub radius_x: u8,
    pub radius_y: u8,
    pub center_x: u8,
    pub center_y: u8,
    pub key: [u8; 3],
    pub tolerance: u8,
    pub softness: u8,
    pub despill: bool,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            fill: Fill::Original,
            mask: Mask::Oval,
            blur: 6,
            top: [54, 54, 92],
            bottom: [19, 25, 53],
            file: None,
            radius_x: 30,
            radius_y: 64,
            center_x: 50,
            center_y: 55,
            key: [0, 255, 0],
            tolerance: 34,
            softness: 22,
            despill: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub canvas: Canvas,
    pub framing: Framing,
    pub color: Color,
    pub background: Background,
}

impl Look {
    pub fn validate(&self) -> Result<()> {
        let f = &self.framing;
        ensure!(
            (100..=400).contains(&f.zoom)
                && (0.0..=100.).contains(&f.pan_x)
                && (0.0..=100.).contains(&f.pan_y)
                && [f.left, f.right, f.top, f.bottom]
                    .into_iter()
                    .all(|n| n <= 45)
                && f.quarter_turns <= 3,
            "The saved crop is outside the camera frame."
        );
        let c = self.color;
        ensure!(
            (-60..=60).contains(&c.light)
                && (40..=180).contains(&c.contrast)
                && c.saturation <= 200
                && (-50..=50).contains(&c.warmth),
            "Invalid saved color adjustment."
        );
        let b = &self.background;
        ensure!(
            (1..=14).contains(&b.blur)
                && (8..=90).contains(&b.radius_x)
                && (8..=90).contains(&b.radius_y)
                && b.center_x <= 100
                && b.center_y <= 100
                && (1..=75).contains(&b.softness)
                && (1..=150).contains(&b.tolerance),
            "Invalid saved background."
        );
        ensure!(
            b.fill != Fill::Photo || b.file.as_ref().is_some_and(|p| p.is_absolute()),
            "Select a background picture first."
        );
        Ok(())
    }

    pub fn builtins() -> [(&'static str, Self); 4] {
        let mut meeting = Self::default();
        meeting.background.fill = Fill::Blur;
        meeting.color.light = 7;
        meeting.color.warmth = 4;
        let mut portrait = Self::default();
        portrait.canvas.aspect = Aspect::Tall;
        portrait.color.filter = Filter::Warm;
        portrait.framing.zoom = 115;
        let mut noir = Self::default();
        noir.canvas.aspect = Aspect::Square;
        noir.color.filter = Filter::Mono;
        noir.color.contrast = 116;
        noir.background.fill = Fill::Solid;
        noir.background.top = [25; 3];
        noir.background.radius_x = 52;
        let mut studio = Self::default();
        studio.background.fill = Fill::Gradient;
        studio.background.mask = Mask::Chroma;
        studio.color.filter = Filter::Vivid;
        [
            ("Meeting · soft edges", meeting),
            ("Portrait · warm", portrait),
            ("Noir · square", noir),
            ("Green screen · indigo", studio),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub look: Look,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub presets: Vec<Preset>,
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 40 && !name.chars().any(char::is_control)
}

impl Book {
    pub fn open(path: &Path) -> Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        ensure!(
            fs::metadata(path)?.len() <= 1024 * 1024,
            "Scene library is too large."
        );
        let book: Self =
            serde_json::from_slice(&fs::read(path)?).context("Cannot read the scene library")?;
        ensure!(book.presets.len() <= 24, "Invalid scene count.");
        for (index, preset) in book.presets.iter().enumerate() {
            ensure!(
                valid_name(&preset.name) && book.find(&preset.name) == Some(index),
                "Invalid scene name."
            );
            preset.look.validate()?;
        }
        Ok(book)
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        let query = name.trim().to_lowercase();
        self.presets
            .iter()
            .position(|preset| preset.name.to_lowercase() == query)
    }

    pub fn save(&mut self, path: &Path, name: &str, look: &Look, replace: bool) -> Result<()> {
        let name = name.trim();
        ensure!(
            valid_name(name),
            "Enter a scene name of up to 40 characters."
        );
        look.validate()?;
        let mut next = self.clone();
        let mut look = look.clone();
        if look.background.fill != Fill::Photo {
            look.background.file = None;
        }
        let preset = Preset {
            name: name.to_owned(),
            look,
        };
        if let Some(index) = next.find(name) {
            ensure!(replace, "That name is already in use.");
            next.presets[index] = preset;
        } else {
            ensure!(
                next.presets.len() < 24,
                "Remove a scene before adding another (24 maximum)."
            );
            next.presets.push(preset);
        }
        self.commit(path, next)
    }

    pub fn remove(&mut self, path: &Path, index: usize) -> Result<()> {
        let mut next = self.clone();
        ensure!(index < next.presets.len(), "Scene no longer exists.");
        next.presets.remove(index);
        self.commit(path, next)
    }

    fn commit(&mut self, path: &Path, next: Self) -> Result<()> {
        pulse_ui::save(path, serde_json::to_vec_pretty(&next)?)
            .context("Could not save the scene library")?;
        *self = next;
        Ok(())
    }
}

#[test]
fn presets_round_trip_require_explicit_replacement_and_validate_crops() -> Result<()> {
    let path = tempfile::NamedTempFile::new_in(".")?.into_temp_path();
    let mut book = Book::default();
    let mut look = Look::builtins()[1].1.clone();
    look.framing.left = 20;
    look.framing.pan_y = 25.;
    book.save(&path, "  Desk  ", &look, false)?;
    assert_eq!(book, Book::open(&path)?);
    assert!(book.save(&path, "desk", &Look::default(), false).is_err());
    assert_eq!(Book::open(&path)?.presets[0].look, look);
    look.framing.zoom = 0;
    assert!(book.save(&path, "Desk", &look, true).is_err());
    assert_eq!(book, Book::open(&path)?);
    book.save(&path, "Desk", &Look::default(), true)?;
    assert_eq!(Book::open(&path)?.presets[0].look, Look::default());
    book.remove(&path, 0)?;
    assert!(Book::open(&path)?.presets.is_empty());
    Ok(())
}
