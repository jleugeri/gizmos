//! Offline waveform-to-trace-asset converter (`.csv`, SPICE `.raw`, PSF ASCII -> `.trace.json`).

use std::collections::HashMap;
use std::path::Path;

use gizmo_timeline::{StopMarker, TraceChannel, TraceKind, TraceSet};

#[derive(Clone, Debug)]
pub enum EdgeDirection {
    Rise,
    Fall,
}

#[derive(Clone, Debug)]
pub struct EdgeMarkerSpec {
    pub id: String,
    pub signal: String,
    pub direction: EdgeDirection,
    pub threshold: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ConvertOptions {
    pub signals: Option<Vec<String>>,
    pub renames: HashMap<String, String>,
    pub time_col: Option<String>,
    pub t_start: Option<f64>,
    pub t_end: Option<f64>,
    pub time_unit: String,
    pub max_points: usize,
    pub markers: Vec<StopMarker>,
    pub edge_markers: Vec<EdgeMarkerSpec>,
}

#[derive(Clone, Debug)]
struct RawTable {
    names: Vec<String>,
    units: Vec<String>,
    columns: Vec<Vec<f64>>,
}

const PALETTE: [[f32; 4]; 6] = [
    [0.149, 0.388, 0.922, 1.0], // blue
    [0.086, 0.639, 0.290, 1.0], // green
    [0.863, 0.149, 0.149, 1.0], // red
    [0.576, 0.200, 0.918, 1.0], // purple
    [0.851, 0.467, 0.024, 1.0], // amber
    [0.055, 0.647, 0.914, 1.0], // sky
];

pub fn time_unit_scale(unit: &str) -> Result<f64, String> {
    match unit {
        "s" => Ok(1.0),
        "ms" => Ok(1e3),
        "us" | "µs" => Ok(1e6),
        "ns" => Ok(1e9),
        "ps" => Ok(1e12),
        other => Err(format!(
            "Unsupported --time-unit `{other}` (expected s, ms, us, ns, or ps)"
        )),
    }
}

pub fn convert_named_bytes(
    filename: &str,
    bytes: &[u8],
    opts: &ConvertOptions,
) -> Result<TraceSet, String> {
    convert_bytes(Path::new(filename), bytes, opts)
}

pub fn convert_bytes(
    input_path: &Path,
    bytes: &[u8],
    opts: &ConvertOptions,
) -> Result<TraceSet, String> {
    let ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let table = match ext.as_str() {
        "csv" | "tsv" | "txt" => parse_csv_bytes(bytes)?,
        "raw" => parse_spice_raw_bytes(bytes)?,
        "psf" | "asc" => parse_psf_bytes(bytes)?,
        _ => {
            if is_binary_psf(bytes) {
                return Err(binary_psf_error());
            }
            let text_head = decode_maybe_utf16_prefix(bytes, 512);
            if text_head.contains("Plotname:") && text_head.contains("Variables:") {
                parse_spice_raw_bytes(bytes)?
            } else if text_head.contains("HEADER") && text_head.contains("TRACE") {
                parse_psf_bytes(bytes)?
            } else {
                parse_csv_bytes(bytes)?
            }
        }
    };

    build_trace_set(table, opts)
}

fn binary_psf_error() -> String {
    "Detected binary Cadence PSF (`psfbin`/SST2), which has no pure-Rust parser. \
     Export to PSF ASCII first using Cadence `psf -i <sim.tran> -o <out.psf.asc>` \
     or convert to `.csv` with Python (`uv run ...` using `psf_utils`/`libpsf`), \
     then pass the ASCII/CSV file to `gizmo convert-trace`."
        .to_string()
}

fn is_binary_psf(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    // Cadence PSF binary typically starts with magic bytes or contains non-ASCII binary header markers + "HEADER"
    let has_psf_magic = bytes.starts_with(&[0x00, 0x00, 0x00, 0x10])
        || bytes.starts_with(b"PSF")
        || bytes.windows(6).take(128).any(|w| w == b"psfbin");
    let non_ascii = bytes
        .iter()
        .take(64)
        .filter(|&&b| b < 9 || (b > 13 && b < 32))
        .count();
    (has_psf_magic || (non_ascii > 4 && bytes.windows(6).take(256).any(|w| w == b"HEADER")))
        && !bytes.starts_with(&[0xff, 0xfe])
}

fn decode_maybe_utf16_prefix(bytes: &[u8], max_bytes: usize) -> String {
    let slice = &bytes[..bytes.len().min(max_bytes)];
    if slice.starts_with(&[0xff, 0xfe]) {
        let u16s: Vec<u16> = slice[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(slice).into_owned()
    }
}

fn strip_header_unit(raw: &str) -> (String, String) {
    let trimmed = raw.trim().trim_matches('"');
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some(idx) = trimmed.rfind(open)
            && trimmed.ends_with(close)
        {
            let before = trimmed[..idx].trim();
            let inside = trimmed[idx + 1..trimmed.len() - 1].trim();
            // Avoid stripping V(out) -> keep V(out) intact if `before` is a single-letter SPICE prefix like `V` or `I`
            if before.len() > 2 && !inside.is_empty() && inside.len() <= 6 {
                return (before.to_string(), inside.to_string());
            }
        }
    }
    (trimmed.to_string(), String::new())
}

fn parse_csv_bytes(bytes: &[u8]) -> Result<RawTable, String> {
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|_| "CSV input is not valid UTF-8".to_string())?;
    let mut lines = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
    let header_line = lines.next().ok_or("Empty CSV file")?;

