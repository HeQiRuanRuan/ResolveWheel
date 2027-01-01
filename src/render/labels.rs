//! Layout uses logical pixels. The label is measured in ems with the same
//! GDI+ family used for painting, then scaled once for the actual monitor.
use std::f32::consts::TAU;

pub(super) const HUB: f32 = 0.18;
pub(super) const DIVIDER: f32 = 0.568;

pub(super) struct Sector {
    pub angle: f32,
    pub half: f32,
    pub inside: f32,
    pub outside: f32,
}

impl Sector {
    pub fn new(slot: usize, r: f32) -> Self {
        let (index, count, lo, hi) = if slot < 8 {
            (slot, 8., HUB, DIVIDER)
        } else {
            (slot - 8, 16., DIVIDER, 1.)
        };
        Self {
            angle: index as f32 * TAU / count,
            half: TAU / count / 2.,
            inside: r * lo,
            outside: r * hi,
        }
    }
    // All four corners must clear the two rays and the outside curve.
    // For the inside curve check the nearest point, including edge midpoints.
    fn fits(&self, x: f32, y: f32, w: f32, h: f32, pad: f32) -> bool {
        let (w, h) = (w * 0.5, h * 0.5);
        if (x.abs() + w).hypot(y.abs() + h) > self.outside - pad
            || (x.abs() - w).max(0.).hypot((y.abs() - h).max(0.)) < self.inside + pad
        {
            return false;
        }
        let (sin, cos) = self.angle.sin_cos();
        let slope = self.half.tan();
        for px in [x - w, x + w] {
            for py in [y - h, y + h] {
                if (px * sin - py * cos) * slope - (px * cos + py * sin).abs() < pad {
                    return false;
                }
            }
        }
        true
    }
}

#[derive(Debug)]
pub(super) struct Block {
    pub lines: Vec<String>,
    pub x: f32,
    pub y: f32,
    pub font: f32,
    pub clipped: bool,
}
pub(super) fn leading(size: f32) -> f32 {
    size * 1.22
}

