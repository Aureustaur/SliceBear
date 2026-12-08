//! Minimal pure-Rust ZIP reader built over `flate2` for `.3mf`, `.curaprofile`,
//! `.orca_printer`, and `.bbsflmt` archives.

use std::collections::BTreeMap;
use std::io::Read;

use flate2::read::DeflateDecoder;

use crate::error::{ImportError, Result};

const EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const CDH_SIG: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LFH_SIG: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;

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
    let cd_size = le_u32(&bytes[eocd + 12..eocd + 16]) as usize;
    let cd_offset = le_u32(&bytes[eocd + 16..eocd + 20]) as usize;

    if cd_offset.checked_add(cd_size).is_none_or(|end| end > eocd) {
        return Err(ImportError::archive(
            label,
            "corrupt central directory offset",
        ));
    }

    let mut out = BTreeMap::new();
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
        let name_end = name_start + name_len;
        if name_end + extra_len + comment_len > bytes.len() {
            return Err(ImportError::archive(
                label,
                "central directory entry overflows file",
            ));
        }
        let name = String::from_utf8_lossy(&bytes[name_start..name_end]).into_owned();
        pos = name_end + extra_len + comment_len;

        if name.ends_with('/') {
            continue;
        }
        if uncomp_size > MAX_ENTRY_BYTES {
            return Err(ImportError::archive(
                label,
                format!("archive entry '{name}' exceeds {MAX_ENTRY_BYTES} byte limit"),
            ));
        }
        if local_offset + 30 > bytes.len() || bytes[local_offset..local_offset + 4] != LFH_SIG {
            return Err(ImportError::archive(
                label,
                format!("corrupt local file header for '{name}'"),
            ));
        }
        let lf_name_len = le_u16(&bytes[local_offset + 26..local_offset + 28]) as usize;
        let lf_extra_len = le_u16(&bytes[local_offset + 28..local_offset + 30]) as usize;
        let data_start = local_offset + 30 + lf_name_len + lf_extra_len;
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
            0 => compressed.to_vec(),
            8 => {
                let mut decoder =
                    DeflateDecoder::new(compressed).take((MAX_ENTRY_BYTES + 1) as u64);
                let mut buf = Vec::with_capacity(uncomp_size.min(1024 * 1024));
                decoder.read_to_end(&mut buf).map_err(|e| {
                    ImportError::archive(label, format!("deflate failed for '{name}': {e}"))
                })?;
                if buf.len() > MAX_ENTRY_BYTES {
                    return Err(ImportError::archive(
                        label,
                        format!("decompressed '{name}' exceeds {MAX_ENTRY_BYTES} bytes"),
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
        out.insert(name, decompressed);
    }

    Ok(out)
}
