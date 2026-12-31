//! Server-to-client messages (RFC 6143 §7.6) and the rectangle encodings we ask for: Raw,
//! `CopyRect` and ZRLE, plus the `DesktopSize`, `ExtendedDesktopSize` and `LastRect`
//! pseudo-encodings.
//!
//! Reading and applying are separate steps. [`MessageReader::read`] pulls a whole
//! `FramebufferUpdate` off the socket (inflating ZRLE as it goes) into reusable buffers without
//! touching the framebuffer; [`MessageReader::apply`] then paints it in one pass. The framebuffer
//! lock is held only for the paint, never across network reads, and a screenshot never sees half
//! an update.

use anyhow::{Context as _, bail, ensure};
use flate2::{Decompress, FlushDecompress};
use tokio::io::{AsyncRead, AsyncReadExt as _};

use super::proto::encoding;
use crate::base::{Res, Void};
use crate::framebuffer::{BYTES_PER_PIXEL, Framebuffer, Rect};

/// Bytes per pixel on the wire in our pixel format ([`super::proto::PixelFormat::RGBX`]).
const WIRE_PIXEL: usize = 4;
/// Bytes per ZRLE compressed pixel in our pixel format: `[R, G, B]`, the same as storage.
const CPIXEL: usize = 3;
/// ZRLE tiles are 64x64.
const TILE: u16 = 64;
/// Wire chunk size for streaming Raw and ZRLE reads (matches the session read buffer).
const WIRE_CHUNK: usize = 256 * 1024;
/// The most compressed data we accept for one ZRLE rectangle.
const MAX_ZRLE_LEN: u32 = 256 * 1024 * 1024;
/// The longest clipboard text we read (and discard).
const MAX_CUT_TEXT: u32 = 16 * 1024 * 1024;

/// Which message the server sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerMessage {
    /// A `FramebufferUpdate`, ready for [`MessageReader::apply`].
    FramebufferUpdate,
    SetColourMapEntries,
    Bell,
    ServerCutText,
}

/// What applying an update changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    /// Every rectangle that was painted.
    pub damage: Vec<Rect>,
    /// The desktop changed size; ask for a full, non-incremental update.
    pub resized: bool,
}

#[derive(Debug, Clone, Copy)]
enum Op {
    /// RGB8 pixels at `arena[start..]`, already converted from the wire.
    Pixels {
        rect: Rect,
        start: usize,
    },
    /// Inflated ZRLE tile data at `arena[start..end]`.
    Zrle {
        rect: Rect,
        start: usize,
        end: usize,
    },
    Copy {
        rect: Rect,
        src_x: u16,
        src_y: u16,
    },
    Resize {
        width: u16,
        height: u16,
    },
}

/// Reads server messages, keeping the buffers and the ZRLE zlib stream (one per connection) alive
/// between updates so steady-state updates allocate nothing.
pub struct MessageReader {
    zlib: Decompress,
    wire: Vec<u8>,
    arena: Vec<u8>,
    ops: Vec<Op>,
}

impl Default for MessageReader {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageReader {
    #[must_use]
    pub fn new() -> Self {
        Self {
            zlib: Decompress::new(true),
            wire: Vec::new(),
            arena: Vec::new(),
            ops: Vec::new(),
        }
    }

    /// Reads one server message. `size` is the framebuffer's current width and height, used to
    /// bound every rectangle before anything is allocated for it.
    ///
    /// # Errors
    ///
    /// On I/O failure, an unknown message or encoding, or data that does not fit the framebuffer.
    pub async fn read<R: AsyncRead + Unpin>(&mut self, r: &mut R, size: (u16, u16)) -> Res<ServerMessage> {
        let kind = r.read_u8().await.context("reading a server message")?;
        match kind {
            0 => {
                self.read_update(r, size).await?;
                Ok(ServerMessage::FramebufferUpdate)
            }
            1 => {
                let mut header = [0u8; 5];
                r.read_exact(&mut header).await?;
                let count = u16::from_be_bytes([header[3], header[4]]);
                discard(r, u64::from(count) * 6).await?;
                Ok(ServerMessage::SetColourMapEntries)
            }
            2 => Ok(ServerMessage::Bell),
            3 => {
                let mut padding = [0u8; 3];
                r.read_exact(&mut padding).await?;
                let len = r.read_u32().await?;
                ensure!(len <= MAX_CUT_TEXT, "the server sent {len} bytes of clipboard text");
                discard(r, u64::from(len)).await?;
                Ok(ServerMessage::ServerCutText)
            }
            other => bail!("unsupported server message type {other}"),
        }
    }

    async fn read_update<R: AsyncRead + Unpin>(&mut self, r: &mut R, (mut width, mut height): (u16, u16)) -> Void {
        self.arena.clear();
        self.ops.clear();
        let _padding = r.read_u8().await?;
        let count = r.read_u16().await?;
        // With LastRect, a count of 0xffff means "until the LastRect rectangle".
        for _ in 0..count {
            let mut header = [0u8; 12];
            r.read_exact(&mut header).await.context("reading a rectangle header")?;
            let [x0, x1, y0, y1, w0, w1, h0, h1, e0, e1, e2, e3] = header;
            let rect = Rect::new(u16::from_be_bytes([x0, x1]), u16::from_be_bytes([y0, y1]), u16::from_be_bytes([w0, w1]), u16::from_be_bytes([h0, h1]));
            let encoding = i32::from_be_bytes([e0, e1, e2, e3]);

            match encoding {
                encoding::LAST_RECT => break,
                encoding::DESKTOP_SIZE => {
                    (width, height) = (rect.width, rect.height);
                    self.ops.push(Op::Resize { width, height });
                    continue;
                }
                encoding::EXTENDED_DESKTOP_SIZE => {
                    let screens = r.read_u8().await?;
                    discard(r, 3 + u64::from(screens) * 16).await?;
                    // y carries the status of a resize we asked for; we never ask, so only a
                    // server-initiated change (status 0) means anything.
                    if rect.y == 0 {
                        (width, height) = (rect.width, rect.height);
                        self.ops.push(Op::Resize { width, height });
                    }
                    continue;
                }
                _ => {}
            }

            ensure!(
                rect.right() <= u32::from(width) && rect.bottom() <= u32::from(height),
                "the server sent a {}x{} rectangle at ({}, {}) outside the {width}x{height} desktop",
                rect.width,
                rect.height,
                rect.x,
                rect.y
            );
            match encoding {
                encoding::RAW => self.read_raw(r, rect).await?,
                encoding::COPY_RECT => {
                    let src_x = r.read_u16().await?;
                    let src_y = r.read_u16().await?;
                    self.ops.push(Op::Copy { rect, src_x, src_y });
                }
                encoding::ZRLE => self.read_zrle(r, rect).await?,
                other => bail!("the server used encoding {other}, which we did not ask for"),
            }
        }
        Ok(())
    }

