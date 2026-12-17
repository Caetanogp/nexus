use super::*;

fn reach(stroke: &Stroke) -> f32 {
    stroke
        .points
        .iter()
        .map(|[x, y]| (x * x + y * y).sqrt())
        .fold(0., f32::max)
}

#[test]
fn small_marks_keep_fewer_whole_pixel_layers() {
    assert_eq!(cut(16.).0, 3);
    assert_eq!(cut(24.).0, 4);
    assert_eq!(cut(48.).0, 6);
    assert_eq!(cut(96.).0, 11);
    for look in Look::ALL {
        for size in [16., 24., 48., 96.] {
            let lines = strokes(look, size);
            assert_eq!(lines.len(), cut(size).0, "{look:?} at {size}");
            let unit = 2. * VIEW / size;
            for line in &lines {
                assert!(
                    line.width >= cut(size).1 * unit - 1e-3,
                    "{look:?} at {size}: {}",
                    line.width
                );
            }
        }
    }
}

#[test]
fn each_layer_sits_inside_the_last_and_the_opening_is_the_same_at_every_size() {
    for look in Look::ALL {
        let mut cores = Vec::new();
        for size in [16., 24., 48., 96.] {
            let lines = strokes(look, size);
            for pair in lines.windows(2) {
                assert!(reach(&pair[1]) < reach(&pair[0]), "{look:?} at {size}");
            }
            if look.sides().is_some() {
                // A polygon's corners sit on the rim's circle; a page's corners reach past it, as drawn.
                assert!(reach(&lines[0]) <= R0 + 1e-3, "{look:?} at {size}");
            }
            cores.push(reach(lines.last().expect("a layer")));
        }
        // Fewer layers take bigger steps to the same opening.
        let (low, high) = cores.iter().fold((f32::MAX, 0f32), |(l, h), &c| (l.min(c), h.max(c)));
        assert!(high - low < 0.5, "{look:?}: {cores:?}");
    }
}

#[test]
fn the_line_is_heaviest_a_third_of_the_way_in() {
    let lines = strokes(Look::Diamond, 96.);
    let heaviest = lines
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.width.total_cmp(&b.1.width))
        .map(|(i, _)| i)
        .expect("a layer");
    assert!((2..=4).contains(&heaviest), "layer {heaviest}");
    assert!(lines[0].width < lines[heaviest].width);
    assert!(lines[10].width < lines[heaviest].width);
}

#[test]
fn a_bot_keeps_its_look_and_one_without_a_saved_look_always_gets_the_same() {
    assert_eq!(Look::of(Some("orbit"), "bot_1"), Look::Orbit);
    assert_eq!(Look::of(Some("Iris"), "bot_1"), Look::Orbit);
    assert_eq!(Look::of(Some(" lens "), "bot_1"), Look::Lens);
    let picked = Look::of(None, "bot_42");
    assert_eq!(Look::of(None, "bot_42"), picked);
    assert_eq!(Look::of(Some("smiley"), "bot_42"), picked);
    for look in Look::ALL {
        assert_eq!(Look::parse(look.key()), Some(look));
    }
    // A new bot gets the next unused shape, then the least used.
    assert_eq!(Look::next_unused(&[]), Look::Triangle);
    assert_eq!(Look::next_unused(&[Look::Triangle, Look::Pentagon]), Look::Diamond);
    let all_once: Vec<_> = Look::ALL.into_iter().chain([Look::Triangle]).collect();
    assert_eq!(Look::next_unused(&all_once), Look::Diamond);
    // Ids spread over every look.
    let seen: std::collections::HashSet<_> = (0..60).map(|i| Look::of(None, &format!("bot_{i}"))).collect();
    assert_eq!(seen.len(), Look::ALL.len());
}
