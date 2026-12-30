//! macOS can keep freed multi-megabyte malloc regions charged to the process.
//! Anonymous mappings return those pages on drop. Keep small buffers on the heap.
use std::ops::{Deref, DerefMut};

use memmap2::MmapMut;

#[derive(Debug)]
pub(crate) enum Storage {
    Heap(Vec<u8>),
    Mapped(MmapMut),
}

impl Storage {
    pub(crate) fn new(len: usize) -> Self {
        if len >= 1024 * 1024 && let Ok(map) = MmapMut::map_anon(len) {
            return Self::Mapped(map);
        }
        Self::Heap(vec![0; len])
    }

    /// Preserve just the initialized prefix when the decoder needs more room.
    pub(crate) fn ensure_space(&mut self, used: usize, additional: usize) {
        if additional > self.len() - used {
            let mut next = Self::new((used + additional).max(self.len() * 2));
            next[..used].copy_from_slice(&self[..used]);
            *self = next;
        }
    }
}

impl Deref for Storage {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Heap(bytes) => bytes,
            Self::Mapped(map) => map,
        }
    }
}

impl DerefMut for Storage {
    fn deref_mut(&mut self) -> &mut [u8] {
        match self {
            Self::Heap(bytes) => bytes,
            Self::Mapped(map) => map,
        }
    }
}

impl Default for Storage {
    fn default() -> Self {
        Self::Heap(Vec::new())
    }
}

impl Clone for Storage {
    fn clone(&self) -> Self {
        let mut copy = Self::new(self.len());
        copy.copy_from_slice(self);
        copy
    }
}

impl PartialEq for Storage {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Storage {}
