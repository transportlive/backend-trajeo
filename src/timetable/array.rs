//! The arrays of a timetable: in the memory of the process while it is built,
//! read in place from the file once it is finished.
//!
//! The pages of a file cost nothing that the kernel cannot take back. All the
//! `unsafe` of the timetable is here, behind types that keep the file mapped for
//! as long as anything looks at it.

use std::fs::File;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::Arc;

use bytemuck::Pod;
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

/// A whole file, read only. The caller must know that nobody writes in it: ours
/// are replaced by a rename, which leaves this one as it was until it is dropped.
pub(super) struct Map {
    start: NonNull<u8>,
    length: usize,
}

#[expect(unsafe_code, reason = "memory that nobody writes can be read by any thread")]
// SAFETY: the pages are read only for their whole life, and `Map` has no cell.
unsafe impl Send for Map {}
#[expect(unsafe_code, reason = "memory that nobody writes can be read by any thread")]
// SAFETY: as above.
unsafe impl Sync for Map {}

impl Map {
    /// An empty file is refused by the kernel.
    #[expect(unsafe_code, reason = "no safe way to read a file in place")]
    pub fn open(file: &File) -> std::io::Result<Self> {
        let length = usize::try_from(file.metadata()?.len()).map_err(std::io::Error::other)?;
        // SAFETY: the kernel chooses the place, so nothing else is there.
        let start = unsafe {
            let nowhere = std::ptr::null_mut();
            mmap(nowhere, length, ProtFlags::READ, MapFlags::PRIVATE, file, 0)?
        };
        let start = NonNull::new(start.cast()).ok_or(std::io::ErrorKind::OutOfMemory)?;
        Ok(Self { start, length })
    }
}

impl Deref for Map {
    type Target = [u8];

    #[expect(unsafe_code, reason = "a view of the mapped pages")]
    fn deref(&self) -> &[u8] {
        // SAFETY: `length` bytes are mapped at `start` until `drop`, and any byte is
        // a valid `u8`. The files are never written nor cut in place.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.length) }
    }
}

impl Drop for Map {
    #[expect(unsafe_code, reason = "gives the pages back")]
    fn drop(&mut self) {
        // SAFETY: mapped by `open`; every view borrows `self` or holds the `Arc`.
        let _ = unsafe { munmap(self.start.as_ptr().cast(), self.length) };
    }
}

enum Storage<T: 'static> {
    Owned(Vec<T>),
    /// The slice lives in the map, which is dropped with or after it.
    Mapped {
        values: &'static [T],
        _map: Arc<Map>,
    },
}

/// Reads like a slice. The first change of a mapped one copies it.
pub struct Array<T: 'static>(Storage<T>);

impl<T: Pod> Array<T> {
    /// `None` when the bytes from `start` on do not hold `length` aligned values.
    #[expect(unsafe_code, reason = "a slice kept next to what holds it")]
    pub(super) fn mapped(map: &Arc<Map>, start: usize, length: usize) -> Option<Self> {
        let end = length.checked_mul(size_of::<T>())?.checked_add(start)?;
        let values: &[T] = bytemuck::try_cast_slice(map.get(start..end)?).ok()?;
        // SAFETY: the pages stay where they are until the last `Arc` is dropped,
        // and one is kept with the slice, which never leaves without a borrow of
        // `self`: see `deref`.
        let values = unsafe { std::slice::from_raw_parts(values.as_ptr(), values.len()) };
        Some(Self(Storage::Mapped { values, _map: map.clone() }))
    }
}

impl<T: Clone> Array<T> {
    pub fn as_vec(&mut self) -> &mut Vec<T> {
        if let Storage::Mapped { values, .. } = &self.0 {
            self.0 = Storage::Owned(values.to_vec());
        }
        match &mut self.0 {
            Storage::Owned(list) => list,
            Storage::Mapped { .. } => unreachable!("copied above"),
        }
    }

    pub fn push(&mut self, value: T) {
        self.as_vec().push(value);
    }

    pub fn truncate(&mut self, length: usize) {
        self.as_vec().truncate(length);
    }
}

impl<T> Deref for Array<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match &self.0 {
            Storage::Owned(list) => list,
            Storage::Mapped { values, .. } => values,
        }
    }
}

impl<T: Clone> DerefMut for Array<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_vec()
    }
}

impl<T> Default for Array<T> {
    fn default() -> Self {
        Self(Storage::Owned(Vec::new()))
    }
}

impl<T> From<Vec<T>> for Array<T> {
    fn from(list: Vec<T>) -> Self {
        Self(Storage::Owned(list))
    }
}

impl<T: Clone> Extend<T> for Array<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, values: I) {
        self.as_vec().extend(values);
    }
}

impl<'a, T: Copy> Extend<&'a T> for Array<T> {
    fn extend<I: IntoIterator<Item = &'a T>>(&mut self, values: I) {
        self.as_vec().extend(values);
    }
}

impl<'a, T> IntoIterator for &'a Array<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: PartialEq> PartialEq for Array<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Array<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(bytes: &[u8]) -> Arc<Map> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        std::fs::write(&path, bytes).unwrap();
        // The folder goes away at once: the pages stay.
        Arc::new(Map::open(&File::open(path).unwrap()).unwrap())
    }

    #[test]
    fn a_mapped_array_outlives_its_file_and_is_copied_to_change() {
        let map = map(&[1, 0, 0, 0, 2, 0, 0, 0, 3]);
        let mut array: Array<u32> = Array::mapped(&map, 0, 2).unwrap();
        let other: Array<u8> = Array::mapped(&map, 8, 1).unwrap();
        drop(map);
        assert_eq!((&array[..], &other[..]), (&[1, 2][..], &[3][..]));
        array.push(9);
        array[0] = 7;
        assert_eq!(&array[..], [7, 2, 9]);
        drop(array);
        assert_eq!(&other[..], [3]);
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let map = map(&[0; 16]);
        assert!(Array::<u32>::mapped(&map, 0, 4).is_some());
        assert!(Array::<u32>::mapped(&map, 0, 5).is_none(), "too long");
        assert!(Array::<u32>::mapped(&map, 2, 1).is_none(), "not aligned");
        assert!(Array::<u32>::mapped(&map, 8, usize::MAX).is_none());
        assert!(Array::<u32>::mapped(&map, 20, 0).is_none());
    }
}
