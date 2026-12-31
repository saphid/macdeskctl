//! The local copy of the remote screen. Pixels are tightly packed RGB8 rows, the layout the resizer
//! and the PNG encoder take directly, so a screenshot never converts pixel formats.

use anyhow::ensure;

use crate::base::Void;

/// Bytes per stored pixel (R, G, B).
pub const BYTES_PER_PIXEL: usize = 3;
/// 64 RGB pixels (192 bytes = 12 x 16-byte SIMD vectors), matching a full ZRLE tile row.
const FILL_PATTERN_LEN: usize = 64 * BYTES_PER_PIXEL;

/// Builds a 64-pixel repeated RGB pattern for fast contiguous span fills.
#[inline]
fn rgb_pattern(rgb: [u8; 3]) -> [u8; FILL_PATTERN_LEN] {
    let mut pat = [0u8; FILL_PATTERN_LEN];
    for chunk in pat.as_chunks_mut::<BYTES_PER_PIXEL>().0 {
        *chunk = rgb;
    }
    pat
}

/// Fills an RGB8 slice (whose length is a multiple of 3) with `rgb`, using a prebuilt pattern.
#[inline]
fn fill_rgb_with_pattern(dst: &mut [u8], rgb: [u8; 3], pat: &[u8; FILL_PATTERN_LEN]) {
    if rgb[0] == rgb[1] && rgb[1] == rgb[2] {
        dst.fill(rgb[0]);
        return;
    }
    let mut chunks = dst.chunks_exact_mut(pat.len());
    for chunk in &mut chunks {
        chunk.copy_from_slice(pat);
    }
    let rem = chunks.into_remainder();
    if !rem.is_empty() {
        rem.copy_from_slice(&pat[..rem.len()]);
    }
}

/// A rectangle in framebuffer pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Rect {
    #[must_use]
    pub const fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self { x, y, width, height }
    }

    /// One past the right edge (wider than `u16`, so it cannot overflow).
    #[must_use]
    pub fn right(&self) -> u32 {
        u32::from(self.x) + u32::from(self.width)
    }

    /// One past the bottom edge.
    #[must_use]
    pub fn bottom(&self) -> u32 {
        u32::from(self.y) + u32::from(self.height)
    }

    #[must_use]
    pub fn area(&self) -> usize {
        usize::from(self.width) * usize::from(self.height)
    }

    #[must_use]
    pub fn intersects(&self, other: &Rect) -> bool {
        u32::from(self.x) < other.right() && u32::from(other.x) < self.right() && u32::from(self.y) < other.bottom() && u32::from(other.y) < self.bottom()
    }

    /// Whether `rects` together paint every pixel of this rectangle.
    #[must_use]
    pub fn is_covered_by(&self, rects: &[Rect]) -> bool {
        let clipped: Vec<[u32; 4]> = rects
            .iter()
            .filter(|r| r.intersects(self))
            .map(|r| [u32::from(r.x.max(self.x)), u32::from(r.y.max(self.y)), r.right().min(self.right()), r.bottom().min(self.bottom())])
            .collect();
        // Cut this rectangle along every rect edge inside it: each cell of the resulting grid then
        // lies wholly inside or wholly outside each rect, so marking cells is exact.
        let cuts = |low: u32, high: u32, start: usize, end: usize| {
            let mut cuts: Vec<u32> = clipped.iter().flat_map(|c| [c[start], c[end]]).chain([low, high]).collect();
            cuts.sort_unstable();
            cuts.dedup();
            cuts
        };
        let xs = cuts(u32::from(self.x), self.right(), 0, 2);
        let ys = cuts(u32::from(self.y), self.bottom(), 1, 3);
        let columns = xs.len() - 1;
        let mut covered = vec![false; columns * (ys.len() - 1)];
        let cell = |cuts: &[u32], edge: u32| cuts.partition_point(|&cut| cut < edge);
        for c in &clipped {
            let (left, right) = (cell(&xs, c[0]), cell(&xs, c[2]));
            for row in cell(&ys, c[1])..cell(&ys, c[3]) {
                covered[row * columns + left..row * columns + right].fill(true);
            }
        }
        covered.iter().all(|&c| c)
    }
}

/// The remote screen as RGB8.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Framebuffer {
    width: u16,
    height: u16,
    pixels: Vec<u8>,
}