    async fn read_raw<R: AsyncRead + Unpin>(&mut self, r: &mut R, rect: Rect) -> Void {
        let start = self.arena.len();
        let mut remaining_pixels = rect.area();
        if remaining_pixels == 0 {
            self.ops.push(Op::Pixels { rect, start });
            return Ok(());
        }
        let max_chunk_pixels = WIRE_CHUNK / WIRE_PIXEL;
        let wire_need = remaining_pixels.min(max_chunk_pixels) * WIRE_PIXEL;
        if self.wire.len() < wire_need {
            self.wire.resize(wire_need, 0);
        }
        self.arena.resize(start + remaining_pixels * BYTES_PER_PIXEL, 0);
        let mut out_off = start;
        while remaining_pixels > 0 {
            let chunk_pixels = remaining_pixels.min(max_chunk_pixels);
            let wire = &mut self.wire[..chunk_pixels * WIRE_PIXEL];
            r.read_exact(wire).await.context("reading Raw pixels")?;
            let out_len = chunk_pixels * BYTES_PER_PIXEL;
            unpack_rgbx_to_rgb(wire, &mut self.arena[out_off..out_off + out_len]);
            out_off += out_len;
            remaining_pixels -= chunk_pixels;
        }
        self.ops.push(Op::Pixels { rect, start });
        Ok(())
    }

    async fn read_zrle<R: AsyncRead + Unpin>(&mut self, r: &mut R, rect: Rect) -> Void {
        let len = r.read_u32().await?;
        ensure!(len <= MAX_ZRLE_LEN, "the server sent a {len}-byte ZRLE rectangle");
        let mut remaining = len as usize;

        // The largest valid tile stream: every tile raw, plus its subencoding byte.
        let tiles = usize::from(rect.width.div_ceil(TILE)) * usize::from(rect.height.div_ceil(TILE));
        let limit = rect.area() * CPIXEL + tiles;
        let start = self.arena.len();
        let initial_cap = remaining.saturating_mul(4).max(4096).min(limit.saturating_add(1));
        if self.arena.capacity() - self.arena.len() < initial_cap {
            self.arena.reserve(initial_cap);
        }

        let chunk_cap = remaining.min(WIRE_CHUNK);
        if self.wire.len() < chunk_cap {
            self.wire.resize(chunk_cap, 0);
        }

        while remaining > 0 {
            let chunk_len = remaining.min(WIRE_CHUNK);
            r.read_exact(&mut self.wire[..chunk_len]).await.context("reading ZRLE data")?;
            remaining -= chunk_len;
            let flush = if remaining == 0 { FlushDecompress::Sync } else { FlushDecompress::None };
            let mut input = &self.wire[..chunk_len];
            loop {
                if self.arena.len() == self.arena.capacity() {
                    let produced = self.arena.len() - start;
                    let room = limit.saturating_sub(produced).saturating_add(1);
                    let grow = produced.max(64 * 1024).min(room);
                    self.arena.reserve(grow);
                }
                let (in_before, out_before) = (self.zlib.total_in(), self.arena.len());
                self.zlib.decompress_vec(input, &mut self.arena, flush).context("inflating ZRLE data")?;
                let consumed = usize::try_from(self.zlib.total_in() - in_before)?;
                input = &input[consumed..];
                ensure!(self.arena.len() - start <= limit, "ZRLE data inflated past its rectangle");
                // Done once every input byte is in and the inflater stopped short of a full buffer.
                if input.is_empty() && self.arena.len() < self.arena.capacity() {
                    break;
                }
                ensure!(consumed > 0 || self.arena.len() > out_before, "ZRLE data stalled the inflater");
            }
        }
        self.ops.push(Op::Zrle { rect, start, end: self.arena.len() });
        Ok(())
    }

