//! Image previews for changed image files: shown side by side (before / after).

use std::sync::Arc;

use gpui::{AnyElement, Image, ImageFormat, IntoElement, ObjectFit, ParentElement, Styled, StyledImage, div, img, prelude::*, px};

use crate::theme;

/// Images larger than this are not decoded.
const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// Image format from the file extension, if it is one gpui can show.
pub fn format_for(path: &str) -> Option<ImageFormat> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "svg" => ImageFormat::Svg,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        _ => return None,
    })
}

/// One side of a preview: a title, and either the image or why there is none.
#[derive(Clone)]
pub struct Side {
    pub title: &'static str,
    pub image: Result<Arc<Image>, String>,
    pub size: usize,
    /// Pixel width × height, when it can be read from the file header.
    pub dims: Option<(u32, u32)>,
}

/// Width × height from the image header (SVG: width/height or viewBox).
pub fn dimensions(format: ImageFormat, bytes: &[u8]) -> Option<(u32, u32)> {
    if format == ImageFormat::Svg {
        return svg_dimensions(&String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]));
    }
    imagesize::blob_size(bytes).ok().map(|s| (s.width as u32, s.height as u32))
}

fn svg_dimensions(head: &str) -> Option<(u32, u32)> {
    let tag = &head[head.find("<svg")?..];
    let tag = &tag[..tag.find('>')?];
    let attr = |name: &str| -> Option<String> {
        let i = tag.find(&format!(" {name}="))? + name.len() + 2;
        let q = tag[i..].chars().next()?;
        let rest = &tag[i + 1..];
        Some(rest[..rest.find(q)?].to_string())
    };
    let num = |v: String| v.trim().trim_end_matches("px").parse::<f32>().ok().map(|f| f.round() as u32);
    if let (Some(w), Some(h)) = (attr("width").and_then(num), attr("height").and_then(num)) {
        return Some((w, h));
    }
    let vb: Vec<f32> = attr("viewBox")?.split([' ', ',']).filter_map(|p| p.parse().ok()).collect();
    (vb.len() == 4).then(|| (vb[2].round() as u32, vb[3].round() as u32))
}

pub fn side(title: &'static str, format: ImageFormat, bytes: Result<Vec<u8>, String>) -> Side {
    match bytes {
        Ok(b) if b.len() > MAX_IMAGE_BYTES => {
            Side { title, dims: dimensions(format, &b), image: Err("이미지가 너무 커서 표시하지 않습니다".into()), size: b.len() }
        }
        Ok(b) => {
            let size = b.len();
            let dims = dimensions(format, &b);
            Side { title, image: Ok(Arc::new(Image::from_bytes(format, b))), size, dims }
        }
        Err(e) => Side { title, image: Err(e), size: 0, dims: None },
    }
}

pub fn missing(title: &'static str, why: &str) -> Side {
    Side { title, image: Err(why.to_string()), size: 0, dims: None }
}

fn human(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// Side-by-side preview on a checkerboard-like neutral background.
pub fn preview(sides: &[Side]) -> AnyElement {
    let mut row = div().flex().flex_1().min_h_0().gap_3().p_3();
    for s in sides {
        let body: AnyElement = match &s.image {
            Ok(image) => img(image.clone()).max_w_full().max_h_full().object_fit(ObjectFit::ScaleDown).into_any_element(),
            Err(why) => div().text_sm().text_color(theme::text_muted()).child(why.clone()).into_any_element(),
        };
        row = row.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(s.title)
                        .when_some(s.dims, |d, (w, h)| d.child(format!("{w} × {h}")))
                        .when(s.size > 0, |d| d.child(human(s.size))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h(px(120.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .border_1()
                        .border_color(theme::border())
                        .bg(gpui::rgb(0xf4f4f6))
                        .p_2()
                        .overflow_hidden()
                        .child(body),
                ),
        );
    }
    row.into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn svg_size() {
        let d = |s: &str| super::svg_dimensions(s);
        assert_eq!(d(r#"<svg xmlns="x" width="24" height="16px">"#), Some((24, 16)));
        assert_eq!(d(r#"<?xml?><svg viewBox="0 0 120 80" xmlns="x">"#), Some((120, 80)));
        assert_eq!(d("<svg>"), None);
    }

    #[test]
    fn png_size() {
        // 1×1 transparent PNG.
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 3, 0, 0, 0, 2,
            8, 6, 0, 0, 0,
        ];
        assert_eq!(super::dimensions(gpui::ImageFormat::Png, png), Some((3, 2)));
    }

    #[test]
    fn formats() {
        assert!(super::format_for("a/b/Logo.PNG").is_some());
        assert!(super::format_for("x.svg").is_some());
        assert!(super::format_for("main.rs").is_none());
        assert!(super::format_for("README").is_none());
    }
}
