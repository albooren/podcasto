//! `duzen.json`: the studio layout the app wrote at take start (who sits at which input,
//! which camera films whom, each camera's delay).

use std::fs;
use std::path::Path;

use serde::Deserialize;

pub const LAYOUT_FILE: &str = "duzen.json";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub people: Vec<LayoutPerson>,
    #[serde(default)]
    pub cameras: Vec<LayoutCamera>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayoutPerson {
    /// 1-based track (input channel) of the host's session.
    pub track: usize,
    pub name: String,
    #[serde(default)]
    pub camera: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayoutCamera {
    pub index: u32,
    #[serde(default)]
    pub name: String,
    /// `close` or `wide`.
    pub role: String,
    #[serde(default)]
    pub person: Option<String>,
    /// How late the camera's frames are (HDMI latency), subtracted by the merge.
    #[serde(default)]
    pub offset_ms: f64,
}

impl Layout {
    /// The layout in `dir`, if the take has one and it parses.
    pub fn read(dir: &Path) -> Option<Layout> {
        serde_json::from_slice(&fs::read(dir.join(LAYOUT_FILE)).ok()?).ok()
    }

    pub fn camera(&self, index: u32) -> Option<&LayoutCamera> {
        self.cameras.iter().find(|c| c.index == index)
    }

    /// Lane label and delay (s) of a camera: "Deniz · yakın" or "Genel plan".
    pub fn label(&self, index: u32) -> Option<(String, f64)> {
        let c = self.camera(index)?;
        let label = if c.role == "wide" {
            "Genel plan".to_string()
        } else {
            let who = c.person.clone().unwrap_or_else(|| c.name.clone());
            format!("{who} · yakın")
        };
        let delay = if c.offset_ms.is_finite() {
            c.offset_ms.clamp(-5000.0, 5000.0) / 1000.0
        } else {
            0.0
        };
        Some((label, delay))
    }

    /// The wide camera, if the layout has one.
    pub fn wide(&self) -> Option<u32> {
        self.cameras
            .iter()
            .find(|c| c.role == "wide")
            .map(|c| c.index)
    }
}