    /// Paints the last `FramebufferUpdate` onto `fb`.
    ///
    /// # Errors
    ///
    /// When a rectangle falls outside `fb` or ZRLE tile data is malformed. Rectangles before the
    /// bad one stay painted; the session drops the connection anyway.
    pub fn apply(&self, fb: &mut Framebuffer) -> Res<Applied> {
        let mut applied = Applied::default();
        for op in &self.ops {
            match *op {
                Op::Pixels { rect, start } => {
                    fb.check(&rect)?;
                    let row_len = usize::from(rect.width) * BYTES_PER_PIXEL;
                    let total = row_len * usize::from(rect.height);
                    if total > 0 {
                        if rect.x == 0 && rect.width == fb.width() {
                            let dst_off = fb.offset(0, rect.y);
                            fb.pixels_mut()[dst_off..dst_off + total].copy_from_slice(&self.arena[start..start + total]);
                        } else {
                            let stride = fb.stride();
                            let mut dst_off = fb.offset(rect.x, rect.y);
                            let pixels = fb.pixels_mut();
                            for src_row in self.arena[start..start + total].chunks_exact(row_len) {
                                pixels[dst_off..dst_off + row_len].copy_from_slice(src_row);
                                dst_off += stride;
                            }
                        }
                    }
                    applied.damage.push(rect);
                }
                Op::Zrle { rect, start, end } => {
                    apply_zrle(fb, rect, &self.arena[start..end])?;
                    applied.damage.push(rect);
                }
                Op::Copy { rect, src_x, src_y } => {
                    fb.copy_rect(src_x, src_y, &rect)?;
                    applied.damage.push(rect);
                }
                Op::Resize { width, height } => {
                    if (width, height) == (fb.width(), fb.height()) {
                        continue;
                    }
                    *fb = Framebuffer::new(width, height);
                    // Damage on the old surface cannot satisfy a refresh of the new one.
                    applied.damage.clear();
                    applied.resized = true;
                }
            }
        }
        Ok(applied)
    }
}

/// Drops the 4th padding byte from RGBX wire pixels into packed RGB8 output.
#[inline]
fn unpack_rgbx_to_rgb(src: &[u8], dst: &mut [u8]) {
    let (src_quads, src_rem) = src.as_chunks::<16>();
    let (dst_quads, dst_rem) = dst.as_chunks_mut::<12>();
    for (s, d) in src_quads.iter().zip(dst_quads.iter_mut()) {
        *d = [s[0], s[1], s[2], s[4], s[5], s[6], s[8], s[9], s[10], s[12], s[13], s[14]];
    }
    for (s, d) in src_rem.as_chunks::<WIRE_PIXEL>().0.iter().zip(dst_rem.as_chunks_mut::<BYTES_PER_PIXEL>().0.iter_mut()) {
        *d = [s[0], s[1], s[2]];
    }
}

async fn discard<R: AsyncRead + Unpin>(r: &mut R, len: u64) -> Void {
    let skipped = tokio::io::copy(&mut r.take(len), &mut tokio::io::sink()).await?;
    ensure!(skipped == len, "the connection closed mid-message");
    Ok(())
}

/// Lightweight copyable error used inside tight ZRLE tile loops so LLVM keeps hot loops
/// free of `anyhow::Error` drop glue; converted once at the tile boundary.
#[derive(Clone, Copy)]
enum ZrleErr {
    EndedEarly,
    PaletteOutOfRange,
    RunOverflow,
    InvalidSubencoding(u8),
}

impl ZrleErr {
    #[cold]
    fn into_anyhow(self) -> anyhow::Error {
        match self {
            Self::EndedEarly => anyhow::anyhow!("ZRLE tile data ended early"),
            Self::PaletteOutOfRange => anyhow::anyhow!("ZRLE palette index out of range"),
            Self::RunOverflow => anyhow::anyhow!("a ZRLE run overflows its tile"),
            Self::InvalidSubencoding(other) => anyhow::anyhow!("invalid ZRLE subencoding {other}"),
        }
    }
}

/// A cursor over inflated ZRLE data.
struct Bytes<'a> {
    data: &'a [u8],
}

impl<'a> Bytes<'a> {
    #[inline]
    fn take(&mut self, n: usize) -> Result<&'a [u8], ZrleErr> {
        if n > self.data.len() {
            return Err(ZrleErr::EndedEarly);
        }
        let (head, tail) = self.data.split_at(n);
        self.data = tail;
        Ok(head)
    }

    #[inline]
    fn u8(&mut self) -> Result<u8, ZrleErr> {
        let Some((&b, tail)) = self.data.split_first() else {
            return Err(ZrleErr::EndedEarly);
        };
        self.data = tail;
        Ok(b)
    }

    #[inline]
    fn cpixel(&mut self) -> Result<[u8; 3], ZrleErr> {
        let p = self.take(CPIXEL)?;
        Ok([p[0], p[1], p[2]])
    }

    #[inline]
    fn palette<const N: usize>(&mut self, size: usize) -> Result<[[u8; 3]; N], ZrleErr> {
        let raw = self.take(size * CPIXEL)?;
        let mut pal = [[0u8; 3]; N];
        for (dst, src) in pal[..size].iter_mut().zip(raw.as_chunks::<CPIXEL>().0) {
            *dst = *src;
        }
        Ok(pal)
    }

    /// A ZRLE run length: bytes summed until one is not 255, plus one.
    #[inline]
    fn run_length(&mut self) -> Result<usize, ZrleErr> {
        let b = self.u8()?;
        if b != 255 {
            return Ok(usize::from(b) + 1);
        }
        let mut len = 256;
        loop {
            let b = self.u8()?;
            len += usize::from(b);
            if b != 255 {
                return Ok(len);
            }
        }
    }
}

/// Copies a decoded contiguous `tile.width x tile.height` tile from `buf` into `fb`.
#[inline]
fn blit_tile(fb: &mut Framebuffer, tile: Rect, buf: &[[u8; 3]]) {
    let row_bytes = usize::from(tile.width) * BYTES_PER_PIXEL;
    let stride = fb.stride();
    let mut dst_off = fb.offset(tile.x, tile.y);
    let pixels = fb.pixels_mut();
    let src_bytes = buf.as_flattened();
    for src_row in src_bytes[..tile.area() * BYTES_PER_PIXEL].chunks_exact(row_bytes) {
        pixels[dst_off..dst_off + row_bytes].copy_from_slice(src_row);
        dst_off += stride;
    }
}

fn apply_zrle(fb: &mut Framebuffer, rect: Rect, data: &[u8]) -> Void {
    fb.check(&rect)?;
    let mut bytes = Bytes { data };
    let mut tile_buf = [[0u8; 3]; (TILE as usize) * (TILE as usize)];
    for ty in (0..rect.height).step_by(usize::from(TILE)) {
        for tx in (0..rect.width).step_by(usize::from(TILE)) {
            let tile = Rect::new(rect.x + tx, rect.y + ty, TILE.min(rect.width - tx), TILE.min(rect.height - ty));
            apply_tile(fb, tile, &mut bytes, &mut tile_buf).map_err(ZrleErr::into_anyhow)?;
        }
    }
    ensure!(bytes.data.is_empty(), "ZRLE rectangle has {} bytes left over", bytes.data.len());
    Ok(())
}

fn apply_tile_raw(fb: &mut Framebuffer, tile: Rect, bytes: &mut Bytes<'_>) -> Result<(), ZrleErr> {
    let row_bytes = usize::from(tile.width) * CPIXEL;
    let src = bytes.take(row_bytes * usize::from(tile.height))?;
    let stride = fb.stride();
    let mut dst_off = fb.offset(tile.x, tile.y);
    let pixels = fb.pixels_mut();
    for src_row in src.chunks_exact(row_bytes) {
        pixels[dst_off..dst_off + row_bytes].copy_from_slice(src_row);
        dst_off += stride;
    }
    Ok(())
}

