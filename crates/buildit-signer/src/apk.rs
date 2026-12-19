//! Pure-Rust APK v2 multi-stream gzip splitter for secure isolated re-signing.
//!
//! Alpine `.apk` files are concatenated gzip streams: `[.SIGN.*.tar.gz]* [control.tar.gz] [data.tar.gz]`.
//! Crucially, `abuild-sign` must sign ONLY `control.tar.gz` (never the entire `.apk`),
//! because `.PKGINFO` inside `control.tar.gz` already embeds `datahash = sha256(data.tar.gz)`.

use flate2::{Decompress, FlushDecompress, Status};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ApkSplitError {
    #[error("invalid apk gzip stream: {0}")]
    InvalidStream(String),
    #[error("no control.tar.gz member found in apk")]
    MissingControl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitApk {
    /// Bytes removed for any leading `.SIGN.*` gzip member(s).
    pub stripped_sig_bytes: usize,
    /// Raw compressed `control.tar.gz` gzip member (to be signed by `abuild-sign`).
    pub control_tar_gz: Vec<u8>,
    /// Remaining raw compressed `data.tar.gz` bytes (appended verbatim after signing).
    pub data_tar_gz: Vec<u8>,
}

/// Skip the RFC 1952 gzip header and return the offset where the raw deflate stream starts.
fn gzip_header_len(bytes: &[u8]) -> Result<usize, ApkSplitError> {
    if bytes.len() < 10 || bytes[0] != 0x1f || bytes[1] != 0x8b || bytes[2] != 8 {
        return Err(ApkSplitError::InvalidStream("missing gzip magic".into()));
    }
    let flg = bytes[3];
    let mut pos = 10;
    if flg & 0x04 != 0 {
        if pos + 2 > bytes.len() {
            return Err(ApkSplitError::InvalidStream("truncated FEXTRA".into()));
        }
        let xlen = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + xlen;
    }
    if flg & 0x08 != 0 {
        let nul = bytes[pos..]
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| ApkSplitError::InvalidStream("unterminated FNAME".into()))?;
        pos += nul + 1;
    }
    if flg & 0x10 != 0 {
        let nul = bytes[pos..]
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| ApkSplitError::InvalidStream("unterminated FCOMMENT".into()))?;
        pos += nul + 1;
    }
    if flg & 0x02 != 0 {
        pos += 2;
    }
    if pos > bytes.len() {
        return Err(ApkSplitError::InvalidStream("truncated gzip header".into()));
    }
    Ok(pos)
}

/// Decompress exactly ONE concatenated gzip member, returning `(decompressed_bytes, bytes_consumed)`.
fn decompress_single_gzip_member(slice: &[u8]) -> Result<(Vec<u8>, usize), ApkSplitError> {
    let hdr_len = gzip_header_len(slice)?;
    let mut decomp = Decompress::new(false);
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    let mut in_pos = hdr_len;

    loop {
        let before_in = decomp.total_in();
        let before_out = decomp.total_out();
        let status = decomp
            .decompress(&slice[in_pos..], &mut buf, FlushDecompress::None)
            .map_err(|e| ApkSplitError::InvalidStream(e.to_string()))?;
        let read = (decomp.total_in() - before_in) as usize;
        let written = (decomp.total_out() - before_out) as usize;
        in_pos += read;
        out.extend_from_slice(&buf[..written]);

        match status {
            Status::StreamEnd => {
                // RFC 1952 trailer is CRC32 (4 bytes) + ISIZE (4 bytes) = 8 bytes.
                let end = in_pos + 8;
                if end > slice.len() {
                    return Err(ApkSplitError::InvalidStream("truncated gzip trailer".into()));
                }
                return Ok((out, end));
            }
            Status::Ok | Status::BufError if read > 0 || written > 0 => continue,
            _ => {
                return Err(ApkSplitError::InvalidStream(
                    "unexpected end of gzip member".into(),
                ));
            }
        }
    }
}