impl Framebuffer {
    /// A black framebuffer.
    #[must_use]
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; usize::from(width) * usize::from(height) * BYTES_PER_PIXEL],
        }
    }

    #[must_use]
    pub fn width(&self) -> u16 {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> u16 {
        self.height
    }

    #[must_use]
    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    /// Every pixel, row by row, as RGB8.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Fails unless `rect` lies inside the framebuffer. Every write path checks first, so a buggy
    /// or hostile server gets an error rather than a panic.
    ///
    /// # Errors
    ///
    /// When `rect` reaches past the right or bottom edge.
    pub fn check(&self, rect: &Rect) -> Void {
        ensure!(
            rect.right() <= u32::from(self.width) && rect.bottom() <= u32::from(self.height),
            "rectangle {}x{} at ({}, {}) lies outside the {}x{} framebuffer",
            rect.width,
            rect.height,
            rect.x,
            rect.y,
            self.width,
            self.height
        );
        Ok(())
    }

    #[inline]
    pub(crate) fn offset(&self, x: u16, y: u16) -> usize {
        (usize::from(y) * usize::from(self.width) + usize::from(x)) * BYTES_PER_PIXEL
    }

    #[inline]
    pub(crate) fn stride(&self) -> usize {
        usize::from(self.width) * BYTES_PER_PIXEL
    }

    #[inline]
    pub(crate) fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    /// Paints `rect` one colour.
    ///
    /// # Errors
    ///
    /// When `rect` is out of bounds.
    pub fn fill(&mut self, rect: &Rect, rgb: [u8; 3]) -> Void {
        self.check(rect)?;
        self.fill_checked(*rect, rgb);
        Ok(())
    }

    /// Paints `rect` one colour after the caller has already verified `self.check(rect)`.
    pub(crate) fn fill_checked(&mut self, rect: Rect, rgb: [u8; 3]) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        let stride = self.stride();
        let row_len = usize::from(rect.width) * BYTES_PER_PIXEL;
        let start = self.offset(rect.x, rect.y);
        if rgb[0] == rgb[1] && rgb[1] == rgb[2] {
            if rect.x == 0 && rect.width == self.width {
                self.pixels[start..start + row_len * usize::from(rect.height)].fill(rgb[0]);
            } else {
                let mut off = start;
                for _ in 0..rect.height {
                    self.pixels[off..off + row_len].fill(rgb[0]);
                    off += stride;
                }
            }
            return;
        }
        let pat = rgb_pattern(rgb);
        if rect.x == 0 && rect.width == self.width {
            fill_rgb_with_pattern(&mut self.pixels[start..start + row_len * usize::from(rect.height)], rgb, &pat);
        } else {
            let mut off = start;
            for _ in 0..rect.height {
                fill_rgb_with_pattern(&mut self.pixels[off..off + row_len], rgb, &pat);
                off += stride;
            }
        }
    }

    /// Copies the `dst`-sized block at (`src_x`, `src_y`) onto `dst` (RFB `CopyRect`). Source and
    /// destination may overlap, as when a window scrolls.
    ///
    /// # Errors
    ///
    /// When either rectangle is out of bounds.
    pub fn copy_rect(&mut self, src_x: u16, src_y: u16, dst: &Rect) -> Void {
        let src = Rect::new(src_x, src_y, dst.width, dst.height);
        self.check(&src)?;
        self.check(dst)?;
        let row_len = usize::from(dst.width) * BYTES_PER_PIXEL;
        let mut copy_row = |row: u16| {
            let from = self.offset(src_x, src_y + row);
            let to = self.offset(dst.x, dst.y + row);
            self.pixels.copy_within(from..from + row_len, to);
        };
        // Moving content down, copy bottom-up so no source row is overwritten before it is read.
        if src_y < dst.y {
            (0..dst.height).rev().for_each(&mut copy_row);
        } else {
            (0..dst.height).for_each(&mut copy_row);
        }
        Ok(())
    }

    /// A standalone image for processing a region without cloning the whole frame.
    ///
    /// # Errors
    /// When the region lies outside this frame.
    pub fn cropped(&self, rect: &Rect) -> crate::base::Res<Self> {
        Ok(Self { width: rect.width, height: rect.height, pixels: self.crop(rect)? })
    }

    /// The pixels of `rect`, row by row.
    ///
    /// # Errors
    ///
    /// When `rect` is out of bounds.
    pub fn crop(&self, rect: &Rect) -> crate::base::Res<Vec<u8>> {
        self.check(rect)?;
        let row_len = usize::from(rect.width) * BYTES_PER_PIXEL;
        if rect.x == 0 && rect.width == self.width {
            let start = self.offset(0, rect.y);
            return Ok(self.pixels[start..start + row_len * usize::from(rect.height)].to_vec());
        }
        let mut out = Vec::with_capacity(rect.area() * BYTES_PER_PIXEL);
        for row in rect.y..rect.y + rect.height {
            let start = self.offset(rect.x, row);
            out.extend_from_slice(&self.pixels[start..start + row_len]);
        }
        Ok(out)
    }

    /// Whether `rect` still holds exactly `pixels` (as returned by [`Framebuffer::crop`]). A
    /// rectangle that no longer fits, after a resize, has changed, and so has one compared with a
    /// baseline of the wrong size.
    #[must_use]
    pub fn matches(&self, rect: &Rect, pixels: &[u8]) -> bool {
        if self.check(rect).is_err() || pixels.len() != rect.area() * BYTES_PER_PIXEL {
            return false;
        }
        if rect.width == 0 || rect.height == 0 {
            return true;
        }
        let row_len = usize::from(rect.width) * BYTES_PER_PIXEL;
        if rect.x == 0 && rect.width == self.width {
            let start = self.offset(0, rect.y);
            return &self.pixels[start..start + row_len * usize::from(rect.height)] == pixels;
        }
        (rect.y..rect.y + rect.height).zip(pixels.chunks_exact(row_len)).all(|(row, expected)| {
            let start = self.offset(rect.x, row);
            &self.pixels[start..start + row_len] == expected
        })
    }
}

