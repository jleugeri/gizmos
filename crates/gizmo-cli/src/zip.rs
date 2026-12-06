//! Minimal pure-Rust STORE (uncompressed) ZIP archive writer with IEEE 802.3 CRC-32.
//! Zero external dependencies; produces standard archives compatible with macOS, Linux, Windows, and Python `zipfile`.

struct Entry {
    name: Vec<u8>,
    crc32: u32,
    size: u32,
    local_header_offset: u32,
}

pub struct ZipWriter {
    buf: Vec<u8>,
    entries: Vec<Entry>,
}

impl Default for ZipWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl ZipWriter {
    pub fn new() -> Self {
        Self {
            buf: Vec::new(),
            entries: Vec::new(),
        }
    }

    pub fn add_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let normalized = path.trim_start_matches('/').replace('\\', "/");
        if normalized.is_empty() {
            return Err("ZIP entry path cannot be empty".to_string());
        }
        let name = normalized.into_bytes();
        let name_len = u16::try_from(name.len()).map_err(|_| "ZIP path too long".to_string())?;
        let size = u32::try_from(data.len()).map_err(|_| "ZIP entry > 4 GiB".to_string())?;
        let offset =
            u32::try_from(self.buf.len()).map_err(|_| "ZIP archive > 4 GiB".to_string())?;
        let crc = crc32(data);

        // Local file header (30 bytes + filename + data)
        self.buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes()); // signature
        self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
        self.buf.extend_from_slice(&0x0800u16.to_le_bytes()); // flags: UTF-8 filename
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // compression: STORE (0)
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
        self.buf.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date (2022-01-01)
        self.buf.extend_from_slice(&crc.to_le_bytes());
        self.buf.extend_from_slice(&size.to_le_bytes()); // compressed size
        self.buf.extend_from_slice(&size.to_le_bytes()); // uncompressed size
        self.buf.extend_from_slice(&name_len.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
        self.buf.extend_from_slice(&name);
        self.buf.extend_from_slice(data);

        self.entries.push(Entry {
            name,
            crc32: crc,
            size,
            local_header_offset: offset,
        });
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        let cd_offset =
            u32::try_from(self.buf.len()).map_err(|_| "ZIP central directory > 4 GiB".to_string())?;

        for e in &self.entries {
            let name_len = e.name.len() as u16;
            self.buf.extend_from_slice(&0x0201_4b50u32.to_le_bytes()); // central dir sig
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version made by
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
            self.buf.extend_from_slice(&0x0800u16.to_le_bytes()); // flags: UTF-8
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // method: STORE
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
            self.buf.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date
            self.buf.extend_from_slice(&e.crc32.to_le_bytes());
            self.buf.extend_from_slice(&e.size.to_le_bytes());
            self.buf.extend_from_slice(&e.size.to_le_bytes());
            self.buf.extend_from_slice(&name_len.to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            self.buf.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            self.buf
                .extend_from_slice(&e.local_header_offset.to_le_bytes());
            self.buf.extend_from_slice(&e.name);
        }

        let cd_size = u32::try_from(self.buf.len())
            .map_err(|_| "ZIP size overflow".to_string())?
            - cd_offset;
        let count = u16::try_from(self.entries.len())
            .map_err(|_| "Too many entries in ZIP".to_string())?;

        // End of central directory record (22 bytes)
        self.buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // cd disk
        self.buf.extend_from_slice(&count.to_le_bytes());
        self.buf.extend_from_slice(&count.to_le_bytes());
        self.buf.extend_from_slice(&cd_size.to_le_bytes());
        self.buf.extend_from_slice(&cd_offset.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

        Ok(self.buf)
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_standard_check_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn writes_valid_zip_signatures() {
        let mut z = ZipWriter::new();
        z.add_file("hello/world.txt", b"hello gizmo").unwrap();
        let bytes = z.finish().unwrap();
        assert_eq!(&bytes[0..4], &0x0403_4b50u32.to_le_bytes());
        assert_eq!(&bytes[bytes.len() - 22..bytes.len() - 18], &0x0605_4b50u32.to_le_bytes());
    }
}
