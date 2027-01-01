//! Release-only timing probe. No hooks, keyboard input or Resolve connection.
use super::*;
use crate::{gesture::Mode, keymap, model::*};
use sha2::{Digest, Sha256};
use std::time::Instant;

fn report(name: &str, mut samples: Vec<u128>) {
    samples.sort_unstable();
    let n = samples.len();
    let mean = samples.iter().sum::<u128>() as f64 / n as f64;
    println!(
        "{name}  n={n}  mean={mean:.0}ns  p50={}ns  p95={}ns",
        samples[n / 2],
        samples[(n * 95).div_ceil(100) - 1]
    );
}

#[test]
#[ignore = "offscreen release benchmark, run alone"]
fn wheel_timings() {
    let cfg = Config::default();
    let mut overlay = Overlay::new().unwrap();
    let bindings = cfg
        .layout("edit")
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let key = keymap::parse_chord(&format!("Ctrl+{}", i % 10)).unwrap();
            (id.strip_prefix("key:").unwrap().to_owned(), vec![key])
        })
        .collect();
    let map = catalog(&bindings, false);
    let slots = |page| {
        (0..24)
            .map(|i| resolve_slot(i, &cfg, &map, page, true))
            .collect::<Vec<_>>()
    };
    overlay.warm_up(&slots("common"), &cfg);
    let actions = slots("edit");
    let center = Pos {
        x: -30000,
        y: -30000,
    };
    let mut g = Gesture {
        origin: center,
        center,
        pointer: center,
        slot: None,
        mode: Mode::Tap,
        radius: cfg.radius as i32,
        caption_above: false,
        threshold: 12.,
    };
    let n = (2 * g.radius + 12) as usize;
    let mut frame = Vec::new();
    let mut digest = Sha256::new();
    let mut bases = Vec::new();
    let mut frames = Vec::new();
    let mut uploads = Vec::new();
    for pass in 0..22 {
        for i in 0..25 {
            let a = Sector::new(i.min(23), cfg.radius as f32);
            let dist = if i == 24 {
                0.
            } else {
                (a.inside + a.outside) * 0.5
            };
            g.update(Pos {
                x: center.x + (a.angle.sin() * dist).round() as i32,
                y: center.y - (a.angle.cos() * dist).round() as i32,
            });
            assert_eq!(g.slot, (i < 24).then_some(i));
            if pass > 10 {
                let start = Instant::now();
                assert!(overlay.show(&g, &actions, "edit", &cfg));
                uploads.push(start.elapsed().as_nanos());
                continue;
            }
            let start = Instant::now();
            let base = overlay
                .frames
                .get(g.radius, g.slot, &actions, "edit", &cfg)
                .unwrap();
            let paint = start.elapsed().as_nanos();
            frame.resize(n * (n + base.caption as usize), 0);
            base.compose(&mut frame, &g, false);
            std::hint::black_box(&frame);
            frames.push(start.elapsed().as_nanos());
            bases.push(paint);
            if pass < 2 {
                for pixel in &frame {
                    digest.update(pixel.to_le_bytes());
                }
            }
        }
        if pass == 0 {
            report("first sweep with guide", std::mem::take(&mut frames));
            bases.clear();
        }
    }
    overlay.hide();
    report("warm base", bases);
    report("warm with guide", frames);
    report("warm including offscreen window update", uploads);
    println!("50 frames SHA256 {:x}", digest.finalize());
}