#[cfg(test)]
mod unit {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use pretty_assertions::assert_eq;

    use super::*;

    /// A 4x3 framebuffer whose red channel numbers the pixels 0..12.
    fn numbered() -> Framebuffer {
        let mut fb = Framebuffer::new(4, 3);
        for (i, pixel) in fb.pixels.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            pixel[0] = u8::try_from(i).unwrap();
        }
        fb
    }

    fn reds(fb: &Framebuffer) -> Vec<u8> {
        fb.pixels().as_chunks::<3>().0.iter().map(|p| p[0]).collect()
    }

    #[test]
    fn fills_a_rectangle() {
        let mut fb = Framebuffer::new(3, 2);
        fb.fill(&Rect::new(1, 0, 2, 2), [9, 8, 7]).unwrap();
        assert_eq!(fb.pixels(), &[0, 0, 0, 9, 8, 7, 9, 8, 7, 0, 0, 0, 9, 8, 7, 9, 8, 7]);
    }

    #[test]
    fn rejects_out_of_bounds_writes() {
        let mut fb = Framebuffer::new(3, 2);
        assert!(fb.fill(&Rect::new(2, 0, 2, 1), [1, 1, 1]).is_err());
        assert!(fb.copy_rect(0, 1, &Rect::new(0, 0, 1, 2)).is_err());
        assert!(fb.crop(&Rect::new(0, 0, 3, 3)).is_err());
    }

    #[test]
    fn copies_overlapping_rows_downward() {
        let mut fb = numbered();
        fb.copy_rect(0, 0, &Rect::new(0, 1, 4, 2)).unwrap();
        assert_eq!(reds(&fb), [0, 1, 2, 3, 0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn copies_overlapping_rows_upward_and_sideways() {
        let mut fb = numbered();
        fb.copy_rect(1, 1, &Rect::new(0, 0, 3, 2)).unwrap();
        assert_eq!(reds(&fb), [5, 6, 7, 3, 9, 10, 11, 7, 8, 9, 10, 11]);
    }

    #[test]
    fn crop_and_match_round_trip() {
        let mut fb = numbered();
        let rect = Rect::new(1, 1, 2, 2);
        let baseline = fb.crop(&rect).unwrap();
        assert_eq!(baseline.as_chunks::<3>().0.iter().map(|p| p[0]).collect::<Vec<_>>(), [5, 6, 9, 10]);
        assert!(fb.matches(&rect, &baseline));
        fb.fill(&Rect::new(0, 0, 1, 1), [255, 0, 0]).unwrap();
        assert!(fb.matches(&rect, &baseline), "a change outside the rectangle is not a change");
        fb.fill(&Rect::new(2, 2, 1, 1), [255, 0, 0]).unwrap();
        assert!(!fb.matches(&rect, &baseline));
        assert!(!Framebuffer::new(1, 1).matches(&rect, &baseline), "a rectangle that no longer fits has changed");
    }

    #[test]
    fn a_baseline_of_the_wrong_size_never_matches() {
        let fb = numbered();
        let rect = Rect::new(1, 1, 2, 2);
        let baseline = fb.crop(&rect).unwrap();
        assert!(!fb.matches(&rect, &[]));
        assert!(!fb.matches(&rect, &baseline[..6]));
    }

    #[test]
    fn rectangles_intersect_only_when_they_overlap() {
        let a = Rect::new(0, 0, 10, 10);
        assert!(a.intersects(&Rect::new(9, 9, 5, 5)));
        assert!(!a.intersects(&Rect::new(10, 0, 5, 5)));
        assert!(!a.intersects(&Rect::new(0, 10, 5, 5)));
    }

    #[test]
    fn coverage_counts_every_pixel() {
        let area = Rect::new(10, 10, 100, 50);
        assert!(area.is_covered_by(&[area]));
        assert!(area.is_covered_by(&[Rect::new(0, 0, 200, 200)]), "a bigger rect");
        assert!(area.is_covered_by(&[Rect::new(10, 10, 64, 64), Rect::new(74, 10, 64, 64)]), "tiles that overhang the area");
        assert!(
            area.is_covered_by(&[Rect::new(10, 10, 60, 50), Rect::new(50, 10, 60, 30), Rect::new(50, 30, 60, 30)]),
            "overlapping rects"
        );
        assert!(Rect::new(5, 5, 0, 0).is_covered_by(&[]), "an empty area");

        assert!(!area.is_covered_by(&[]));
        assert!(!area.is_covered_by(&[Rect::new(200, 200, 10, 10)]), "a rect elsewhere");
        assert!(!area.is_covered_by(&[Rect::new(10, 10, 49, 50), Rect::new(60, 10, 50, 50)]), "a one-pixel gap");
        assert!(!area.is_covered_by(&[Rect::new(10, 10, 100, 25), Rect::new(10, 35, 99, 25)]), "a missing corner pixel");
    }

    #[test]
    fn fill_handles_full_width_partial_grayscale_and_empty_rects() {
        let mut fb = Framebuffer::new(150, 4);
        // Full-width non-gray (spans multiple 64-pixel fill patterns).
        fb.fill(&fb.bounds(), [12, 34, 56]).unwrap();
        assert!(fb.pixels().as_chunks::<3>().0.iter().all(|p| *p == [12, 34, 56]));
        // Full-width grayscale fast path.
        fb.fill(&Rect::new(0, 1, 150, 2), [99, 99, 99]).unwrap();
        assert_eq!(fb.crop(&Rect::new(0, 0, 1, 1)).unwrap(), [12, 34, 56]);
        assert_eq!(fb.crop(&Rect::new(149, 1, 1, 1)).unwrap(), [99, 99, 99]);
        assert_eq!(fb.crop(&Rect::new(0, 3, 1, 1)).unwrap(), [12, 34, 56]);
        // Partial sub-rect > 64 pixels wide.
        let sub = Rect::new(5, 1, 100, 2);
        fb.fill(&sub, [1, 2, 3]).unwrap();
        assert_eq!(fb.crop(&Rect::new(4, 1, 1, 1)).unwrap(), [99, 99, 99]);
        assert_eq!(fb.crop(&Rect::new(5, 1, 1, 1)).unwrap(), [1, 2, 3]);
        assert_eq!(fb.crop(&Rect::new(104, 2, 1, 1)).unwrap(), [1, 2, 3]);
        assert_eq!(fb.crop(&Rect::new(105, 2, 1, 1)).unwrap(), [99, 99, 99]);
        // Empty rect is a no-op and matches an empty baseline.
        let empty = Rect::new(10, 1, 0, 2);
        fb.fill(&empty, [255, 0, 0]).unwrap();
        assert!(fb.crop(&empty).unwrap().is_empty());
        assert!(fb.matches(&empty, &[]));
    }

    #[test]
    fn full_width_crop_and_matches_round_trip() {
        let mut fb = numbered();
        let band = Rect::new(0, 1, 4, 2);
        let snap = fb.crop(&band).unwrap();
        assert!(fb.matches(&band, &snap));
        fb.fill(&Rect::new(0, 0, 4, 1), [7, 8, 9]).unwrap();
        assert!(fb.matches(&band, &snap));
        fb.fill(&Rect::new(3, 2, 1, 1), [7, 8, 9]).unwrap();
        assert!(!fb.matches(&band, &snap));
    }
}
