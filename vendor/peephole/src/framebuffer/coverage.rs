//! One bit per framebuffer pixel, discarded when the whole surface is known.
//! A multi-monitor desktop can span its bounds without filling the gaps.
use crate::framebuffer::Rect;

#[derive(Default, Debug)]
pub(crate) struct Coverage {
    bounds: Rect,
    bits: Vec<u64>,
    remaining: usize,
    edges: u8,
}

impl Coverage {
    pub fn reset(&mut self, bounds: Rect) {
        *self = Self {
            bounds,
            remaining: bounds.area(),
            edges: 0,
            bits: vec![0; bounds.area().div_ceil(64)],
        };
    }

    pub fn restart_extents(&mut self) {
        self.edges = 0;
    }

    pub fn covers_known(&self, known: &Self) -> bool {
        self.bounds == known.bounds && (self.remaining == 0 || (known.remaining != 0 && self.bits.iter().zip(&known.bits).all(|(a, b)| a & b == *b)))
    }

    pub fn spans(&self) -> bool {
        self.edges == 15
    }

    fn masks(width: usize, area: Rect) -> impl Iterator<Item = (usize, u64)> {
        (usize::from(area.y)..usize::from(area.y) + usize::from(area.height)).flat_map(move |y| {
            let start = y * width + usize::from(area.x);
            let end = start + usize::from(area.width);
            (start / 64..end.div_ceil(64)).map(move |i| {
                let lo = start.saturating_sub(i * 64);
                let hi = (end - i * 64).min(64);
                (i, (u64::MAX << lo) & (u64::MAX >> (64 - hi)))
            })
        })
    }

    pub fn paint(&mut self, area: Rect) {
        if area.area() == 0 {
            return;
        }
        self.edges |= u8::from(area.x == 0) | (u8::from(area.y == 0) << 1) | (u8::from(area.right() == self.bounds.right()) << 2) | (u8::from(area.bottom() == self.bounds.bottom()) << 3);
        if self.remaining == 0 {
            return;
        }
        if area == self.bounds {
            self.remaining = 0;
        } else {
            for (i, mask) in Self::masks(usize::from(self.bounds.width), area) {
                self.remaining -= (mask & !self.bits[i]).count_ones() as usize;
                self.bits[i] |= mask;
            }
        }
        if self.remaining == 0 {
            self.bits = Vec::new();
        }
    }

    pub fn contains(&self, area: Rect) -> bool {
        area.area() > 0
            && area.right() <= self.bounds.right()
            && area.bottom() <= self.bounds.bottom()
            && (self.remaining == 0 || Self::masks(usize::from(self.bounds.width), area).all(|(i, m)| self.bits[i] & m == m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_monitors_and_reset() {
        let mut c = Coverage::default();
        let all = Rect::new(0, 0, 131, 5);
        c.reset(all);
        c.paint(Rect::new(1, 0, 130, 3));
        assert!(!c.spans());
        c.paint(Rect::new(0, 3, 130, 2));
        assert!(c.spans());
        assert!(c.contains(Rect::new(1, 0, 129, 5)));
        assert!(!c.contains(all));
        c.paint(Rect::new(0, 0, 1, 3));
        c.paint(Rect::new(130, 3, 1, 2));
        assert!(c.contains(all));
        assert!(c.bits.is_empty());
        c.reset(all);
        assert!(!c.contains(all));
    }
}