fn apply_tile_packed_1bpp(fb: &mut Framebuffer, tile: Rect, bytes: &mut Bytes<'_>) -> Result<(), ZrleErr> {
    let pal = bytes.palette::<2>(2)?;
    let mut lut = [[0u8; 12]; 16];
    for (nibble, entry) in lut.iter_mut().enumerate() {
        let p0 = pal[(nibble >> 3) & 1];
        let p1 = pal[(nibble >> 2) & 1];
        let p2 = pal[(nibble >> 1) & 1];
        let p3 = pal[nibble & 1];
        *entry = [p0[0], p0[1], p0[2], p1[0], p1[1], p1[2], p2[0], p2[1], p2[2], p3[0], p3[1], p3[2]];
    }
    let width = usize::from(tile.width);
    let row_bytes = width.div_ceil(8);
    let full_bytes = width / 8;
    let rem_pixels = width % 8;
    let packed_all = bytes.take(row_bytes * usize::from(tile.height))?;
    let stride = fb.stride();
    let mut dst_off = fb.offset(tile.x, tile.y);
    let pixels = fb.pixels_mut();
    for packed in packed_all.chunks_exact(row_bytes) {
        let row_dst = &mut pixels[dst_off..dst_off + width * BYTES_PER_PIXEL];
        let (octets, tail) = row_dst.split_at_mut(full_bytes * 24);
        for (&b, dst) in packed[..full_bytes].iter().zip(octets.as_chunks_mut::<24>().0) {
            dst[..12].copy_from_slice(&lut[usize::from(b >> 4)]);
            dst[12..].copy_from_slice(&lut[usize::from(b & 0x0f)]);
        }
        if rem_pixels > 0 {
            let last = packed[full_bytes];
            for (i, dst) in tail.as_chunks_mut::<BYTES_PER_PIXEL>().0.iter_mut().enumerate() {
                *dst = pal[usize::from((last >> (7 - i)) & 1)];
            }
        }
        dst_off += stride;
    }
    Ok(())
}

fn apply_tile_packed_2bpp(fb: &mut Framebuffer, tile: Rect, pal_size: usize, bytes: &mut Bytes<'_>) -> Result<(), ZrleErr> {
    let pal = bytes.palette::<4>(pal_size)?;
    let width = usize::from(tile.width);
    let row_bytes = (width * 2).div_ceil(8);
    let full_bytes = width / 4;
    let rem_pixels = width % 4;
    let packed_all = bytes.take(row_bytes * usize::from(tile.height))?;
    let stride = fb.stride();
    let mut dst_off = fb.offset(tile.x, tile.y);
    let pixels = fb.pixels_mut();
    if pal_size == 4 {
        let mut lut = [[0u8; 6]; 16];
        for (nibble, entry) in lut.iter_mut().enumerate() {
            let p0 = pal[(nibble >> 2) & 3];
            let p1 = pal[nibble & 3];
            *entry = [p0[0], p0[1], p0[2], p1[0], p1[1], p1[2]];
        }
        for packed in packed_all.chunks_exact(row_bytes) {
            let row_dst = &mut pixels[dst_off..dst_off + width * BYTES_PER_PIXEL];
            let (quads, tail) = row_dst.split_at_mut(full_bytes * 12);
            for (&b, dst) in packed[..full_bytes].iter().zip(quads.as_chunks_mut::<12>().0) {
                dst[..6].copy_from_slice(&lut[usize::from(b >> 4)]);
                dst[6..].copy_from_slice(&lut[usize::from(b & 0x0f)]);
            }
            if rem_pixels > 0 {
                let last = packed[full_bytes];
                for (i, dst) in tail.as_chunks_mut::<BYTES_PER_PIXEL>().0.iter_mut().enumerate() {
                    *dst = pal[usize::from((last >> (6 - i * 2)) & 3)];
                }
            }
            dst_off += stride;
        }
        return Ok(());
    }
    for packed in packed_all.chunks_exact(row_bytes) {
        let row_dst = &mut pixels[dst_off..dst_off + width * BYTES_PER_PIXEL];
        let (quads, tail) = row_dst.split_at_mut(full_bytes * 12);
        for (&b, dst) in packed[..full_bytes].iter().zip(quads.as_chunks_mut::<12>().0) {
            let (i0, i1, i2, i3) = (usize::from(b >> 6), usize::from((b >> 4) & 3), usize::from((b >> 2) & 3), usize::from(b & 3));
            if i0 >= pal_size || i1 >= pal_size || i2 >= pal_size || i3 >= pal_size {
                return Err(ZrleErr::PaletteOutOfRange);
            }
            let (p0, p1, p2, p3) = (pal[i0], pal[i1], pal[i2], pal[i3]);
            *dst = [p0[0], p0[1], p0[2], p1[0], p1[1], p1[2], p2[0], p2[1], p2[2], p3[0], p3[1], p3[2]];
        }
        if rem_pixels > 0 {
            let last = packed[full_bytes];
            for (i, dst) in tail.as_chunks_mut::<BYTES_PER_PIXEL>().0.iter_mut().enumerate() {
                let idx = usize::from((last >> (6 - i * 2)) & 3);
                if idx >= pal_size {
                    return Err(ZrleErr::PaletteOutOfRange);
                }
                *dst = pal[idx];
            }
        }
        dst_off += stride;
    }
    Ok(())
}

