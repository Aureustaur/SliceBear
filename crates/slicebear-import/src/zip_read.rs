//! Minimal pure-Rust ZIP reader built over `flate2` for `.3mf`, `.curaprofile`,
//! `.orca_printer`, and `.bbsflmt` archives.

use std::collections::BTreeMap;
use std::io::Read;

use flate2::read::DeflateDecoder;

use crate::error::{ImportError, Result};

const EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const CDH_SIG: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LFH_SIG: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
const MAX_ENTRIES: usize = 4_096;
const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub data: Vec<u8>,
}

fn le_u16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Read all entries from a ZIP archive into memory, returning `name -> bytes`.
pub fn read_zip_entries(bytes: &[u8], label: &str) -> Result<BTreeMap<String, Vec<u8>>> {
    read_zip_entries_with_limits(bytes, label, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES)
}

fn read_zip_entries_with_limits(
    bytes: &[u8],
    label: &str,
    max_entries: usize,
    max_entry_bytes: usize,
    max_total_bytes: usize,
) -> Result<BTreeMap<String, Vec<u8>>> {
    if bytes.len() < 22 {
        return Err(ImportError::archive(
            label,
            "file too short to be a ZIP archive",
        ));
    }

    // Search backwards up to 64 KiB + 22 bytes for End of Central Directory.
    let search_start = bytes.len().saturating_sub(65536 + 22);
    let mut eocd_pos = None;
    for i in (search_start..=bytes.len() - 22).rev() {
        if bytes[i..i + 4] == EOCD_SIG {
            let comment_len = le_u16(&bytes[i + 20..i + 22]) as usize;
            if i + 22 + comment_len == bytes.len() {
                eocd_pos = Some(i);
                break;
            }
        }
    }
    let eocd = eocd_pos.ok_or_else(|| {
        ImportError::archive(label, "missing ZIP end-of-central-directory record")
    })?;

    let entry_count = le_u16(&bytes[eocd + 10..eocd + 12]) as usize;
    if entry_count > max_entries {
        return Err(ImportError::archive(
            label,
            format!("archive has {entry_count} entries (limit {max_entries})"),
        ));
    }
    let cd_size = le_u32(&bytes[eocd + 12..eocd + 16]) as usize;
    let cd_offset = le_u32(&bytes[eocd + 16..eocd + 20]) as usize;

    if cd_offset.checked_add(cd_size).is_none_or(|end| end > eocd) {
        return Err(ImportError::archive(
            label,
            "corrupt central directory offset",
        ));
    }

    let mut out = BTreeMap::new();
    let mut total_bytes: usize = 0;
    let mut pos = cd_offset;
    for _ in 0..entry_count {
        if pos + 46 > bytes.len() || bytes[pos..pos + 4] != CDH_SIG {
            return Err(ImportError::archive(
                label,
                "corrupt central directory header",
            ));
        }
        let method = le_u16(&bytes[pos + 10..pos + 12]);
        let comp_size = le_u32(&bytes[pos + 20..pos + 24]) as usize;
        let uncomp_size = le_u32(&bytes[pos + 24..pos + 28]) as usize;
        let name_len = le_u16(&bytes[pos + 28..pos + 30]) as usize;
        let extra_len = le_u16(&bytes[pos + 30..pos + 32]) as usize;
        let comment_len = le_u16(&bytes[pos + 32..pos + 34]) as usize;
        let local_offset = le_u32(&bytes[pos + 42..pos + 46]) as usize;

        let name_start = pos + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| ImportError::archive(label, "central directory name overflow"))?;
        let next_pos = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(|| ImportError::archive(label, "central directory entry overflow"))?;
        if next_pos > bytes.len() {
            return Err(ImportError::archive(
                label,
                "central directory entry overflows file",
            ));
        }
        let name = String::from_utf8_lossy(&bytes[name_start..name_end]).into_owned();
        pos = next_pos;

        if name.ends_with('/') {
            continue;
        }
        if uncomp_size > max_entry_bytes {
            return Err(ImportError::archive(
                label,
                format!("archive entry '{name}' exceeds {max_entry_bytes} byte limit"),
            ));
        }
        if local_offset
            .checked_add(30)
            .is_none_or(|end| end > bytes.len())
            || bytes[local_offset..local_offset + 4] != LFH_SIG
        {
            return Err(ImportError::archive(
                label,
                format!("corrupt local file header for '{name}'"),
            ));
        }
        let lf_name_len = le_u16(&bytes[local_offset + 26..local_offset + 28]) as usize;
        let lf_extra_len = le_u16(&bytes[local_offset + 28..local_offset + 30]) as usize;
        let data_start = local_offset
            .checked_add(30)
            .and_then(|v| v.checked_add(lf_name_len))
            .and_then(|v| v.checked_add(lf_extra_len))
            .ok_or_else(|| ImportError::archive(label, "local file header offset overflow"))?;
        let data_end = data_start
            .checked_add(comp_size)
            .ok_or_else(|| ImportError::archive(label, "compressed data offset overflow"))?;
        if data_end > bytes.len() {
            return Err(ImportError::archive(
                label,
                format!("entry '{name}' compressed data extends past EOF"),
            ));
        }
        let compressed = &bytes[data_start..data_end];
        let decompressed = match method {
            0 => {
                if compressed.len() > max_entry_bytes {
                    return Err(ImportError::archive(
                        label,
                        format!("stored '{name}' exceeds {max_entry_bytes} bytes"),
                    ));
                }
                if total_bytes.saturating_add(compressed.len()) > max_total_bytes {
                    return Err(ImportError::archive(
                        label,
                        format!("archive exceeds {max_total_bytes} byte total limit"),
                    ));
                }
                compressed.to_vec()
            }
            8 => {
                let remaining = max_total_bytes.saturating_sub(total_bytes);
                let cap = remaining.min(max_entry_bytes);
                let mut decoder = DeflateDecoder::new(compressed).take((cap + 1) as u64);
                let mut buf = Vec::with_capacity(uncomp_size.min(cap).min(1024 * 1024));
                decoder.read_to_end(&mut buf).map_err(|e| {
                    ImportError::archive(label, format!("deflate failed for '{name}': {e}"))
                })?;
                if buf.len() > max_entry_bytes {
                    return Err(ImportError::archive(
                        label,
                        format!("decompressed '{name}' exceeds {max_entry_bytes} bytes"),
                    ));
                }
                if total_bytes.saturating_add(buf.len()) > max_total_bytes {
                    return Err(ImportError::archive(
                        label,
                        format!("archive exceeds {max_total_bytes} byte total limit"),
                    ));
                }
                buf
            }
            other => {
                return Err(ImportError::archive(
                    label,
                    format!("unsupported ZIP compression method {other} for '{name}'"),
                ));
            }
        };
        total_bytes += decompressed.len();
        out.insert(name, decompressed);
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn build_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();

        for (name, data, deflate) in entries {
            let offset = out.len() as u32;
            let (method, payload): (u16, Vec<u8>) = if *deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
                enc.write_all(data).unwrap();
                (8, enc.finish().unwrap())
            } else {
                (0, data.to_vec())
            };
            let name_bytes = name.as_bytes();
            let comp_len = payload.len() as u32;
            let uncomp_len = data.len() as u32;

            out.extend_from_slice(&LFH_SIG);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&comp_len.to_le_bytes());
            out.extend_from_slice(&uncomp_len.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&payload);

            central.extend_from_slice(&CDH_SIG);
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&comp_len.to_le_bytes());
            central.extend_from_slice(&uncomp_len.to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }

        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&EOCD_SIG);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn enforces_total_archive_byte_and_entry_limits() {
        let zip = build_zip(&[
            ("a.txt", b"hello-1234", false),
            ("b.txt", b"world-567890", true),
        ]);
        let ok = read_zip_entries_with_limits(&zip, "test.zip", 4, 64, 64).unwrap();
        assert_eq!(ok["a.txt"], b"hello-1234");
        assert_eq!(ok["b.txt"], b"world-567890");

        // Total budget 15 bytes allows entry 1 (10) + rejects entry 2 (12 -> 22 > 15).
        let err = read_zip_entries_with_limits(&zip, "test.zip", 4, 64, 15)
            .unwrap_err()
            .to_string();
        assert!(err.contains("total limit"), "{err}");

        // Entry count limit 1 rejects 2 entries.
        let err = read_zip_entries_with_limits(&zip, "test.zip", 1, 64, 64)
            .unwrap_err()
            .to_string();
        assert!(err.contains("entries"), "{err}");
    }
}
