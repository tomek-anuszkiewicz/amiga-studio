use super::{MAX_FRAME_HEIGHT, MAX_FRAME_WIDTH};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::sync::Arc;

/// The writer owns each row up to its recorded prefix. The previous picture
/// supplies the remaining samples until the beam reaches them.
#[derive(Debug)]
pub struct Raster {
    drawing: Box<[u32]>,
    previous: Option<Arc<Box<[u32]>>>,
    prefixes: [u16; MAX_FRAME_HEIGHT],
}

impl From<Vec<u32>> for Raster {
    fn from(drawing: Vec<u32>) -> Self {
        Self {
            drawing: drawing.into_boxed_slice(),
            previous: None,
            prefixes: [0; MAX_FRAME_HEIGHT],
        }
    }
}

impl Raster {
    pub(super) fn len(&self) -> usize {
        self.drawing.len()
    }

    #[inline]
    pub(super) fn write(&mut self, row: usize, first: usize, end: usize) -> &mut [u32] {
        let start = row * MAX_FRAME_WIDTH;
        if let Some(previous) = &self.previous {
            let prefix = usize::from(self.prefixes[row]);
            if first > prefix {
                self.drawing[start + prefix..start + first]
                    .copy_from_slice(&previous[start + prefix..start + first]);
            }
            self.prefixes[row] = self.prefixes[row].max(end as u16);
        }
        &mut self.drawing[start + first..start + end]
    }

    pub(super) fn pixel(&self, x: usize, y: usize) -> u32 {
        let offset = y * MAX_FRAME_WIDTH + x;
        if let Some(previous) = &self.previous {
            if x >= usize::from(self.prefixes[y]) {
                return previous[offset];
            }
        }
        self.drawing[offset]
    }

    pub(super) fn image(&self, len: usize) -> Cow<'_, [u32]> {
        let Some(previous) = &self.previous else {
            return Cow::Borrowed(&self.drawing[..len]);
        };
        let rows = &self.prefixes[..len / MAX_FRAME_WIDTH];
        if rows.iter().all(|prefix| *prefix == 0) {
            return Cow::Borrowed(&previous[..len]);
        }
        if rows
            .iter()
            .all(|prefix| usize::from(*prefix) == MAX_FRAME_WIDTH)
        {
            return Cow::Borrowed(&self.drawing[..len]);
        }
        let mut image = Vec::with_capacity(len);
        for (row, &prefix) in rows.iter().enumerate() {
            let start = row * MAX_FRAME_WIDTH;
            let split = start + usize::from(prefix);
            image.extend_from_slice(&self.drawing[start..split]);
            image.extend_from_slice(&previous[split..start + MAX_FRAME_WIDTH]);
        }
        Cow::Owned(image)
    }

    pub(super) fn resolve(&mut self) -> &mut [u32] {
        if let Some(previous) = self.previous.take() {
            for (row, &prefix) in self.prefixes.iter().enumerate() {
                if usize::from(prefix) != MAX_FRAME_WIDTH {
                    let end = (row + 1) * MAX_FRAME_WIDTH;
                    let start = row * MAX_FRAME_WIDTH + usize::from(prefix);
                    self.drawing[start..end].copy_from_slice(&previous[start..end]);
                }
            }
        }
        &mut self.drawing
    }

    /// Converts a snapshot to its full flat pixel storage, including unused rows.
    pub fn into_vec(mut self) -> Vec<u32> {
        self.resolve();
        self.drawing.into_vec()
    }

    pub(super) fn clear(&mut self, color: u32) {
        self.previous = None;
        self.drawing.fill(color);
    }

    pub(super) fn rotate(
        &mut self,
        spare: &mut Arc<Box<[u32]>>,
        height: usize,
        tail_matches: bool,
    ) -> bool {
        let Some(replacement) = Arc::get_mut(spare) else {
            return false;
        };
        if replacement.len() != super::FRAME_BUFFER_CAPACITY
            || replacement.len() != self.drawing.len()
        {
            return false;
        }
        self.resolve();
        let drawing = &mut self.drawing;
        let visible = height * MAX_FRAME_WIDTH;
        if !tail_matches {
            replacement[visible..].copy_from_slice(&drawing[visible..]);
        }
        std::mem::swap(replacement, drawing);
        self.previous = Some(Arc::clone(spare));
        self.prefixes[..height].fill(0);
        // Both allocations carry the exact unused NTSC capacity.
        self.prefixes[height..].fill(MAX_FRAME_WIDTH as u16);
        true
    }
}

impl Clone for Raster {
    fn clone(&self) -> Self {
        self.image(self.len()).into_owned().into()
    }
}
impl PartialEq for Raster {
    fn eq(&self, other: &Self) -> bool {
        self.image(self.len()) == other.image(other.len())
    }
}
impl Eq for Raster {}
impl Serialize for Raster {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.image(self.len()).serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for Raster {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<u32>::deserialize(deserializer).map(Self::from)
    }
}