fn apply_tile_packed_4bpp(fb: &mut Framebuffer, tile: Rect, pal_size: usize, bytes: &mut Bytes<'_>) -> Result<(), ZrleErr> {
    let pal = bytes.palette::<16>(pal_size)?;
    let width = usize::from(tile.width);
    let row_bytes = width.div_ceil(2);
    let pairs = width / 2;
    let has_odd = width % 2 != 0;
    let packed_all = bytes.take(row_bytes * usize::from(tile.height))?;
    let stride = fb.stride();
    let mut dst_off = fb.offset(tile.x, tile.y);
    let pixels = fb.pixels_mut();
    if pal_size == 16 && pairs * usize::from(tile.height) >= 512 {
        let mut lut = [[0u8; 6]; 256];
        for (hi, &p0) in pal.iter().enumerate() {
            for (lo, &p1) in pal.iter().enumerate() {
                lut[(hi << 4) | lo] = [p0[0], p0[1], p0[2], p1[0], p1[1], p1[2]];
            }
        }
        for packed in packed_all.chunks_exact(row_bytes) {
            let row_dst = &mut pixels[dst_off..dst_off + width * BYTES_PER_PIXEL];
            let (pair_dst, tail) = row_dst.split_at_mut(pairs * 6);
            for (&b, dst) in packed[..pairs].iter().zip(pair_dst.as_chunks_mut::<6>().0) {
                *dst = lut[usize::from(b)];
            }
            if has_odd {
                tail.copy_from_slice(&pal[usize::from(packed[pairs] >> 4)]);
            }
            dst_off += stride;
        }
        return Ok(());
    }
    for packed in packed_all.chunks_exact(row_bytes) {
        let row_dst = &mut pixels[dst_off..dst_off + width * BYTES_PER_PIXEL];
        let (pair_dst, tail) = row_dst.split_at_mut(pairs * 6);
        for (&b, dst) in packed[..pairs].iter().zip(pair_dst.as_chunks_mut::<6>().0) {
            let (hi, lo) = (usize::from(b >> 4), usize::from(b & 0x0f));
            if hi >= pal_size || lo >= pal_size {
                return Err(ZrleErr::PaletteOutOfRange);
            }
            let (p0, p1) = (pal[hi], pal[lo]);
            *dst = [p0[0], p0[1], p0[2], p1[0], p1[1], p1[2]];
        }
        if has_odd {
            let hi = usize::from(packed[pairs] >> 4);
            if hi >= pal_size {
                return Err(ZrleErr::PaletteOutOfRange);
            }
            tail.copy_from_slice(&pal[hi]);
        }
        dst_off += stride;
    }
    Ok(())
}

fn apply_tile_plain_rle(fb: &mut Framebuffer, tile: Rect, bytes: &mut Bytes<'_>, tile_buf: &mut [[u8; 3]]) -> Result<(), ZrleErr> {
    let area = tile.area();
    let dst = &mut tile_buf[..area];
    let mut pos = 0;
    while pos < area {
        let rgb = bytes.cpixel()?;
        let len = bytes.run_length()?;
        if len > area - pos {
            return Err(ZrleErr::RunOverflow);
        }
        if len == 1 {
            dst[pos] = rgb;
        } else {
            dst[pos..pos + len].fill(rgb);
        }
        pos += len;
    }
    blit_tile(fb, tile, dst);
    Ok(())
}

fn apply_tile_palette_rle(fb: &mut Framebuffer, tile: Rect, pal_size: usize, bytes: &mut Bytes<'_>, tile_buf: &mut [[u8; 3]]) -> Result<(), ZrleErr> {
    let palette = bytes.palette::<128>(pal_size)?;
    let area = tile.area();
    let dst = &mut tile_buf[..area];
    let mut pos = 0;
    while pos < area {
        let index = bytes.u8()?;
        let idx = usize::from(index & 0x7f);
        if idx >= pal_size {
            return Err(ZrleErr::PaletteOutOfRange);
        }
        let rgb = palette[idx];
        if index & 0x80 == 0 {
            dst[pos] = rgb;
            pos += 1;
        } else {
            let len = bytes.run_length()?;
            if len > area - pos {
                return Err(ZrleErr::RunOverflow);
            }
            dst[pos..pos + len].fill(rgb);
            pos += len;
        }
    }
    blit_tile(fb, tile, dst);
    Ok(())
}

fn apply_tile(fb: &mut Framebuffer, tile: Rect, bytes: &mut Bytes<'_>, tile_buf: &mut [[u8; 3]]) -> Result<(), ZrleErr> {
    let subencoding = bytes.u8()?;
    match subencoding {
        // Raw CPIXELs, already in storage order.
        0 => apply_tile_raw(fb, tile, bytes)?,
        // One colour (already bounds-checked by apply_zrle).
        1 => fb.fill_checked(tile, bytes.cpixel()?),
        // Packed palette: 1, 2 or 4 bits per index, each row padded to a whole byte.
        2 => apply_tile_packed_1bpp(fb, tile, bytes)?,
        3 | 4 => apply_tile_packed_2bpp(fb, tile, usize::from(subencoding), bytes)?,
        5..=16 => apply_tile_packed_4bpp(fb, tile, usize::from(subencoding), bytes)?,
        // Plain RLE: (CPIXEL, run length) pairs.
        128 => apply_tile_plain_rle(fb, tile, bytes, tile_buf)?,
        // Palette RLE: an index with the top bit set is followed by a run length.
        130..=255 => apply_tile_palette_rle(fb, tile, usize::from(subencoding - 128), bytes, tile_buf)?,
        other => return Err(ZrleErr::InvalidSubencoding(other)),
    }
    Ok(())
}

#[cfg(test)]
mod unit {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::io::Write as _;

    use flate2::{Compression, write::ZlibEncoder};
    use pretty_assertions::assert_eq;

    use super::*;

