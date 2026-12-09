//! The user's own watermark, read from `data/brand.json`.
//!
//! The reference's creator mark is never copied. The deconstructor tags it as branding, the compiler drops
//! it, and this layer puts the user's mark in its place. The renderer draws it last, after every effect.
//!
//! ```json
//! {
//!   "text": "@yourname",
//!   "image": "assets/brand/logo.png",
//!   "anchor": "bottom_right",
//!   "size_frac": 0.03,
//!   "opacity": 0.8,
//!   "margin_frac": 0.04,
//!   "color": "#ffffff"
//! }
//! ```
//! Every key is optional. `image` wins over `text` when both are set. With no `anchor` the mark goes where the
//! reference had its own.

use super::ir::FxBrand;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const ANCHORS: [&str; 9] = [
    "top_left", "top_center", "top_right", "center_left", "center", "center_right", "bottom_left", "bottom_center", "bottom_right",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BrandFile {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub anchor: Option<String>,
    #[serde(default)]
    pub size_frac: Option<f64>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub margin_frac: Option<f64>,
    #[serde(default)]
    pub color: Option<String>,
}

impl BrandFile {
    /// A mark made from a handle typed in the chat.
    pub fn from_handle(handle: &str) -> Self {
        let h = handle.trim();
        let text = if h.starts_with('@') { h.to_string() } else { format!("@{h}") };
        BrandFile { text: Some(text), ..Default::default() }
    }

    /// Reads `path`. Relative image paths resolve against `root`.
    pub fn load(path: &Path, root: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let mut b: BrandFile = serde_json::from_str(&raw).map_err(|e| format!("{} does not parse: {e}", path.display()))?;
        if let Some(img) = &b.image {
            let p = PathBuf::from(img);
            if p.is_relative() {
                b.image = Some(root.join(p).to_string_lossy().to_string());
            }
        }
        b.check()?;
        Ok(b)
    }

    /// Rejects a file that would draw nothing or draw outside the frame.
    pub fn check(&self) -> Result<(), String> {
        let has_text = self.text.as_deref().is_some_and(|t| !t.trim().is_empty());
        let has_image = self.image.as_deref().is_some_and(|t| !t.trim().is_empty());
        if !has_text && !has_image {
            return Err("brand.json needs a text or an image".into());
        }
        if let Some(img) = &self.image {
            if !has_text && !Path::new(img).is_file() {
                return Err(format!("brand image {img} does not exist"));
            }
        }
        if let Some(a) = &self.anchor {
            if !ANCHORS.contains(&a.as_str()) {
                return Err(format!("anchor {a:?} is not one of {}", ANCHORS.join(", ")));
            }
        }
        for (name, v, lo, hi) in [("size_frac", self.size_frac, 0.01, 0.3), ("opacity", self.opacity, 0.05, 1.0), ("margin_frac", self.margin_frac, 0.0, 0.2)] {
            if let Some(v) = v {
                if !(v.is_finite() && v >= lo && v <= hi) {
                    return Err(format!("{name} = {v} is outside {lo}..{hi}"));
                }
            }
        }
        if let Some(c) = &self.color {
            let ok = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit());
            if !ok {
                return Err(format!("color {c:?} is not #rrggbb"));
            }
        }
        Ok(())
    }

    /// The words the mark shows, for the check against the reference creator's handles.
    pub fn visible_text(&self) -> Option<&str> {
        self.text.as_deref().map(str::trim).filter(|t| !t.is_empty())
    }

    /// The layer the renderer draws. `reference_anchor` is where the reference put its own mark.
    pub fn layer(&self, reference_anchor: Option<&str>) -> FxBrand {
        let use_image = self.image.as_deref().is_some_and(|i| Path::new(i).is_file());
        FxBrand {
            kind: if use_image { "image".into() } else { "text".into() },
            text: if use_image { None } else { self.visible_text().map(String::from) },
            image: if use_image { self.image.clone() } else { None },
            anchor: self.anchor.clone().or_else(|| reference_anchor.filter(|a| ANCHORS.contains(a)).map(String::from)).unwrap_or_else(|| "bottom_right".into()),
            size_frac: self.size_frac.unwrap_or(0.03),
            opacity: self.opacity.unwrap_or(0.8),
            margin_frac: self.margin_frac.unwrap_or(0.04),
            color: self.color.clone().unwrap_or_else(|| "#ffffff".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cutcraft-brand-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_handle_gets_an_at_sign() {
        assert_eq!(BrandFile::from_handle("maya.cuts").text.as_deref(), Some("@maya.cuts"));
        assert_eq!(BrandFile::from_handle(" @maya.cuts ").text.as_deref(), Some("@maya.cuts"));
    }

    #[test]
    fn the_mark_goes_where_the_reference_had_its_own_unless_the_file_says_otherwise() {
        let b = BrandFile::from_handle("maya");
        assert_eq!(b.layer(Some("top_left")).anchor, "top_left");
        assert_eq!(b.layer(None).anchor, "bottom_right");
        let fixed = BrandFile { anchor: Some("bottom_center".into()), ..BrandFile::from_handle("maya") };
        assert_eq!(fixed.layer(Some("top_left")).anchor, "bottom_center");
        // an anchor word the renderer does not know is ignored
        assert_eq!(b.layer(Some("somewhere")).anchor, "bottom_right");
    }

    #[test]
    fn a_file_is_read_and_a_relative_image_resolves_against_the_root() {
        let d = tmp("load");
        std::fs::write(d.join("logo.png"), b"x").unwrap();
        std::fs::write(d.join("brand.json"), r##"{"image": "logo.png", "text": "@maya", "opacity": 0.5, "anchor": "top_right"}"##).unwrap();
        let b = BrandFile::load(&d.join("brand.json"), &d).unwrap();
        assert_eq!(b.image.as_deref(), Some(d.join("logo.png").to_string_lossy().as_ref()));
        let l = b.layer(None);
        assert_eq!(l.kind, "image");
        assert!(l.text.is_none());
        assert_eq!(l.opacity, 0.5);
    }

    #[test]
    fn a_missing_image_falls_back_to_the_text() {
        let b = BrandFile { text: Some("@maya".into()), image: Some("/no/such/logo.png".into()), ..Default::default() };
        let l = b.layer(None);
        assert_eq!(l.kind, "text");
        assert_eq!(l.text.as_deref(), Some("@maya"));
    }

    #[test]
    fn bad_files_are_refused_with_a_reason() {
        assert!(BrandFile::default().check().unwrap_err().contains("text or an image"));
        let far = BrandFile { text: Some("@a".into()), size_frac: Some(0.9), ..Default::default() };
        assert!(far.check().unwrap_err().contains("size_frac"));
        let anchor = BrandFile { text: Some("@a".into()), anchor: Some("nowhere".into()), ..Default::default() };
        assert!(anchor.check().unwrap_err().contains("anchor"));
        let color = BrandFile { text: Some("@a".into()), color: Some("white".into()), ..Default::default() };
        assert!(color.check().unwrap_err().contains("#rrggbb"));
        let only_missing_image = BrandFile { image: Some("/no/such.png".into()), ..Default::default() };
        assert!(only_missing_image.check().unwrap_err().contains("does not exist"));
    }
}
