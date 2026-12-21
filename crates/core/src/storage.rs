//! Random reads are synchronous on an analysis thread (a dedicated Worker on web).
#[cfg(not(target_arch = "wasm32"))]
use anyhow::Context;
use anyhow::{Result, ensure};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

pub struct Input {
    pub size: u64,
    pub identity: String,
    #[cfg(not(target_arch = "wasm32"))]
    file: std::fs::File,
    #[cfg(target_arch = "wasm32")]
    file: web_sys::File,
}

impl Input {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn disk(path: &Path) -> Result<Self> {
        let file =
            std::fs::File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
        let info = file.metadata()?;
        ensure!(info.is_file(), "Expected a regular file");
        Ok(Self {
            size: info.len(),
            identity: format!(
                "{:?} {} {:?}",
                path.canonicalize()?,
                info.len(),
                info.modified()?
            ),
            file,
        })
    }

    #[cfg(target_arch = "wasm32")]
    pub fn browser(file: web_sys::File) -> Self {
        Self {
            size: file.size() as u64,
            identity: file.name(),
            file,
        }
    }

    pub fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            self.file.read_exact_at(buf, offset)?;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileExt;
            let mut n = 0;
            while n < buf.len() {
                let count = self.file.seek_read(&mut buf[n..], offset + n as u64)?;
                ensure!(count != 0, "Unexpected end of recording");
                n += count;
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let data = self
                .file
                .slice_with_f64_and_f64(offset as f64, offset as f64 + buf.len() as f64)
                .and_then(|slice| web_sys::FileReaderSync::new()?.read_as_array_buffer(&slice))
                .map_err(|_| anyhow::anyhow!("Cannot read the selected file"))?;
            let bytes = js_sys::Uint8Array::new(&data);
            ensure!(bytes.length() as usize == buf.len(), "Incomplete read");
            bytes.copy_to(buf);
        }
        Ok(())
    }

    pub fn metadata_bytes(&self) -> Result<Vec<u8>> {
        ensure!(
            self.size <= 64 * 1024 * 1024,
            "Metadata file exceeds 64 MiB"
        );
        let mut bytes = vec![0; self.size as usize];
        self.read_exact_at(&mut bytes, 0)?;
        Ok(bytes)
    }
}