    /// A `FramebufferUpdate` message holding `rects` (header fields, then payload).
    fn update(rects: &[(Rect, i32, Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0, 0];
        out.extend_from_slice(&u16::try_from(rects.len()).unwrap().to_be_bytes());
        for (rect, encoding, payload) in rects {
            for v in [rect.x, rect.y, rect.width, rect.height] {
                out.extend_from_slice(&v.to_be_bytes());
            }
            out.extend_from_slice(&encoding.to_be_bytes());
            out.extend_from_slice(payload);
        }
        out
    }

    /// ZRLE payload: the length prefix, then `tiles` deflated with a sync flush, as servers send.
    fn zrle(encoder: &mut ZlibEncoder<Vec<u8>>, tiles: &[u8]) -> Vec<u8> {
        encoder.write_all(tiles).unwrap();
        encoder.flush().unwrap();
        let data = std::mem::take(encoder.get_mut());
        let mut out = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
        out.extend_from_slice(&data);
        out
    }

    async fn read_and_apply(reader: &mut MessageReader, fb: &mut Framebuffer, bytes: &[u8]) -> Res<Applied> {
        let mut input = bytes;
        assert_eq!(reader.read(&mut input, (fb.width(), fb.height())).await?, ServerMessage::FramebufferUpdate);
        assert!(input.is_empty(), "{} bytes unread", input.len());
        reader.apply(fb)
    }

    fn pixel(fb: &Framebuffer, x: usize, y: usize) -> [u8; 3] {
        let i = (y * usize::from(fb.width()) + x) * 3;
        fb.pixels()[i..i + 3].try_into().unwrap()
    }

    #[tokio::test]
    async fn raw_drops_the_padding_byte() {
        let mut fb = Framebuffer::new(3, 2);
        let payload = [[1, 2, 3, 0], [4, 5, 6, 0]].concat();
        let applied = read_and_apply(&mut MessageReader::new(), &mut fb, &update(&[(Rect::new(1, 1, 2, 1), encoding::RAW, payload)]))
            .await
            .unwrap();
        assert_eq!(pixel(&fb, 1, 1), [1, 2, 3]);
        assert_eq!(pixel(&fb, 2, 1), [4, 5, 6]);
        assert_eq!(pixel(&fb, 0, 1), [0, 0, 0]);
        assert_eq!(applied.damage, [Rect::new(1, 1, 2, 1)]);
    }

    #[tokio::test]
    async fn copy_rect_moves_pixels() {
        let mut fb = Framebuffer::new(4, 1);
        fb.fill(&Rect::new(0, 0, 1, 1), [9, 9, 9]).unwrap();
        read_and_apply(&mut MessageReader::new(), &mut fb, &update(&[(Rect::new(3, 0, 1, 1), encoding::COPY_RECT, vec![0, 0, 0, 0])]))
            .await
            .unwrap();
        assert_eq!(pixel(&fb, 3, 0), [9, 9, 9]);
    }

    #[tokio::test]
    async fn desktop_size_resizes_and_bounds_later_rectangles() {
        let mut fb = Framebuffer::new(2, 2);
        let bytes = update(&[(Rect::new(0, 0, 8, 4), encoding::DESKTOP_SIZE, vec![]), (Rect::new(7, 3, 1, 1), encoding::RAW, vec![1, 2, 3, 0])]);
        let applied = read_and_apply(&mut MessageReader::new(), &mut fb, &bytes).await.unwrap();
        assert!(applied.resized);
        assert_eq!((fb.width(), fb.height()), (8, 4));
        assert_eq!(pixel(&fb, 7, 3), [1, 2, 3]);
    }

    #[tokio::test]
    async fn extended_desktop_size_resizes_on_a_server_change() {
        let mut fb = Framebuffer::new(2, 2);
        let screens = [vec![1, 0, 0, 0], vec![0; 16]].concat();
        let applied = read_and_apply(&mut MessageReader::new(), &mut fb, &update(&[(Rect::new(0, 0, 5, 6), encoding::EXTENDED_DESKTOP_SIZE, screens)]))
            .await
            .unwrap();
        assert!(applied.resized);
        assert_eq!((fb.width(), fb.height()), (5, 6));
    }

    #[tokio::test]
    async fn last_rect_ends_an_open_ended_update() {
        let mut fb = Framebuffer::new(1, 1);
        let mut bytes = update(&[(Rect::new(0, 0, 1, 1), encoding::RAW, vec![7, 7, 7, 0]), (Rect::default(), encoding::LAST_RECT, vec![])]);
        bytes[2..4].copy_from_slice(&[0xff, 0xff]);
        read_and_apply(&mut MessageReader::new(), &mut fb, &bytes).await.unwrap();
        assert_eq!(pixel(&fb, 0, 0), [7, 7, 7]);
    }

    #[tokio::test]
    async fn rejects_rectangles_outside_the_desktop() {
        let mut fb = Framebuffer::new(2, 2);
        let error = read_and_apply(&mut MessageReader::new(), &mut fb, &update(&[(Rect::new(1, 1, 2, 2), encoding::RAW, vec![0; 16])]))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("outside"), "{error:#}");
    }

    #[tokio::test]
    async fn zrle_decodes_every_subencoding() {
        // One 70x2 rectangle is two tiles: 64x2 then 6x2. The first tile is solid; the second
        // walks through the other subencodings across successive updates on one zlib stream.
        let (red, green, blue) = ([255, 0, 0], [0, 255, 0], [0, 0, 255]);
        let mut fb = Framebuffer::new(70, 2);
        let mut reader = MessageReader::new();
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        let rect = Rect::new(0, 0, 70, 2);
        let solid_first = [&[1][..], &red].concat();

        // Raw tile.
        let raw: Vec<u8> = (0..12).flat_map(|i| [i, i, i]).collect();
        let tiles = [solid_first.clone(), vec![0], raw].concat();
        read_and_apply(&mut reader, &mut fb, &update(&[(rect, encoding::ZRLE, zrle(&mut encoder, &tiles))])).await.unwrap();
        assert_eq!(pixel(&fb, 0, 0), red);
        assert_eq!(pixel(&fb, 63, 1), red);
        assert_eq!(pixel(&fb, 64, 0), [0, 0, 0]);
        assert_eq!(pixel(&fb, 69, 1), [11, 11, 11]);

        // Packed palette of 2 (1 bit per pixel): rows 0b101010.. and 0b010101..
        let tiles = [solid_first.clone(), vec![2], green.to_vec(), blue.to_vec(), vec![0b1010_1000, 0b0101_0100]].concat();
        read_and_apply(&mut reader, &mut fb, &update(&[(rect, encoding::ZRLE, zrle(&mut encoder, &tiles))])).await.unwrap();
        assert_eq!([pixel(&fb, 64, 0), pixel(&fb, 65, 0), pixel(&fb, 69, 0)], [blue, green, green]);
        assert_eq!([pixel(&fb, 64, 1), pixel(&fb, 65, 1), pixel(&fb, 69, 1)], [green, blue, blue]);

        // Packed palette of 5 (4 bits per pixel).
        let palette5: Vec<u8> = [red, green, blue, [1, 1, 1], [2, 2, 2]].iter().flat_map(|c| *c).collect();
        let tiles = [solid_first.clone(), vec![5], palette5, vec![0x01, 0x23, 0x40, 0x43, 0x21, 0x00]].concat();
        read_and_apply(&mut reader, &mut fb, &update(&[(rect, encoding::ZRLE, zrle(&mut encoder, &tiles))])).await.unwrap();
        assert_eq!([pixel(&fb, 64, 0), pixel(&fb, 67, 0), pixel(&fb, 68, 0), pixel(&fb, 64, 1)], [red, [1, 1, 1], [2, 2, 2], [2, 2, 2]]);

        // Plain RLE: 5 green, then 7 blue (a run that wraps onto the second row).
        let tiles = [solid_first.clone(), vec![128], green.to_vec(), vec![4], blue.to_vec(), vec![6]].concat();
        read_and_apply(&mut reader, &mut fb, &update(&[(rect, encoding::ZRLE, zrle(&mut encoder, &tiles))])).await.unwrap();
        assert_eq!([pixel(&fb, 68, 0), pixel(&fb, 69, 0), pixel(&fb, 64, 1)], [green, blue, blue]);

        // Palette RLE: one red, then a run of 11 green.
        let tiles = [solid_first, vec![130], red.to_vec(), green.to_vec(), vec![0x00, 0x81, 10]].concat();
        read_and_apply(&mut reader, &mut fb, &update(&[(rect, encoding::ZRLE, zrle(&mut encoder, &tiles))])).await.unwrap();
        assert_eq!([pixel(&fb, 64, 0), pixel(&fb, 65, 0), pixel(&fb, 69, 1)], [red, green, green]);
    }

