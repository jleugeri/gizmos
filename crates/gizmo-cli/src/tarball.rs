//! Minimal ustar reader/writer, the counterpart of `web/studio/tar.js` (same layout: regular
//! files only, long paths split into the prefix field).

/// One archive member: a `/`-separated path and its bytes.
pub type Entry = (String, Vec<u8>);

fn octal(field: &mut [u8], value: u64) {
    let s = format!("{:0width$o}", value, width = field.len() - 1);
    field[..s.len()].copy_from_slice(s.as_bytes());
}

/// Pack files into a tar archive.
pub fn write(entries: &[Entry]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for (name, data) in entries {
        let mut hdr = [0u8; 512];
        let (prefix, base) = if name.len() <= 100 {
            ("", name.as_str())
        } else {
            let cut = name[..name.len().min(156)]
                .rfind('/')
                .filter(|&i| name.len() - i - 1 <= 100)
                .ok_or_else(|| format!("Path too long for tar: {name}"))?;
            (&name[..cut], &name[cut + 1..])
        };
        hdr[..base.len()].copy_from_slice(base.as_bytes());
        octal(&mut hdr[100..108], 0o644);
        octal(&mut hdr[108..116], 0);
        octal(&mut hdr[116..124], 0);
        octal(&mut hdr[124..136], data.len() as u64);
        octal(&mut hdr[136..148], 0);
        hdr[148..156].fill(b' ');
        hdr[156] = b'0';
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        hdr[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
        let sum: u32 = hdr.iter().map(|&b| b as u32).sum();
        let s = format!("{sum:06o}\0 ");
        hdr[148..156].copy_from_slice(s.as_bytes());
        out.extend_from_slice(&hdr);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.resize(out.len() + 1024, 0);
    Ok(out)
}

/// Unpack the regular files of a tar archive (the tests read back what `write` made).
#[cfg(test)]
pub fn read(bytes: &[u8]) -> Vec<Entry> {
    let field = |b: &[u8]| {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).into_owned()
    };
    let mut out = Vec::new();
    let mut off = 0;
    while off + 512 <= bytes.len() {
        let hdr = &bytes[off..off + 512];
        if hdr.iter().all(|&b| b == 0) {
            break;
        }
        let base = field(&hdr[..100]);
        let prefix = field(&hdr[345..500]);
        let name = if prefix.is_empty() {
            base
        } else {
            format!("{prefix}/{base}")
        };
        let size = usize::from_str_radix(field(&hdr[124..136]).trim(), 8).unwrap_or(0);
        off += 512;
        if matches!(hdr[156], 0 | b'0') && off + size <= bytes.len() {
            out.push((
                name.trim_start_matches("./").to_string(),
                bytes[off..off + size].to_vec(),
            ));
        }
        off += size.div_ceil(512) * 512;
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trips_long_paths() {
        let long = format!("instances/{}/views/main/keyframes.json", "x".repeat(90));
        let entries = vec![
            ("a.txt".to_string(), b"hi".to_vec()),
            (long.clone(), vec![7; 700]),
        ];
        let back = super::read(&super::write(&entries).unwrap());
        assert_eq!(back, entries);
    }
}