// Prefer natural breaks for the common uneven phrases. Keep English words
// together when possible, including mixed Chinese and plug-in names.
pub(super) fn split(text: &str, rows: usize) -> Vec<&str> {
    let cuts = match (text, rows) {
        (
            "上一剪辑点" | "下一剪辑点" | "清除入出点" | "新建标签页" | "适应时间线" | "适应监视器"
            | "全部节点开关",
            2,
        ) => Some(2),
        ("马赛克模糊" | "时间线开头" | "时间线结尾" | "切换到素材目录", 2) => {
            Some(3)
        }
        ("电影感外观创建器", 2) => Some(5),
        _ => None,
    };
    if let Some(at) = cuts.and_then(|n| text.char_indices().nth(n)) {
        return vec![&text[..at.0], &text[at.0..]];
    }
    let mut out = Vec::with_capacity(rows);
    let mut rest = text;
    for left in (2..=rows).rev() {
        let n = rest.chars().count();
        if n < left {
            break;
        }
        let preferred = n.div_ceil(left);
        let mut best = (usize::MAX, 0);
        let mut prev = None;
        for (i, (offset, ch)) in rest.char_indices().enumerate().take(n - left + 2) {
            if i > 0 {
                let penalty = if ch.is_whitespace() || prev.is_some_and(char::is_whitespace) {
                    0
                } else if ch.is_ascii_alphanumeric()
                    && prev.is_some_and(|p: char| p.is_ascii_alphanumeric())
                {
                    6
                } else {
                    2
                };
                best = best.min((i.abs_diff(preferred) + penalty, offset));
            }
            prev = Some(ch);
        }
        out.push(rest[..best.1].trim_end());
        rest = rest[best.1..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

pub(super) fn layout(name: &str, slot: usize, r: f32, measure: impl Fn(&str) -> f32) -> Block {
    let sector = Sector::new(slot, r);
    let middle = if slot < 8 { 0.389 } else { 0.793 };
    let (sin, cos) = sector.angle.sin_cos();
    let max = (r * 0.074).round().clamp(15., 22.);
    let fit = |text: &str| {
        let mut best = None;
        let mut score = f32::NEG_INFINITY;
        for count in 1..=3 {
            let lines = split(text, count);
            if lines.len() != count || lines.iter().any(|line| line.is_empty()) {
                break;
            }
            let widths: Vec<_> = lines.iter().map(|line| measure(line)).collect();
            let mut size = max;
            while size >= 11.5 {
                let pitch = leading(size);
                let pad = if size > 12. {
                    (r * 0.027).max(4.8)
                } else {
                    (r * 0.022).max(3.3)
                };
                let weight = 2.3 * size - (count - 1) as f32 * 2.4;
                if weight <= score {
                    break;
                }
                for shift in [
                    0., 0.017, -0.017, 0.034, -0.034, 0.05, -0.05, 0.067, -0.067, 0.08, -0.08,
                ] {
                    let distance = (middle + shift) * r;
                    let (x, y) = (distance * sin, -distance * cos);
                    let top = y - pitch * (count - 1) as f32 / 2.;
                    if widths.iter().enumerate().all(|(j, w)| {
                        sector.fits(x, top + j as f32 * pitch, w * size + 0.8, size * 1.14, pad)
                    }) {
                        let candidate = weight - 58. * shift.abs();
                        if candidate > score {
                            score = candidate;
                            best = Some(Block {
                                lines: lines.iter().map(|s| s.to_string()).collect(),
                                x,
                                y: top,
                                font: size,
                                clipped: false,
                            });
                        }
                        break;
                    }
                }
                size -= 0.5;
            }
        }
        best
    };
    let name = name.trim();
    if name.chars().count() <= 48 {
        if let Some(full) = fit(name) {
            return full;
        }
    }
    // Only after all sizes and line counts have failed. Work is bounded for
    // unusually long external command identifiers or plug-in names.
    let mut prefix: String = name.chars().take(16).collect();
    while !prefix.is_empty() {
        if let Some(abbrev) = fit(&format!("{}…", prefix.trim_end())) {
            return Block {
                clipped: true,
                ..abbrev
            };
        }
        prefix.pop();
    }
    Block {
        lines: vec!["…".into()],
        x: r * middle * sin,
        y: -r * middle * cos,
        font: 11.5,
        clipped: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ems(s: &str) -> f32 {
        s.chars().map(|c| if c.is_ascii() { 0.6 } else { 1. }).sum()
    }
    #[test]
    fn fit_both_rings_including_diagonal_cells() {
        let cfg = crate::model::Config::default();
        for page in ["edit", "common", "color"] {
            for (i, id) in cfg.layout(page).iter().enumerate() {
                let name = crate::keymap::label(id.strip_prefix("key:").unwrap());
                for r in [160., 180., 200., 260., 300.] {
                    let p = layout(&name, i, r, ems);
                    assert_eq!(p.lines.join(""), name, "{page} slot {i} r={r}");
                    assert!(!p.clipped);
                    let sect = Sector::new(i, r);
                    for (j, line) in p.lines.iter().enumerate() {
                        assert!(sect.fits(
                            p.x,
                            p.y + j as f32 * leading(p.font),
                            ems(line) * p.font,
                            p.font,
                            3.
                        ));
                    }
                }
            }
        }
    }
    #[test]
    fn wrap_before_shortening() {
        assert_eq!(split("清除入出点", 2), ["清除", "入出点"]);
        assert_eq!(
            split("Graphic Shape Overlay", 3),
            ["Graphic", "Shape", "Overlay"]
        );
        for (i, s) in [
            (0, "切换到素材目录"),
            (8, "电影感外观创建器"),
            (17, "全部节点开关"),
        ] {
            assert_eq!(layout(s, i, 260., ems).lines.join(""), s);
        }
        let long = layout(&"文".repeat(32), 5, 160., ems);
        assert!(long.clipped && long.lines.join("").ends_with('…'));
    }
}
