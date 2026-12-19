//! Logos and colored maker marks, drawn at device size. GPUI scales an image on the GPU without mipmaps, so a 512px
//! logo shrunk to 22px came out jagged. Here GPUI still fetches and decodes it; we shrink it once, with a Lanczos
//! filter, to the pixels it covers on this screen, and keep that.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::*;
use image::imageops::{FilterType, resize};
use smallvec::SmallVec;

/// The shrunk logos, by the original's id and the size in device pixels.
type Shrunk = Mutex<HashMap<(ImageId, u32), Arc<RenderImage>>>;

fn cache() -> &'static Shrunk {
    static CACHE: OnceLock<Shrunk> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The logo at `url`, `size` logical pixels square (contained), sharp at the window's scale.
pub fn logo(url: impl Into<SharedString>, size: f32) -> Img {
    let uri = SharedUri::from(url.into().to_string());
    img(ImageSource::Custom(Arc::new(move |window, cx| {
        let original = match window.use_asset::<ImgResourceLoader>(&Resource::Uri(uri.clone()), cx)? {
            Ok(original) => original,
            Err(error) => return Some(Err(error)),
        };
        let target = device_side(size, window.scale_factor()) as u32;
        let key = (original.id, target);
        let mut cache = cache().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(shrunk) = cache.get(&key) {
            return Some(Ok(shrunk.clone()));
        }
        let shrunk = shrink(&original, target).unwrap_or(original);
        cache.insert(key, shrunk.clone());
        Some(Ok(shrunk))
    })))
    .size(px(size))
    .flex_none()
    .object_fit(ObjectFit::Contain)
}

/// The image's first frame, its longer side `target` pixels; None when it is already that small.
fn shrink(image: &RenderImage, target: u32) -> Option<Arc<RenderImage>> {
    let dimensions = image.size(0);
    let (width, height) = (dimensions.width.0 as u32, dimensions.height.0 as u32);
    let longer = width.max(height);
    if longer <= target || width == 0 || height == 0 {
        return None;
    }
    let scaled = |side: u32| ((side as f32 * target as f32 / longer as f32).round() as u32).max(1);
    // BGRA: the filter treats each channel alike, so the order needs no swap.
    let buffer = image::RgbaImage::from_raw(width, height, image.as_bytes(0)?.to_vec())?;
    let small = resize(&buffer, scaled(width), scaled(height), FilterType::Lanczos3);
    Some(Arc::new(RenderImage::new(SmallVec::from_elem(
        image::Frame::new(small),
        1,
    ))))
}

fn device_side(size: f32, scale: f32) -> i32 {
    (size * scale).round().max(1.) as i32
}

