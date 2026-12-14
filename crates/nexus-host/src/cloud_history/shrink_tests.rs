use super::*;
use crate::cloud_history::{MAX_EVENT_BYTES, wire};
use crate::secrets::Redactor;
use image::{ImageFormat, RgbImage};
use nexus_workbench::store::EventText;
use serde_json::json;
use std::io::Cursor;

/// A PNG `width` by `height`: a soft gradient with `noise` levels of grain, as a screenshot of a photo or a shadowed
/// page is. Grain makes a PNG large; a JPEG drops most of it.
fn png(width: u32, height: u32, noise: u32) -> String {
    let mut seed = 0x2545_f491_u32;
    let pixels = RgbImage::from_fn(width, height, |x, y| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let grain = if noise == 0 { 0 } else { seed % noise };
        let level = |base: u32| (base + grain).min(255) as u8;
        image::Rgb([level(x * 200 / width), level(y * 200 / height), level(120)])
    });
    let mut out = Vec::new();
    pixels
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .expect("png");
    STANDARD.encode(out)
}

fn result(images: Value, output: &str) -> String {
    json!({ "kind": "toolResult", "id": "t1", "output": output, "images": images, "isError": false, "truncated": false })
        .to_string()
}

fn shot(data: &str) -> Value {
    json!({ "mediaType": "image/png", "data": data, "name": "home.png" })
}

#[test]
fn a_large_screenshot_goes_as_a_smaller_jpeg() {
    let body = result(json!([shot(&png(1800, 1100, 4))]), "Saved the screenshot.");
    assert!(
        body.len() > MAX_EVENT_BYTES,
        "the test image must be over the cap: {}",
        body.len()
    );

    let text = fit(&body, MAX_EVENT_BYTES).expect("it fits");
    assert!(text.len() <= MAX_EVENT_BYTES);
    let event: Value = serde_json::from_str(&text).expect("json");
    assert_eq!(
        (event["kind"].as_str(), event["id"].as_str()),
        (Some("toolResult"), Some("t1"))
    );
    assert_eq!(event["output"], "Saved the screenshot.");
    assert_eq!(event["images"][0]["mediaType"], "image/jpeg");
    assert_eq!(event["images"][0]["name"], "home.png");
    assert!(event.get(IMAGES_OMITTED).is_none());
    let jpeg = STANDARD
        .decode(event["images"][0]["data"].as_str().expect("data"))
        .expect("base64");
    let pixels = image::load_from_memory(&jpeg).expect("an image");
    assert_eq!((pixels.width(), pixels.height()), (1600, 978));
    // The same event gives the same text, so a batch sent again stores nothing twice.
    assert_eq!(fit(&body, MAX_EVENT_BYTES).as_deref(), Some(text.as_str()));

    // As the task sends it: with a body, not as its size only.
    let (sent, _) = wire(&EventText { seq: 4, at: 9, body }, &Redactor::default());
    assert_eq!(sent["body"].as_str(), Some(text.as_str()));
    assert!(sent.get("omittedBytes").is_none());
}

#[test]
fn images_that_never_fit_leave_from_the_last_and_are_counted() {
    let small = png(8, 8, 0);
    let without = result(json!([shot(&small)]), "two shots");
    // Room for the small image and the count, never for the grainy one at any size.
    let cap = without.len() + r#","imagesOmitted":1"#.len();
    let body = result(json!([shot(&small), shot(&png(500, 500, 256))]), "two shots");
    let event: Value = serde_json::from_str(&fit(&body, cap).expect("it fits")).expect("json");
    assert_eq!(event["images"], json!([shot(&small)]));
    assert_eq!(event[IMAGES_OMITTED], 1);
    assert_eq!(event["output"], "two shots");

    // Data that is not an image stays as it is, and leaves when it does not fit: no `images` field, as `WbEvent` writes.
    let body = result(json!([shot(&"A".repeat(4_000))]), "one");
    let event: Value = serde_json::from_str(&fit(&body, 1_000).expect("it fits")).expect("json");
    assert!(event.get("images").is_none());
    assert_eq!(event[IMAGES_OMITTED], 1);
}

#[test]
fn an_event_that_images_do_not_explain_is_left_as_it_is() {
    // Too large without its images: the caller sends its size only.
    assert_eq!(
        fit(&result(json!([shot(&png(8, 8, 0))]), &"x".repeat(2_000)), 1_000),
        None
    );
    // No images, or no JSON.
    assert_eq!(fit(&result(json!([]), "text"), 10), None);
    assert_eq!(fit(r#"{"kind":"text","text":"hi"}"#, 10), None);
    assert_eq!(fit("not json", 10), None);
}
