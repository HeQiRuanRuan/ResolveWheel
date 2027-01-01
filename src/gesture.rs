// Positions use physical screen pixels. Slot zero points north, increasing clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
}
impl Pos {
    pub fn distance(self, other: Self) -> f32 {
        ((self.x - other.x) as f32).hypot((self.y - other.y) as f32)
    }
    pub fn clamped(self, r: i32, bounds: [i32; 4]) -> Self {
        let [x, y, w, h] = bounds;
        Self {
            x: self.x.clamp(x + r, (x + w - r).max(x + r)),
            y: self.y.clamp(y + r, (y + h - r).max(y + r)),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Pending,
    Drag,
    Tap,
    Hold,
}
#[derive(Clone, Copy, Debug)]
pub struct Gesture {
    pub mode: Mode,
    pub origin: Pos,
    pub center: Pos,
    pub pointer: Pos,
    pub radius: i32,
    pub caption_above: bool,
    pub threshold: f32,
    pub slot: Option<usize>,
}
impl Gesture {
    pub fn update(&mut self, p: Pos) {
        self.pointer = p;
        if self.mode == Mode::Pending {
            if p.distance(self.origin) < self.threshold {
                return;
            }
            self.mode = Mode::Drag;
        }
        // When the wheel is shifted away from an edge, the visible centre
        // still cancels. A stationary key hold or returning to the original
        // press point must not accidentally select a wedge under the pointer.
        if self.mode != Mode::Tap
            && p.distance(self.origin) < self.threshold.max(self.radius as f32 * 0.18)
        {
            self.slot = None;
            return;
        }
        let from = self.center;
        let r = p.distance(from) / self.radius as f32;
        let inner = r < match self.slot {
            Some(i) if i < 8 => 0.596,
            Some(_) => 0.54,
            None => 0.568,
        };
        let count = if inner { 8 } else { 16 };
        let a = ((p.x - from.x) as f32)
            .atan2((from.y - p.y) as f32)
            .rem_euclid(std::f32::consts::TAU);
        let i = (a / std::f32::consts::TAU * count as f32).round() as usize % count;
        self.slot = if r < 0.18 || r > if self.mode == Mode::Tap { 1.0 } else { 1.27 } {
            None
        } else {
            Some(if inner { i } else { i + 8 })
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn wheel() -> Gesture {
        Gesture {
            mode: Mode::Pending,
            origin: Pos::default(),
            center: Pos::default(),
            pointer: Pos::default(),
            radius: 200,
            caption_above: false,
            threshold: 12.,
            slot: None,
        }
    }
    #[test]
    fn hit_all() {
        for i in 0..24 {
            let mut g = wheel();
            let (n, j, d) = if i < 8 {
                (8, i, 76.)
            } else {
                (16, i - 8, 160.)
            };
            let a = std::f32::consts::TAU * j as f32 / n as f32;
            g.update(Pos {
                x: (d * a.sin()) as i32,
                y: (-d * a.cos()) as i32,
            });
            assert_eq!(g.slot, Some(i));
            g.update(Pos::default());
            assert_eq!(g.slot, None);
        }
    }
    #[test]
    fn shifted_wheel_uses_the_displayed_center() {
        for mode in [Mode::Pending, Mode::Hold, Mode::Tap] {
            let mut g = wheel();
            g.mode = mode;
            g.origin = Pos { x: 20, y: 205 };
            g.center = Pos { x: 205, y: 205 };
            if mode != Mode::Tap {
                g.update(g.origin);
                assert!(g.slot.is_none());
            }
            g.update(g.center);
            assert!(g.slot.is_none());
            g.update(Pos { x: 205, y: 128 });
            assert_eq!(g.slot, Some(0));
            g.update(Pos { x: 45, y: 205 });
            if mode != Mode::Tap {
                assert!(g.slot.is_none());
            }
            g.update(Pos { x: 365, y: 205 });
            assert_eq!(g.slot, Some(12));
            g.update(g.center);
            assert!(g.slot.is_none());
        }
    }
    #[test]
    fn edges() {
        let mut g = wheel();
        g.update(Pos { x: 8, y: 6 });
        assert_eq!(g.mode, Mode::Pending);
        g.update(Pos { x: 12, y: 0 });
        assert_eq!(g.mode, Mode::Drag);
        assert!(g.slot.is_none());
        for (x, wanted) in [
            (100, Some(2)),
            (115, Some(2)),
            (123, Some(12)),
            (112, Some(12)),
            (103, Some(2)),
            (300, None),
        ] {
            g.update(Pos { x, y: 0 });
            assert_eq!(g.slot, wanted)
        }
        assert_eq!(
            Pos { x: -10, y: 15 }.clamped(200, [-1920, 0, 1920, 1080]),
            Pos { x: -200, y: 200 }
        );
    }
}