/// Rasterizes embedded artwork inside a square of device pixels.
pub fn colored_mark(path: &'static str, size: f32, inset: bool) -> Img {
    type MarkImages = HashMap<(&'static str, i32, bool), Result<Arc<RenderImage>, ImageCacheError>>;
    static CACHE: OnceLock<Mutex<MarkImages>> = OnceLock::new();

    img(ImageSource::Custom(Arc::new(move |window, cx| {
        let side = device_side(size, window.scale_factor());
        let mut cache = CACHE
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let image = cache
            .entry((path, side, inset))
            .or_insert_with(|| rasterize_mark(&cx.svg_renderer(), path, side, inset));
        Some(image.clone())
    })))
    .size(px(size))
    .flex_none()
    .object_fit(ObjectFit::Contain)
}

fn rasterize_mark(
    renderer: &SvgRenderer,
    path: &str,
    side: i32,
    inset: bool,
) -> Result<Arc<RenderImage>, ImageCacheError> {
    let bytes = crate::assets::Assets
        .load(path)?
        .ok_or_else(|| ImageCacheError::Asset(path.into()))?;
    let svg = renderer.parse_svg(&bytes)?;
    // SpaceXAI ink reaches the side pixels at device size. The inset gives it a clear border.
    let border = i32::from(inset && side > 2);
    let inner = DevicePixels(side - 2 * border);
    let image = renderer.render_parsed(&svg, SvgSize::Contain(Size::new(inner, inner)))?;
    if border == 0 {
        return Ok(image);
    }

    let mut buffer = image::RgbaImage::new(side as u32, side as u32);
    let stride = side as usize * 4;
    let inner_stride = (side as usize - 2) * 4;
    let bytes = image.as_bytes(0).expect("the SVG renderer returns one frame");
    for (row, pixels) in buffer
        .chunks_exact_mut(stride)
        .skip(1)
        .zip(bytes.chunks_exact(inner_stride))
    {
        row[4..stride - 4].copy_from_slice(pixels);
    }
    Ok(Arc::new(RenderImage::new(SmallVec::from_elem(
        image::Frame::new(buffer),
        1,
    ))))
}

#[cfg(all(test, not(nexus_marks_held)))]
mod tests {
    use std::sync::Arc;

    use gpui_kit::{AssetSource, DevicePixels, Size, SvgRenderer, SvgSize};

    use super::{device_side, rasterize_mark};
    use crate::assets::{self, Mark};

    #[test]
    fn spacexai_mark_keeps_the_full_symbol_at_device_size() {
        let renderer = SvgRenderer::new(Arc::new(assets::Assets));
        for (dark, expected_path, white) in [
            (false, "marks/spacexai-on-light.svg", false),
            (true, "marks/spacexai-on-dark.svg", true),
        ] {
            let Some(Mark::Colored { path, inset }) = assets::mark("xai", dark) else {
                panic!("xAI needs a colored mark");
            };
            assert_eq!(path, expected_path);
            let bytes = assets::Assets.load(path).unwrap().unwrap();
            let svg = renderer.parse_svg(&bytes).unwrap();
            for logical in [12., 13., 14., 16.] {
                for scale in [1., 1.25, 1.5, 2.] {
                    let context = format!("{path} at {logical}px × {scale}");
                    let side = device_side(logical, scale);
                    let image = rasterize_mark(&renderer, path, side, inset).unwrap();
                    assert_eq!(
                        image.size(0),
                        Size::new(DevicePixels(side), DevicePixels(side)),
                        "{context}"
                    );
                    let pixels = image.as_bytes(0).unwrap();
                    let inner = DevicePixels(side - 2);
                    let reference = renderer
                        .render_parsed(&svg, SvgSize::Contain(Size::new(inner, inner)))
                        .unwrap();
                    let stride = side as usize * 4;
                    let inner_pixels = pixels
                        .chunks_exact(stride)
                        .skip(1)
                        .take(side as usize - 2)
                        .flat_map(|row| row[4..stride - 4].iter().copied())
                        .collect::<Vec<_>>();
                    assert_eq!(inner_pixels, reference.as_bytes(0).unwrap(), "{context}");

                    let (mut left, mut top, mut right, mut bottom) = (side, side, 0, 0);
                    for (ix, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                        if pixel[3] == 0 {
                            continue;
                        }
                        let x = ix as i32 % side;
                        let y = ix as i32 / side;
                        left = left.min(x);
                        top = top.min(y);
                        right = right.max(x);
                        bottom = bottom.max(y);
                        assert_eq!(pixel[0] > 127, white, "{context}");
                    }
                    assert!(left > 0 && right < side - 1, "{context}: ink touches a side");
                    assert!(top > 0 && bottom < side - 1, "{context}: ink touches the top or bottom");
                    assert!(
                        right - left + 1 >= (side - 2) * 3 / 4,
                        "{context}: symbol is too narrow"
                    );
                    // The difference between the margins is twice the center offset.
                    assert!((left - (side - 1 - right)).abs() <= 2, "{context}: horizontal center");
                    assert!((top - (side - 1 - bottom)).abs() <= 1, "{context}: vertical center");
                    let height = (side - 2) as f32 * 318. / 834.;
                    let painted_height = (bottom - top + 1) as f32;
                    assert!((height - 1. ..=height + 2.).contains(&painted_height), "{context}");
                }
            }
        }
    }
}