    #[tokio::test]
    async fn zrle_long_runs_sum_their_length_bytes() {
        // A 64x8 tile (512 pixels) as one plain-RLE run: 1 + 255 + 255 + 1 = 512.
        let mut fb = Framebuffer::new(64, 8);
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        let tiles = [vec![128], [4, 5, 6].to_vec(), vec![255, 255, 1]].concat();
        let bytes = update(&[(fb.bounds(), encoding::ZRLE, zrle(&mut encoder, &tiles))]);
        read_and_apply(&mut MessageReader::new(), &mut fb, &bytes).await.unwrap();
        assert!(fb.pixels().as_chunks::<3>().0.iter().all(|p| *p == [4, 5, 6]));
    }

    #[tokio::test]
    async fn zrle_rejects_a_run_that_overflows_its_tile() {
        let mut fb = Framebuffer::new(2, 2);
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        let tiles = [vec![128], [1, 1, 1].to_vec(), vec![4]].concat();
        let bytes = update(&[(fb.bounds(), encoding::ZRLE, zrle(&mut encoder, &tiles))]);
        assert!(read_and_apply(&mut MessageReader::new(), &mut fb, &bytes).await.is_err());
    }

    #[tokio::test]
    async fn skips_bell_colour_map_and_clipboard() {
        let mut reader = MessageReader::new();
        let bytes = [vec![2], vec![1, 0, 0, 0, 0, 1], vec![0; 6], vec![3, 0, 0, 0, 0, 0, 0, 2, b'h', b'i']].concat();
        let mut input = &bytes[..];
        assert_eq!(reader.read(&mut input, (1, 1)).await.unwrap(), ServerMessage::Bell);
        assert_eq!(reader.read(&mut input, (1, 1)).await.unwrap(), ServerMessage::SetColourMapEntries);
        assert_eq!(reader.read(&mut input, (1, 1)).await.unwrap(), ServerMessage::ServerCutText);
        assert_eq!(input, b"");
    }

    #[tokio::test]
    async fn zrle_packed_palettes_handle_odd_edge_widths_and_ignore_padding_bits() {
        // Width 67 = 64-px full tile + 3-px odd edge tile (tests 1bpp, 2bpp, 4bpp LUT & tails).
        let mut fb = Framebuffer::new(67, 65);
        let mut reader = MessageReader::new();
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        let rect = fb.bounds();
        let c: [[u8; 3]; 16] = std::array::from_fn(|i| {
            let v = u8::try_from(i * 15).unwrap();
            [v, 255 - v, v.wrapping_add(7)]
        });

        // 1bpp (subencoding 2): alternating pattern on 64x64, edge 3px with 1s in padding bits.
        let mut tiles = Vec::new();
        for &(tw, th) in &[(64usize, 64usize), (3, 64), (64, 1), (3, 1)] {
            tiles.push(2);
            tiles.extend_from_slice(&c[0]);
            tiles.extend_from_slice(&c[1]);
            for _ in 0..th {
                if tw == 64 {
                    tiles.extend_from_slice(&[0b1010_0101; 8]);
                } else {
                    // Pixels: 1, 0, 1; trailing 5 padding bits set to 1.
                    tiles.push(0b1011_1111);
                }
            }
        }
        read_and_apply(&mut reader, &mut fb, &update(&[(rect, encoding::ZRLE, zrle(&mut encoder, &tiles))])).await.unwrap();
        assert_eq!([pixel(&fb, 0, 0), pixel(&fb, 1, 0), pixel(&fb, 4, 0), pixel(&fb, 63, 63)], [c[1], c[0], c[0], c[1]]);
        assert_eq!([pixel(&fb, 64, 0), pixel(&fb, 65, 0), pixel(&fb, 66, 64)], [c[1], c[0], c[1]]);

        // 2bpp full 4-colour palette (LUT path) and 3-colour palette (checked path with padding bits).
        for pal_size in [4u8, 3u8] {
            let mut tiles = Vec::new();
            for &(tw, th) in &[(64usize, 64usize), (3, 64), (64, 1), (3, 1)] {
                tiles.push(pal_size);
                for color in c.iter().take(usize::from(pal_size)) {
                    tiles.extend_from_slice(color);
                }
                for _ in 0..th {
                    if tw == 64 {
                        // Indices: 0, 1, 2, (3 or 0)
                        let b = if pal_size == 4 { 0b00_01_10_11 } else { 0b00_01_10_00 };
                        tiles.extend_from_slice(&[b; 16]);
                    } else {
                        // Pixels: 2, 1, 0; low 2 padding bits set to 11 (must be ignored even when pal_size == 3).
                        tiles.push(0b10_01_00_11);
                    }
                }
            }
            read_and_apply(&mut reader, &mut fb, &update(&[(rect, encoding::ZRLE, zrle(&mut encoder, &tiles))])).await.unwrap();
            assert_eq!([pixel(&fb, 0, 0), pixel(&fb, 1, 0), pixel(&fb, 2, 0)], [c[0], c[1], c[2]]);
            assert_eq!(pixel(&fb, 3, 0), if pal_size == 4 { c[3] } else { c[0] });
            assert_eq!([pixel(&fb, 64, 64), pixel(&fb, 65, 64), pixel(&fb, 66, 64)], [c[2], c[1], c[0]]);
        }

        // 4bpp full 16-colour palette (256-entry LUT on 64x64 + direct tail on 3px edge with 0xf padding nibble).
        let mut tiles = Vec::new();
        for &(tw, th) in &[(64usize, 64usize), (3, 64), (64, 1), (3, 1)] {
            tiles.push(16);
            for color in &c {
                tiles.extend_from_slice(color);
            }
            for _ in 0..th {
                if tw == 64 {
                    tiles.extend_from_slice(&[0x3e; 32]);
                } else {
                    // Pixels: 1, 12, 9; low nibble of second byte is padding (0xf).
                    tiles.extend_from_slice(&[0x1c, 0x9f]);
                }
            }
        }
        read_and_apply(&mut reader, &mut fb, &update(&[(rect, encoding::ZRLE, zrle(&mut encoder, &tiles))])).await.unwrap();
        assert_eq!([pixel(&fb, 0, 0), pixel(&fb, 1, 0), pixel(&fb, 62, 63), pixel(&fb, 63, 63)], [c[3], c[14], c[3], c[14]]);
        assert_eq!([pixel(&fb, 64, 0), pixel(&fb, 65, 0), pixel(&fb, 66, 64)], [c[1], c[12], c[9]]);
    }