    let delim = if header_line.contains('\t') {
        '\t'
    } else if header_line.contains(';') {
        ';'
    } else {
        ','
    };

    let raw_headers: Vec<&str> = header_line.split(delim).collect();
    if raw_headers.len() < 2 {
        return Err("CSV must contain at least a time column and one signal column".into());
    }

    let mut names = Vec::with_capacity(raw_headers.len());
    let mut units = Vec::with_capacity(raw_headers.len());
    for h in raw_headers {
        let (n, u) = strip_header_unit(h);
        names.push(n);
        units.push(u);
    }

    let mut columns = vec![Vec::new(); names.len()];
    for (line_no, line) in lines.enumerate() {
        let parts: Vec<&str> = line.split(delim).collect();
        if parts.len() != names.len() {
            return Err(format!(
                "CSV row {} has {} columns (expected {})",
                line_no + 2,
                parts.len(),
                names.len()
            ));
        }
        for (c, part) in parts.iter().enumerate() {
            let val: f64 = part.trim().parse().map_err(|_| {
                format!(
                    "CSV row {} column `{}` invalid float `{}`",
                    line_no + 2,
                    names[c],
                    part.trim()
                )
            })?;
            columns[c].push(val);
        }
    }

    Ok(RawTable {
        names,
        units,
        columns,
    })
}

