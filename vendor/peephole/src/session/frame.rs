//! The only mutable access to session pixels invalidates the render first.
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use anyhow::ensure;

use crate::base::Res;
use crate::framebuffer::Framebuffer;
use crate::screenshot::{Region, ScreenSpace, Shot, render};

const MAX_CACHED_PNG: usize = 512 * 1024;

struct CachedShot {
    space: ScreenSpace,
    region: Option<Region>,
    max_edge: u32,
    shot: Arc<Shot>,
}

#[derive(Default)]
pub(super) struct Frame {
    pixels: RwLock<Framebuffer>,
    cache: Mutex<RenderCache>,
}

#[derive(Default)]
struct RenderCache {
    connected: bool,
    last: Option<CachedShot>,
}

// Invalidate even on partial writes or decode failures.
pub(super) fn write(frame: &Frame) -> RwLockWriteGuard<'_, Framebuffer> {
    let pixels = frame.pixels.write().unwrap_or_else(PoisonError::into_inner);
    *frame.cache() = RenderCache { connected: true, last: None };
    pixels
}

impl Frame {
    pub(super) fn read(&self) -> RwLockReadGuard<'_, Framebuffer> {
        self.pixels.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn cache(&self) -> MutexGuard<'_, RenderCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn disconnect(&self) {
        *self.cache() = RenderCache::default();
    }

    pub(super) fn screenshot(&self, space_edge: u32, region: Option<Region>, max_edge: u32) -> Res<(Arc<Shot>, ScreenSpace, (u16, u16))> {
        self.capture(space_edge, region, max_edge, |fb, space| render(fb, space, region, max_edge))
    }

    fn capture(
        &self,
        space_edge: u32,
        region: Option<Region>,
        max_edge: u32,
        render: impl FnOnce(&Framebuffer, &ScreenSpace) -> Res<Shot>,
    ) -> Res<(Arc<Shot>, ScreenSpace, (u16, u16))> {
        // Lock pixels before cache. Keep the guard through publication, so a writer
        // cannot replace the pixels between rendering and storing their PNG.
        let fb = self.read();
        let size = (fb.width(), fb.height());
        let space = ScreenSpace::new(size.0, size.1, space_edge);
        {
            let cache = self.cache();
            ensure!(cache.connected, "disconnected before screenshot");
            if let Some(hit) = &cache.last
                && hit.space == space && hit.region == region && hit.max_edge == max_edge
            {
                return Ok((hit.shot.clone(), space, size));
            }
        }
        let mut shot = render(&fb, &space)?;
        if shot.png.len() <= MAX_CACHED_PNG {
            // The encoder initially reserves a quarter of the raw image.
            shot.png.shrink_to_fit();
        }
        let shot = Arc::new(shot);
        let mut cache = self.cache();
        ensure!(cache.connected, "disconnected during screenshot");
        if shot.png.capacity() <= MAX_CACHED_PNG {
            cache.last = Some(CachedShot { space, region, max_edge, shot: shot.clone() });
        }
        Ok((shot, space, size))
    }
}

#[cfg(test)]
mod unit {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::framebuffer::Rect;

    #[test]
    fn same_render_is_shared_only_until_a_write() {
        let frame = Frame::default();
        *write(&frame) = Framebuffer::new(32, 32);
        let capture = |edge| frame.screenshot(32, None, edge).unwrap().0;
        let first = capture(32);
        assert!(Arc::ptr_eq(&first, &capture(32)));
        assert_eq!(capture(16).width, 16);
        let second = capture(32);
        assert!(!Arc::ptr_eq(&first, &second));
        write(&frame).fill(&Rect::new(0, 0, 1, 1), [255; 3]).unwrap();
        assert_ne!(second.png, capture(32).png);
    }

    #[test]
    fn oversized_render_is_not_retained() {
        let frame = Frame::default();
        let mut fb = Framebuffer::new(512, 512);
        let mut seed = 1_u32;
        for y in 0..512 {
            for byte in fb.span_mut(0, y, 512) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *byte = seed.to_be_bytes()[0];
            }
        }
        *write(&frame) = fb;
        let shot = frame.screenshot(512, None, 512).unwrap().0;
        assert!(shot.png.len() > MAX_CACHED_PNG);
        assert!(frame.cache.lock().unwrap().last.is_none());
    }

    #[test]
    fn writer_cannot_change_pixels_during_render_or_reuse_the_old_result() {
        let frame = Frame::default();
        *write(&frame) = Framebuffer::new(32, 32);
        let (start, started) = std::sync::mpsc::channel();
        let (resume, ready) = std::sync::mpsc::channel();
        let old = std::thread::scope(|scope| {
            let frame = &frame;
            let reader = scope.spawn(move || {
                frame.capture(32, None, 32, |fb, space| {
                    start.send(()).unwrap();
                    ready.recv().unwrap();
                    render(fb, space, None, 32)
                })
            });
            started.recv().unwrap();
            let locked = frame.pixels.try_write().is_err();
            let writer = scope.spawn(|| write(frame).fill(&Rect::new(0, 0, 1, 1), [255; 3]).unwrap());
            resume.send(()).unwrap();
            writer.join().unwrap();
            assert!(locked);
            reader.join().unwrap().unwrap().0
        });
        let (new, space, _) = frame.screenshot(32, None, 32).unwrap();
        assert!(old.black && !new.black);
        assert_eq!(new.png, render(&frame.read(), &space, None, 32).unwrap().png);
    }

    #[test]
    fn disconnect_drops_cached_and_in_flight_results() {
        let frame = Frame::default();
        *write(&frame) = Framebuffer::new(32, 32);
        let cached = Arc::downgrade(&frame.screenshot(32, None, 32).unwrap().0);
        assert!(cached.upgrade().is_some());
        let result = frame.capture(32, None, 16, |fb, space| {
            let shot = render(fb, space, None, 16)?;
            frame.disconnect();
            Ok(shot)
        });
        assert!(result.is_err());
        assert!(cached.upgrade().is_none());
        assert!(frame.screenshot(32, None, 32).is_err());
        *write(&frame) = Framebuffer::new(16, 16);
        assert_eq!(frame.screenshot(32, None, 32).unwrap().0.width, 16);
    }
}