    #[tokio::test]
    async fn zrle_rejects_out_of_range_palette_indices() {
        for (width, height, tiles) in [
            // 2bpp pal_size=3 with index 3 in full byte
            (4u16, 4u16, vec![3, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0b00_01_10_11, 0, 0, 0]),
            // 2bpp pal_size=3 with index 3 in trailing partial byte
            (3u16, 4u16, vec![3, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0b00_01_11_00, 0, 0, 0]),
            // 4bpp pal_size=5 with index 5 in low nibble
            (4u16, 4u16, vec![5, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 0, 0, 5, 0, 0, 0x05, 0, 0, 0, 0, 0, 0, 0]),
            // 4bpp pal_size=5 with index 6 in odd trailing pixel
            (3u16, 4u16, vec![5, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 0, 0, 5, 0, 0, 0x01, 0x60, 0, 0, 0, 0, 0, 0]),
            // Palette RLE pal_size=2 with index 2
            (4u16, 4u16, vec![130, 1, 0, 0, 2, 0, 0, 2]),
        ] {
            let mut fb = Framebuffer::new(width, height);
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            let bounds = fb.bounds();
            let bytes = update(&[(bounds, encoding::ZRLE, zrle(&mut encoder, &tiles))]);
            let err = read_and_apply(&mut MessageReader::new(), &mut fb, &bytes).await.unwrap_err();
            assert!(err.to_string().contains("palette index out of range"), "{err:#}");
        }
    }

    #[tokio::test]
    async fn streams_large_zrle_and_raw_rectangles_across_wire_chunks() {
        // 512x256 raw-tiled ZRLE with pseudo-random bytes exceeds WIRE_CHUNK (256 KiB) compressed.
        let (w, h) = (512u16, 256u16);
        let mut expected = Framebuffer::new(w, h);
        let mut tiles = Vec::new();
        let mut rng: u32 = 0x9e37_79b9;
        for ty in (0..h).step_by(64) {
            for tx in (0..w).step_by(64) {
                tiles.push(0);
                for y in ty..ty + 64 {
                    for x in tx..tx + 64 {
                        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        let rgb = [u8::try_from(rng & 0xff).unwrap(), u8::try_from((rng >> 8) & 0xff).unwrap(), u8::try_from((rng >> 16) & 0xff).unwrap()];
                        tiles.extend_from_slice(&rgb);
                        expected.fill(&Rect::new(x, y, 1, 1), rgb).unwrap();
                    }
                }
            }
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        let zrle_payload = zrle(&mut encoder, &tiles);
        assert!(zrle_payload.len() > WIRE_CHUNK, "fixture must span multiple WIRE_CHUNK reads");

        let mut reader = MessageReader::new();
        let mut fb = Framebuffer::new(w, h);
        let bounds = fb.bounds();
        read_and_apply(&mut reader, &mut fb, &update(&[(bounds, encoding::ZRLE, zrle_payload)])).await.unwrap();
        assert_eq!(fb.pixels(), expected.pixels());
        assert!(reader.wire.len() <= WIRE_CHUNK, "streaming ZRLE keeps wire buffer bounded");

        // Multi-chunk RAW (> 256 KiB on wire: 512 * 256 * 4 = 512 KiB) + zero-size RAW rect.
        let mut raw_payload = Vec::with_capacity(usize::from(w) * usize::from(h) * 4);
        for p in expected.pixels().as_chunks::<3>().0 {
            raw_payload.extend_from_slice(&[p[0], p[1], p[2], 0xaa]);
        }
        let mut fb_raw = Framebuffer::new(w, h);
        let msg = update(&[
            (Rect::new(10, 10, 0, 10), encoding::RAW, vec![]),
            (fb_raw.bounds(), encoding::RAW, raw_payload),
        ]);
        read_and_apply(&mut reader, &mut fb_raw, &msg).await.unwrap();
        assert_eq!(fb_raw.pixels(), expected.pixels());
        assert!(reader.wire.len() <= WIRE_CHUNK);
    }

    #[tokio::test]
    async fn truncated_zrle_or_raw_stream_fails_cleanly() {
        let fb = Framebuffer::new(64, 64);
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        let tiles = [vec![1], vec![9, 8, 7]].concat();
        let mut bytes = update(&[(fb.bounds(), encoding::ZRLE, zrle(&mut encoder, &tiles))]);
        bytes.truncate(bytes.len() - 3);
        let mut input = &bytes[..];
        assert!(MessageReader::new().read(&mut input, (64, 64)).await.is_err());

        let mut raw = update(&[(fb.bounds(), encoding::RAW, vec![1; 64 * 64 * 4])]);
        raw.truncate(raw.len() - 100);
        let mut input = &raw[..];
        assert!(MessageReader::new().read(&mut input, (64, 64)).await.is_err());
    }
}
