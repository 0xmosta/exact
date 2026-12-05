// @ref LLP 1030.002 D4 — platform operations keep the same owned-handle boundary.
#[cfg(unix)]
#[path = "directory.rs"]
mod backend;
#[cfg(windows)]
#[path = "directory_windows.rs"]
mod backend;
pub use backend::*;
use std::io::{self, Read};

pub struct Kind {
    pub directory: bool,
    pub regular: bool,
    pub len: u64,
    pub identity: (u64, u64),
}

impl Directory {
    /// Reads `leaf` as a regular file, refusing as soon as more than
    /// `max_bytes` are read so a large file cannot exhaust memory first.
    pub fn read_bounded(&self, leaf: &str, max_bytes: u64) -> io::Result<Vec<u8>> {
        let mut file = self.file(leaf, libc::O_RDONLY)?;
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let remaining = max_bytes
                .saturating_add(1)
                .saturating_sub(bytes.len() as u64);
            if remaining == 0 {
                break;
            }
            let want = remaining.min(chunk.len() as u64) as usize;
            let n = match file.read(&mut chunk[..want]) {
                Ok(0) => break,
                Ok(n) => n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            bytes.extend_from_slice(&chunk[..n]);
            if bytes.len() as u64 > max_bytes {
                return Err(refuse(format!("file exceeds {max_bytes} bytes")));
            }
        }
        Ok(bytes)
    }

    /// Visit static files through owned parents, omitting Finder's `.DS_Store` metadata.
    /// Links and special files are refused.
    pub fn visit_files(
        &self,
        prefix: &str,
        visit: &mut impl FnMut(&str, &Directory, &str) -> io::Result<()>,
    ) -> io::Result<()> {
        for leaf in self.names()? {
            let path = format!("{prefix}{leaf}");
            match self.kind(&leaf)? {
                Kind {
                    directory: true, ..
                } => self
                    .child(&leaf, false)?
                    .visit_files(&format!("{path}/"), visit)?,
                Kind { regular: true, .. } if leaf == ".DS_Store" => {}
                Kind { regular: true, .. } => visit(&path, self, &leaf)?,
                _ => {
                    return Err(refuse(
                        "static app files must be regular files or directories",
                    ))
                }
            }
        }
        Ok(())
    }
}