fn parse_spice_raw_bytes(bytes: &[u8]) -> Result<RawTable, String> {
    // Support UTF-16LE LTspice .raw headers as well as standard UTF-8/ASCII ngspice/Xyce .raw
    let is_utf16le =
        bytes.starts_with(&[0xff, 0xfe]) || (bytes.len() >= 4 && bytes[1] == 0 && bytes[3] == 0);

    let (header_text, data_offset, is_binary) = if is_utf16le {
        let start = if bytes.starts_with(&[0xff, 0xfe]) {
            2
        } else {
            0
        };
        let mut u16_units = Vec::new();
        let mut i = start;
        let mut found_marker = None;
        while i + 1 < bytes.len() {
            let w = u16::from_le_bytes([bytes[i], bytes[i + 1]]);
            u16_units.push(w);
            i += 2;
            let s = String::from_utf16_lossy(&u16_units);
            if s.ends_with("Binary:\n") || s.ends_with("Binary:\r\n") {
                found_marker = Some((s, i, true));
                break;
            }
            if s.ends_with("Values:\n") || s.ends_with("Values:\r\n") {
                found_marker = Some((s, i, false));
                break;
            }
        }
        found_marker.ok_or("Malformed UTF-16LE SPICE .raw file: missing `Binary:` or `Values:`")?
    } else {
        let bin_pos = find_subslice(bytes, b"\nBinary:\n")
            .map(|p| (p + 9, true))
            .or_else(|| find_subslice(bytes, b"\nBinary:\r\n").map(|p| (p + 10, true)));
        let val_pos = find_subslice(bytes, b"\nValues:\n")
            .map(|p| (p + 9, false))
            .or_else(|| find_subslice(bytes, b"\nValues:\r\n").map(|p| (p + 10, false)));

        let (offset, bin) = bin_pos
            .or(val_pos)
            .ok_or("Malformed SPICE .raw file: missing `Binary:` or `Values:` section")?;
        let hdr = String::from_utf8_lossy(&bytes[..offset]).into_owned();
        (hdr, offset, bin)
    };

    let mut flags = String::new();
    let mut n_vars: usize = 0;
    let mut n_points: usize = 0;
    let mut in_vars = false;
    let mut names = Vec::new();
    let mut units = Vec::new();

    for line in header_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("Binary:") || trimmed.starts_with("Values:") {
            break;
        }
        if in_vars {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 3 && parts[0].parse::<usize>().is_ok() {
                names.push(parts[1].to_string());
                units.push(parts[2].to_string());
                continue;
            }
        }
        if let Some(rest) = trimmed.strip_prefix("Flags:") {
            flags = rest.trim().to_ascii_lowercase();
        } else if let Some(rest) = trimmed.strip_prefix("No. Variables:") {
            n_vars = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = trimmed.strip_prefix("No. Points:") {
            n_points = rest.trim().parse().unwrap_or(0);
        } else if trimmed.starts_with("Variables:") {
            in_vars = true;
        }
    }

    if flags.contains("complex") {
        return Err(
            "SPICE .raw `complex` (AC) plots are not supported by `convert-trace`; export a real transient simulation.".into(),
        );
    }
    if n_vars < 2 || names.len() != n_vars {
        return Err(format!(
            "Invalid SPICE .raw header: expected {n_vars} variables, parsed {}",
            names.len()
        ));
    }

    let mut columns = vec![Vec::with_capacity(n_points); n_vars];
    if is_binary {
        let data = &bytes[data_offset..];
        let stride = n_vars * 8;
        let available = data.len() / stride;
        let count = if n_points > 0 {
            n_points.min(available)
        } else {
            available
        };
        if count == 0 {
            return Err("SPICE .raw `Binary:` section contains no complete points".into());
        }
        for p in 0..count {
            let base = p * stride;
            for (v, col) in columns.iter_mut().enumerate().take(n_vars) {
                let off = base + v * 8;
                let val = f64::from_le_bytes(data[off..off + 8].try_into().unwrap());
                col.push(val);
            }
        }
    } else {
        let body = if is_utf16le {
            let u16s: Vec<u16> = bytes[data_offset..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .collect();
            String::from_utf16_lossy(&u16s)
        } else {
            String::from_utf8_lossy(&bytes[data_offset..]).into_owned()
        };

        let mut tokens = body.split_whitespace();
        'outer: while tokens.next().is_some() {
            // Each point starts with "<point_index>" followed by n_vars float values
            for col in &mut columns {
                let Some(val_tok) = tokens.next() else {
                    break 'outer;
                };
                let val: f64 = val_tok.parse().map_err(|_| {
                    format!("Invalid float `{val_tok}` in SPICE .raw `Values:` section")
                })?;
                col.push(val);
            }
        }
    }

    Ok(RawTable {
        names,
        units,
        columns,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_psf_bytes(bytes: &[u8]) -> Result<RawTable, String> {
    if is_binary_psf(bytes) {
        return Err(binary_psf_error());
    }
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| binary_psf_error())?;

    let mut section = "";
    let mut sweep_name = "time".to_string();
    let mut trace_names: Vec<String> = Vec::new();
    let mut time_vals: Vec<f64> = Vec::new();
    let mut trace_vals: HashMap<String, Vec<f64>> = HashMap::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match trimmed {
            "HEADER" => {
                section = "HEADER";
                continue;
            }
            "TYPE" => {
                section = "TYPE";
                continue;
            }
            "SWEEP" => {
                section = "SWEEP";
                continue;
            }
            "TRACE" => {
                section = "TRACE";
                continue;
            }
            "VALUE" => {
                section = "VALUE";
                continue;
            }
            "END" => break,
            _ => {}
        }

        match section {
            "SWEEP" => {
                if let Some(q) = first_quoted(trimmed) {
                    sweep_name = q;
                }
            }
            "TRACE" => {
                if let Some(q) = first_quoted(trimmed)
                    && !trace_names.contains(&q)
                {
                    trace_names.push(q.clone());
                    trace_vals.insert(q, Vec::new());
                }
            }
            "VALUE" => {
                if let Some(name) = first_quoted(trimmed) {
                    let after = trimmed[trimmed.find('"').unwrap() + name.len() + 2..].trim();
                    let val_tok = after
                        .split_whitespace()
                        .next()
                        .ok_or_else(|| format!("Missing PSF VALUE for `{name}`"))?;
                    let val: f64 = val_tok
                        .parse()
                        .map_err(|_| format!("Invalid PSF VALUE float `{val_tok}` for `{name}`"))?;
                    if name == sweep_name {
                        time_vals.push(val);
                    } else if let Some(vec) = trace_vals.get_mut(&name) {
                        vec.push(val);
                    }
                }
            }
            _ => {}
        }
    }

    if time_vals.is_empty() || trace_names.is_empty() {
        return Err("PSF ASCII file has no SWEEP/TRACE/VALUE transient data".into());
    }

    let n = time_vals.len();
    let mut names = vec![sweep_name];
    let mut units = vec![String::new()];
    let mut columns = vec![time_vals];

    for tname in trace_names {
        let mut vals = trace_vals.remove(&tname).unwrap_or_default();
        if vals.len() != n {
            vals.resize(n, *vals.last().unwrap_or(&0.0));
        }
        names.push(tname);
        units.push(String::new());
        columns.push(vals);
    }

    Ok(RawTable {
        names,
        units,
        columns,
    })
}

fn first_quoted(s: &str) -> Option<String> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn build_trace_set(table: RawTable, opts: &ConvertOptions) -> Result<TraceSet, String> {
    let time_idx = if let Some(ref tc) = opts.time_col {
        table
            .names
            .iter()
            .position(|n| n == tc)
            .ok_or_else(|| format!("Time column `{tc}` not found in {:?}", table.names))?
    } else {
        table
            .names
            .iter()
            .position(|n| matches!(n.to_ascii_lowercase().as_str(), "time" | "t"))
            .unwrap_or(0)
    };

    let scale = time_unit_scale(&opts.time_unit)?;
    let raw_times = &table.columns[time_idx];
    if raw_times.is_empty() {
        return Err("Input trace contains 0 samples".into());
    }

    // Select signal indices
    let mut sig_indices = Vec::new();
    for (idx, name) in table.names.iter().enumerate() {
        if idx == time_idx {
            continue;
        }
        if let Some(ref filter) = opts.signals
            && !filter.iter().any(|f| f == name)
        {
            continue;
        }
        sig_indices.push(idx);
    }
    if sig_indices.is_empty() {
        return Err("No matching signal columns selected".into());
    }

    // Slice by [t_start, t_end] (after unit scaling)
    let mut keep_rows = Vec::with_capacity(raw_times.len());
    for (r, &t_raw) in raw_times.iter().enumerate() {
        let t = t_raw * scale;
        if let Some(ts) = opts.t_start
            && t < ts
        {
            continue;
        }
        if let Some(te) = opts.t_end
            && t > te
        {
            continue;
        }
        keep_rows.push(r);
    }
    if keep_rows.is_empty() {
        return Err("No samples remain within [--t-start, --t-end] window".into());
    }

    let mut times: Vec<f32> = keep_rows
        .iter()
        .map(|&r| (raw_times[r] * scale) as f32)
        .collect();
    let mut sig_cols: Vec<Vec<f32>> = sig_indices
        .iter()
        .map(|&ci| {
            keep_rows
                .iter()
                .map(|&r| table.columns[ci][r] as f32)
                .collect()
        })
        .collect();

    // Extract edge markers BEFORE decimation so sharp transitions are never missed
    let mut markers = opts.markers.clone();
    for em in &opts.edge_markers {
        let Some(pos) = sig_indices.iter().position(|&ci| {
            table.names[ci] == em.signal || opts.renames.get(&table.names[ci]) == Some(&em.signal)
        }) else {
            return Err(format!("Edge marker signal `{}` not found", em.signal));
        };
        let vals = &sig_cols[pos];
        let mut count = 0usize;
        for i in 1..vals.len() {
            let prev = vals[i - 1];
            let curr = vals[i];
            let crossed = match em.direction {
                EdgeDirection::Rise => prev < em.threshold && curr >= em.threshold,
                EdgeDirection::Fall => prev > em.threshold && curr <= em.threshold,
            };
            if crossed {
                let frac = ((em.threshold - prev) / (curr - prev)).clamp(0.0, 1.0);
                let t_cross = times[i - 1] + (times[i] - times[i - 1]) * frac;
                count += 1;
                let id = if count == 1 {
                    em.id.clone()
                } else {
                    format!("{}_{count}", em.id)
                };
                let label = if count == 1 {
                    em.id.clone()
                } else {
                    format!("{} #{count}", em.id)
                };
                markers.push(StopMarker::new(id, label, t_cross));
            }
        }
    }

    // Peak-preserving min-max decimation onto shared monotone grid if exceeding max_points
    if opts.max_points > 0 && times.len() > opts.max_points {
        let (dec_t, dec_cols) = decimate_table_minmax(&times, &sig_cols, opts.max_points);
        times = dec_t;
        sig_cols = dec_cols;
    }

    let t_min = *times.first().unwrap_or(&0.0);
    let t_max = *times.last().unwrap_or(&1.0);

    let channels = sig_indices
        .iter()
        .enumerate()
        .map(|(i, &ci)| {
            let orig_name = &table.names[ci];
            let id = opts
                .renames
                .get(orig_name)
                .cloned()
                .unwrap_or_else(|| sanitize_id(orig_name));
            TraceChannel {
                id,
                label: orig_name.clone(),
                unit: table.units[ci].clone(),
                kind: TraceKind::Analog,
                color: PALETTE[i % PALETTE.len()],
                y_range: None,
                samples: std::mem::take(&mut sig_cols[i]),
            }
        })
        .collect();

    Ok(TraceSet {
        time_unit: opts.time_unit.clone(),
        t_min,
        t_max,
        times,
        channels,
        markers,
    })
}

fn decimate_table_minmax(
    times: &[f32],
    cols: &[Vec<f32>],
    max_points: usize,
) -> (Vec<f32>, Vec<Vec<f32>>) {
    let n = times.len();
    if n <= max_points || max_points < 4 {
        return (times.to_vec(), cols.to_vec());
    }
    // Select representative indices per bucket: min & max of primary signal (or max-excursion across channels)
    let buckets = (max_points / 2).max(2);
    let mut keep = Vec::with_capacity(buckets * 2 + 2);
    keep.push(0usize);

    for b in 0..buckets {
        let i0 = 1 + (b * (n - 2)) / buckets;
        let i1 = 1 + ((b + 1) * (n - 2)) / buckets;
        if i0 >= i1 {
            continue;
        }
        let mut min_idx = i0;
        let mut max_idx = i0;
        let mut min_score = f32::INFINITY;
        let mut max_score = f32::NEG_INFINITY;
        for idx in i0..i1 {
            let mut sum = 0.0f32;
            for col in cols {
                sum += col[idx];
            }
            if sum < min_score {
                min_score = sum;
                min_idx = idx;
            }
            if sum > max_score {
                max_score = sum;
                max_idx = idx;
            }
        }
        if min_idx <= max_idx {
            keep.push(min_idx);
            if max_idx != min_idx {
                keep.push(max_idx);
            }
        } else {
            keep.push(max_idx);
            keep.push(min_idx);
        }
    }
    keep.push(n - 1);
    keep.sort_unstable();
    keep.dedup();

    let out_t = keep.iter().map(|&i| times[i]).collect();
    let out_cols = cols
        .iter()
        .map(|col| keep.iter().map(|&i| col[i]).collect())
        .collect();
    (out_t, out_cols)
}

fn sanitize_id(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_csv_with_unit_scaling_and_edge_markers() {
        let csv = "time,V(clk),V(out)\n0,0.0,0.0\n1e-9,0.0,0.2\n2e-9,1.8,1.5\n3e-9,1.8,1.8\n";
        let opts = ConvertOptions {
            time_unit: "ns".into(),
            max_points: 1000,
            edge_markers: vec![EdgeMarkerSpec {
                id: "clk_rise".into(),
                signal: "V(clk)".into(),
                direction: EdgeDirection::Rise,
                threshold: 0.9,
            }],
            ..Default::default()
        };
        let trace = convert_bytes(Path::new("sim.csv"), csv.as_bytes(), &opts).unwrap();
        assert_eq!(trace.time_unit, "ns");
        assert_eq!(trace.channels.len(), 2);
        assert!((trace.t_max - 3.0).abs() < 1e-4);
        assert_eq!(trace.markers.len(), 1);
        assert!((trace.markers[0].t - 1.5).abs() < 1e-4);
    }

    #[test]
    fn converts_spice_raw_ascii_and_binary() {
        let ascii_raw = "\
Title: RC step
Plotname: Transient Analysis
Flags: real
No. Variables: 2
No. Points: 3
Variables:
\t0\ttime\ttime
\t1\tv(out)\tvoltage
Values:
0\t0.0
\t0.0
1\t1e-6
\t1.0
2\t2e-6
\t1.8
";
        let opts = ConvertOptions {
            time_unit: "us".into(),
            max_points: 1000,
            ..Default::default()
        };
        let t1 = convert_bytes(Path::new("rc.raw"), ascii_raw.as_bytes(), &opts).unwrap();
        assert_eq!(t1.times.len(), 3);
        assert!((t1.times[2] - 2.0).abs() < 1e-4);
        assert!((t1.channels[0].samples[2] - 1.8).abs() < 1e-4);

        let mut bin_raw = "\
Title: RC step
Plotname: Transient Analysis
Flags: real
No. Variables: 2
No. Points: 2
Variables:
\t0\ttime\ttime
\t1\tv(out)\tvoltage
Binary:
"
        .as_bytes()
        .to_vec();
        bin_raw.extend_from_slice(&0.0_f64.to_le_bytes());
        bin_raw.extend_from_slice(&0.0_f64.to_le_bytes());
        bin_raw.extend_from_slice(&5e-6_f64.to_le_bytes());
        bin_raw.extend_from_slice(&1.5_f64.to_le_bytes());

        let t2 = convert_bytes(Path::new("rc_bin.raw"), &bin_raw, &opts).unwrap();
        assert_eq!(t2.times.len(), 2);
        assert!((t2.times[1] - 5.0).abs() < 1e-4);
        assert!((t2.channels[0].samples[1] - 1.5).abs() < 1e-4);
    }

    #[test]
    fn converts_psf_ascii_and_rejects_binary_psf_with_guidance() {
        let psf_asc = r#"HEADER
"PSFversion" "1.00"
TYPE
"time" FLOAT DOUBLE
SWEEP
"time" "time"
TRACE
"out" "voltage"
VALUE
"time" 0.0
"out" 0.0
"time" 1e-9
"out" 1.8
END
"#;
        let opts = ConvertOptions {
            time_unit: "ns".into(),
            max_points: 1000,
            ..Default::default()
        };
        let t = convert_bytes(Path::new("tran.psf"), psf_asc.as_bytes(), &opts).unwrap();
        assert_eq!(t.times.len(), 2);
        assert!((t.channels[0].samples[1] - 1.8).abs() < 1e-4);

        let mut fake_bin = b"PSF\x00\x01\x02\x03\x04\x05\x06\x07\x08".to_vec();
        fake_bin.extend_from_slice(b"HEADER");
        let err = convert_bytes(Path::new("tran.psf"), &fake_bin, &opts).unwrap_err();
        assert!(err.contains("binary Cadence PSF"));
    }

    #[test]
    fn decimates_large_traces_preserving_endpoints() {
        let mut csv = String::from("time,v\n");
        for i in 0..1000 {
            let v = if i == 500 {
                5.0
            } else {
                (i as f32 * 0.01).sin()
            };
            csv.push_str(&format!("{},{}\n", i as f32 * 1e-9, v));
        }
        let opts = ConvertOptions {
            time_unit: "ns".into(),
            max_points: 100,
            ..Default::default()
        };
        let t = convert_bytes(Path::new("big.csv"), csv.as_bytes(), &opts).unwrap();
        assert!(t.times.len() <= 102);
        assert!(
            t.channels[0]
                .samples
                .iter()
                .any(|&v| (v - 5.0).abs() < 1e-4)
        );
    }
}
