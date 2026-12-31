//! Keep the existing fbdev mode. Map just the visible rows (including pitch),
//! not the driver's virtual pages. Never borrow the externally shared pixels
//! as a Rust slice: only copy between the mapping and private buffers.
use std::fs::File;
use std::io::{self, Error};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::ptr::NonNull;

pub(super) struct Framebuffer {
    pub(super) file: File,
    mapping: Option<NonNull<u8>>,
    len: usize,
    #[cfg(feature = "development")]
    pub(super) transferred: u64,
}

// SAFETY: the mapping belongs to the process. Only the owner uses or unmaps it,
// and no references into it escape when capture hands it to the supervisor.
unsafe impl Send for Framebuffer {}

impl Framebuffer {
    pub(super) fn new(file: File, len: usize) -> Self {
        // SAFETY: Mode checks len against smem_len. Offset zero is page
        // aligned and the file and mapping are owned until Drop.
        let address = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        let mapping = if address == libc::MAP_FAILED {
            diagnostic!(
                "Framebuffer mapping unavailable; using file I/O: {}",
                Error::last_os_error()
            );
            None
        } else {
            NonNull::new(address.cast())
        };
        Self {
            file,
            mapping,
            len,
            #[cfg(feature = "development")]
            transferred: 0,
        }
    }

    pub(super) fn mapped(&self) -> bool {
        self.mapping.is_some()
    }

    #[cfg(test)]
    pub(super) fn snapshot(&self) -> io::Result<Vec<u8>> {
        let mut saved = vec![0; self.len];
        self.snapshot_into(&mut saved)?;
        Ok(saved)
    }

    pub(super) fn snapshot_into(&self, saved: &mut [u8]) -> io::Result<()> {
        if saved.len() != self.len {
            return Err(Error::other("framebuffer snapshot buffer length mismatch"));
        }
        if let Some(ptr) = self.mapping {
            // SAFETY: the mapped span and the private buffer have equal length
            // and cannot overlap.
            unsafe {
                std::ptr::copy_nonoverlapping(ptr.as_ptr(), saved.as_mut_ptr(), self.len);
            }
            Ok(())
        } else {
            self.file.read_exact_at(saved, 0)
        }
    }

    pub(super) fn write(&mut self, offset: usize, bytes: &[u8]) -> io::Result<()> {
        if offset > self.len || bytes.len() > self.len - offset {
            return Err(Error::other("framebuffer write outside visible rows"));
        }
        if let Some(ptr) = self.mapping {
            // SAFETY: bounds checked above; source is never part of the map.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    ptr.as_ptr().add(offset),
                    bytes.len(),
                );
            }
        } else {
            self.file.write_all_at(bytes, offset as u64)?;
        }
        #[cfg(feature = "development")]
        {
            self.transferred += bytes.len() as u64;
        }
        Ok(())
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        if let Some(ptr) = self.mapping {
            // SAFETY: unique owner, original mmap address and length.
            unsafe {
                libc::munmap(ptr.as_ptr().cast(), self.len);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_and_file_transfers_restore_exact_pixels_without_touching_extra_pages() {
        let path = std::env::temp_dir().join(format!("ink-fb-{}", std::process::id()));
        let file = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        let original: Vec<_> = (0..=255).cycle().take(12288).collect();
        file.write_all_at(&original, 0).unwrap();
        let mut mapped = Framebuffer::new(file.try_clone().unwrap(), 8192);
        assert!(mapped.mapping.is_some());
        let mut fallback = Framebuffer {
            file: file.try_clone().unwrap(),
            mapping: None,
            len: 8192,
            #[cfg(feature = "development")]
            transferred: 0,
        };
        for fb in [&mut mapped, &mut fallback] {
            let saved = fb.snapshot().unwrap();
            assert_eq!(saved, original[..8192]);
            assert!(fb.snapshot_into(&mut [0; 8191]).is_err());
            fb.write(4096, &[255; 4096]).unwrap();
            assert!(fb.write(8191, &[1, 2]).is_err());
            #[cfg(feature = "development")]
            assert_eq!(fb.transferred, 4096);
            let mut actual = vec![0; original.len()];
            file.read_exact_at(&mut actual, 0).unwrap();
            assert_eq!(actual[..4096], original[..4096]);
            assert_eq!(actual[4096..8192], [255; 4096]);
            assert_eq!(actual[8192..], original[8192..]);
            fb.write(0, &saved).unwrap();
            file.read_exact_at(&mut actual, 0).unwrap();
            assert_eq!(actual, original);
        }
    }
}
