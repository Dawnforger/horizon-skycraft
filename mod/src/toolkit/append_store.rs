//! Crash-safe, O(1) append-log world store with strict ID validation and atomic compaction.
//!
//! Generalized from `occultism-port`'s storage design so ships, backpacks, and networks live in
//! dedicated world-level files (`world/<mod>/<kind>/<id>.bin`) instead of bloating chunk NBT.
//!
//! Frame format (little-endian):
//! `[magic: 4 bytes = b"HSK1"][len: u32][crc32: u32][payload: len bytes]`
//!
//! Trailing truncated or corrupt frames are truncated cleanly on load so a hard crash mid-flush
//! never destroys previously committed records.

// Diagnostic getters (`path`, `log_bytes`, `recovered_tail_bytes`) are used by tests/logic and future suites.
#![allow(dead_code)]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const FRAME_MAGIC: [u8; 4] = *b"HSK1";
const HEADER_LEN: usize = 12;
const COMPACT_SLACK_BYTES: usize = 4096;

/// Validates a store identifier against strict safe ASCII rules.
///
/// Only `1..=32` characters from `[a-z0-9_-]` are accepted, rejecting `.`, `..`, `/`, `\`, NUL,
/// whitespace, and uppercase letters to prevent path traversal or platform-dependent collisions.
pub fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

/// Computes standard IEEE CRC32 over `data` (deterministic, zero external crates).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Encodes one checksummed log frame.
pub fn encode_frame(payload: &[u8]) -> io::Result<Vec<u8>> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame payload exceeds u32"))?;
    let checksum = crc32(payload);
    let mut buf = Vec::with_capacity(HEADER_LEN + payload.len());
    buf.extend_from_slice(&FRAME_MAGIC);
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&checksum.to_le_bytes());
    buf.extend_from_slice(payload);
    Ok(buf)
}

/// Decodes valid sequential frames from raw bytes.
/// Returns `(frames, valid_byte_len)` so callers can truncate any torn trailing frame.
pub fn decode_frames(raw: &[u8]) -> (Vec<Vec<u8>>, usize) {
    let mut out = Vec::new();
    let mut offset = 0usize;
    while raw.len().saturating_sub(offset) >= HEADER_LEN {
        if raw[offset..offset + 4] != FRAME_MAGIC {
            break;
        }
        let len = u32::from_le_bytes([
            raw[offset + 4],
            raw[offset + 5],
            raw[offset + 6],
            raw[offset + 7],
        ]) as usize;
        let expected_crc = u32::from_le_bytes([
            raw[offset + 8],
            raw[offset + 9],
            raw[offset + 10],
            raw[offset + 11],
        ]);
        let payload_start = offset + HEADER_LEN;
        let Some(payload_end) = payload_start.checked_add(len) else {
            break;
        };
        if payload_end > raw.len() {
            break;
        }
        let payload = &raw[payload_start..payload_end];
        if crc32(payload) != expected_crc {
            break;
        }
        out.push(payload.to_vec());
        offset = payload_end;
    }
    (out, offset)
}

/// Resolves a safe file path inside `root` for `id.<ext>`. Returns `None` if `id` is invalid.
pub fn safe_store_path(root: &Path, id: &str, ext: &str) -> Option<PathBuf> {
    if !valid_id(id) || !valid_id(ext) {
        return None;
    }
    Some(root.join(format!("{id}.{ext}")))
}

/// Append-only checksummed record file with automatic atomic compaction.
#[derive(Debug)]
pub struct AppendLog {
    path: PathBuf,
    log_bytes: usize,
    live_bytes: usize,
    recovered_tail_bytes: usize,
}

impl AppendLog {
    /// Opens an existing append-log (creating parent dirs on first write) and loads all valid
    /// frames in order. Torn trailing bytes are repaired via truncation.
    pub fn open_and_read(path: PathBuf) -> io::Result<(Self, Vec<Vec<u8>>)> {
        if !path.exists() {
            return Ok((
                Self {
                    path,
                    log_bytes: 0,
                    live_bytes: 0,
                    recovered_tail_bytes: 0,
                },
                Vec::new(),
            ));
        }
        let mut raw = Vec::new();
        File::open(&path)?.read_to_end(&mut raw)?;
        let (frames, valid_len) = decode_frames(&raw);
        let recovered = raw.len().saturating_sub(valid_len);
        if recovered > 0 {
            let file = OpenOptions::new().write(true).open(&path)?;
            file.set_len(valid_len as u64)?;
            file.sync_all()?;
        }
        let live_bytes = frames.last().map_or(0, |f| HEADER_LEN + f.len());
        Ok((
            Self {
                path,
                log_bytes: valid_len,
                live_bytes,
                recovered_tail_bytes: recovered,
            },
            frames,
        ))
    }

    /// File path backing this log.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Total committed bytes currently on disk.
    pub fn log_bytes(&self) -> usize {
        self.log_bytes
    }

    /// Number of torn trailing bytes trimmed on open.
    pub fn recovered_tail_bytes(&self) -> usize {
        self.recovered_tail_bytes
    }

    /// Appends a single snapshot/delta frame. If `compact_on_bloat` is true and the log exceeds
    /// `live_bytes * 2 + 4096`, atomically compacts down to just `payload`.
    pub fn append_snapshot(&mut self, payload: &[u8]) -> io::Result<bool> {
        let frame_len = HEADER_LEN + payload.len();
        self.live_bytes = frame_len;
        if self.log_bytes > 0 && self.log_bytes + frame_len > self.live_bytes.saturating_mul(2) + COMPACT_SLACK_BYTES {
            self.compact(payload)?;
            return Ok(true);
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let frame = encode_frame(payload)?;
        let mut file = OpenOptions::new().create(true).append(true).open(&self.path)?;
        file.write_all(&frame)?;
        file.sync_data()?;
        self.log_bytes += frame.len();
        Ok(false)
    }

    /// Atomically replaces the log file with a single frame containing `latest_payload`.
    pub fn compact(&mut self, latest_payload: &[u8]) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let frame = encode_frame(latest_payload)?;
        let tmp_name = format!(
            ".{}.tmp",
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("store")
        );
        let tmp_path = self.path.with_file_name(tmp_name);
        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(&frame)?;
            file.sync_all()?;
        }
        fs::rename(&tmp_path, &self.path)?;
        self.log_bytes = frame.len();
        self.live_bytes = frame.len();
        Ok(())
    }

    /// Removes the backing log file if it exists (e.g. when a ship is safely disassembled).
    pub fn remove_file(&mut self) -> io::Result<()> {
        if self.path.exists() {
            fs::remove_file(&self.path)?;
        }
        self.log_bytes = 0;
        self.live_bytes = 0;
        Ok(())
    }
}

/// Lists all valid store IDs matching `*.<ext>` in `dir`, sorted deterministically.
pub fn list_store_ids(dir: &Path, ext: &str) -> io::Result<Vec<String>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let suffix = format!(".{ext}");
    let mut ids = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Some(name) = entry.file_name().to_str()
            && let Some(id) = name.strip_suffix(&suffix)
            && valid_id(id)
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    Ok(ids)
}