/// Extract the first non-PAX entry filename from an uncompressed tar archive.
/// `abuild-tar --cut` may prepend a PAX extended header (`typeflag = 'x'`/`'g'`).
fn first_tar_entry_name(tar_bytes: &[u8]) -> &str {
    let mut pos = 0usize;
    while pos + 512 <= tar_bytes.len() {
        let hdr = &tar_bytes[pos..pos + 512];
        if hdr.iter().all(|&b| b == 0) {
            break;
        }
        let typeflag = hdr[156];
        let size_field = std::str::from_utf8(&hdr[124..136])
            .unwrap_or("")
            .trim_matches(|c: char| c == '\0' || c == ' ');
        let size = usize::from_str_radix(size_field, 8).unwrap_or(0);
        if typeflag == b'x' || typeflag == b'g' {
            let blocks = size.div_ceil(512);
            pos += 512 + blocks * 512;
            continue;
        }
        let name_field = &hdr[..100];
        let nul = name_field.iter().position(|&b| b == 0).unwrap_or(name_field.len());
        return std::str::from_utf8(&name_field[..nul]).unwrap_or("");
    }
    ""
}

/// Split an APK v2 byte stream into `(control.tar.gz, data.tar.gz)`, dropping any
/// ephemeral build-time `.SIGN.*` gzip member(s) so `buildit-signer` can re-sign cleanly
/// with the isolated release key.
pub fn split_apk_for_resign(apk_bytes: &[u8]) -> Result<SplitApk, ApkSplitError> {
    let mut offset = 0usize;

    while offset < apk_bytes.len() {
        let (decompressed, consumed) = decompress_single_gzip_member(&apk_bytes[offset..])?;
        let end = offset + consumed;

        let first_name = first_tar_entry_name(&decompressed);

        if first_name.starts_with(".SIGN.") {
            offset = end;
            continue;
        }

        return Ok(SplitApk {
            stripped_sig_bytes: offset,
            control_tar_gz: apk_bytes[offset..end].to_vec(),
            data_tar_gz: apk_bytes[end..].to_vec(),
        });
    }

    Err(ApkSplitError::MissingControl)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    fn make_tar_header(name: &str) -> Vec<u8> {
        let mut hdr = vec![0u8; 512];
        hdr[..name.len()].copy_from_slice(name.as_bytes());
        hdr
    }

    fn gz(bytes: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(bytes).unwrap();
        enc.finish().unwrap()
    }

    #[test]
    fn splits_and_strips_ephemeral_sign_member() {
        let sig_gz = gz(&make_tar_header(".SIGN.RSA.ephemeral.rsa.pub"));
        let ctrl_gz = gz(&make_tar_header(".PKGINFO"));
        let data_gz = gz(b"fake-data-payload");

        let mut apk = Vec::new();
        apk.extend_from_slice(&sig_gz);
        apk.extend_from_slice(&ctrl_gz);
        apk.extend_from_slice(&data_gz);

        let split = split_apk_for_resign(&apk).unwrap();
        assert_eq!(split.stripped_sig_bytes, sig_gz.len());
        assert_eq!(split.control_tar_gz, ctrl_gz);
        assert_eq!(split.data_tar_gz, data_gz);
    }

    #[test]
    fn handles_unsigned_apk_without_sign_member() {
        let ctrl_gz = gz(&make_tar_header(".PKGINFO"));
        let data_gz = gz(b"payload");
        let mut apk = Vec::new();
        apk.extend_from_slice(&ctrl_gz);
        apk.extend_from_slice(&data_gz);

        let split = split_apk_for_resign(&apk).unwrap();
        assert_eq!(split.stripped_sig_bytes, 0);
        assert_eq!(split.control_tar_gz, ctrl_gz);
        assert_eq!(split.data_tar_gz, data_gz);
    }

    #[test]
    fn handles_real_built_samplepkg_apk_if_present() {
        let path = "/tmp/buildit-test/samplepkg-0.1.0-r0.apk";
        if let Ok(bytes) = std::fs::read(path) {
            let split = split_apk_for_resign(&bytes).unwrap();
            assert_eq!(split.stripped_sig_bytes, 430);
            assert_eq!(split.control_tar_gz.len(), 494);
            assert_eq!(split.data_tar_gz.len(), 4645);
        }
    }
}
