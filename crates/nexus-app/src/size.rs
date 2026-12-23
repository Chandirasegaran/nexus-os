//! The last window size, kept between runs.

use iced::Size;
use std::path::PathBuf;

fn path(slug: &str) -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join(format!("{slug}-window.json")))
}

fn sane(v: &serde_json::Value, min: Size) -> Option<Size> {
    let w = v.get("width")?.as_f64()? as f32;
    let h = v.get("height")?.as_f64()? as f32;
    let fits = |v: f32, min: f32| v.is_finite() && v >= min && v <= 10_000.0;
    (fits(w, min.width) && fits(h, min.height)).then_some(Size::new(w, h))
}

pub fn load(slug: &str, min: Size) -> Option<Size> {
    let text = std::fs::read_to_string(path(slug)?).ok()?;
    sane(&serde_json::from_str(&text).ok()?, min)
}

pub fn save(slug: &str, size: Size) {
    if let Some(path) = path(slug) {
        let v = serde_json::json!({ "width": size.width, "height": size.height });
        let _ = nexus_config::write_atomic(&path, v.to_string().as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonsense_is_ignored() {
        let min = Size::new(300.0, 400.0);
        let v = |t: &str| sane(&serde_json::from_str(t).unwrap(), min);
        assert_eq!(
            v(r#"{"width":500,"height":600}"#),
            Some(Size::new(500.0, 600.0))
        );
        assert_eq!(v(r#"{"width":5,"height":600}"#), None);
        assert_eq!(v(r#"{"width":1e99,"height":600}"#), None);
        assert_eq!(v(r#"{}"#), None);
    }
}
