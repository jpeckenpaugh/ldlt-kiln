//! Deterministic `.brix` packaging and archive inspection.

use crate::manifest::Recipe;
use std::collections::BTreeMap;
use std::fmt;

pub const PACKAGE_SCHEMA: u32 = 1;
pub const TARGET_ABI: &str = "wasm32-unknown-unknown";
pub const PAYLOAD_PATH: &str = "payload/ldlt_brix_web.wasm";
pub const MANIFEST_PATH: &str = "manifest.json";
pub const LICENSE_PATH: &str = "LICENSE";
pub const DEFAULT_LICENSE: &str = "MIT";

/// Fixed DOS time (00:00:00) and date (1980-01-01) for deterministic ZIP entries.
const DOS_TIME_FIXED: u16 = 0x0000;
const DOS_DATE_FIXED: u16 = 0x0021;
/// Regular file permissions (0644) in upper 16 bits of external attributes.
const ZIP_EXTERNAL_ATTR_FILE_0644: u32 = 0o100_644 << 16;

/// Error returned by packaging or inspection operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageError {
    pub message: String,
}

impl PackageError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "package error: {}", self.message)
    }
}

impl std::error::Error for PackageError {}

/// Parsed `manifest.json` inside a `.brix` archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageManifest {
    pub schema: u32,
    pub appliance_name: String,
    pub appliance_version: String,
    pub target_abi: String,
    pub payload_path: String,
    pub payload_sha256: String,
    pub license: String,
}

impl PackageManifest {
    pub fn to_json_pretty(&self) -> String {
        let val = serde_json::json!({
            "schema": self.schema,
            "appliance": {
                "name": self.appliance_name,
                "version": self.appliance_version,
            },
            "target_abi": self.target_abi,
            "payload": {
                "path": self.payload_path,
                "sha256": self.payload_sha256,
            },
            "license": self.license,
        });
        serde_json::to_string_pretty(&val).expect("manifest json serialization")
    }

    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, PackageError> {
        let v: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|e| PackageError::new(format!("invalid manifest.json: {e}")))?;

        let schema = v
            .get("schema")
            .and_then(|s| s.as_u64())
            .and_then(|s| u32::try_from(s).ok())
            .ok_or_else(|| PackageError::new("manifest.json missing integer `schema`"))?;

        if schema != PACKAGE_SCHEMA {
            return Err(PackageError::new(format!(
                "incompatible manifest schema {schema} (expected {PACKAGE_SCHEMA})"
            )));
        }

        let appliance = v
            .get("appliance")
            .ok_or_else(|| PackageError::new("manifest.json missing `appliance`"))?;
        let appliance_name = appliance
            .get("name")
            .and_then(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PackageError::new("manifest.json missing `appliance.name`"))?
            .to_string();
        let appliance_version = appliance
            .get("version")
            .and_then(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PackageError::new("manifest.json missing `appliance.version`"))?
            .to_string();

        let target_abi = v
            .get("target_abi")
            .and_then(|s| s.as_str())
            .ok_or_else(|| PackageError::new("manifest.json missing `target_abi`"))?
            .to_string();
        if target_abi != TARGET_ABI {
            return Err(PackageError::new(format!(
                "unsupported target_abi `{target_abi}` (expected `{TARGET_ABI}`)"
            )));
        }

        let payload = v
            .get("payload")
            .ok_or_else(|| PackageError::new("manifest.json missing `payload`"))?;
        let payload_path = payload
            .get("path")
            .and_then(|s| s.as_str())
            .ok_or_else(|| PackageError::new("manifest.json missing `payload.path`"))?
            .to_string();
        let payload_sha256 = payload
            .get("sha256")
            .and_then(|s| s.as_str())
            .ok_or_else(|| PackageError::new("manifest.json missing `payload.sha256`"))?
            .to_string();

        let license = v
            .get("license")
            .and_then(|s| s.as_str())
            .ok_or_else(|| PackageError::new("manifest.json missing `license`"))?
            .to_string();

        Ok(Self {
            schema,
            appliance_name,
            appliance_version,
            target_abi,
            payload_path,
            payload_sha256,
            license,
        })
    }
}

/// Result of inspecting a `.brix` archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectReport {
    pub manifest: PackageManifest,
    pub entries: Vec<String>,
    pub payload_size: usize,
}

impl InspectReport {
    pub fn to_json_pretty(&self) -> String {
        let val = serde_json::json!({
            "schema": self.manifest.schema,
            "appliance": {
                "name": self.manifest.appliance_name,
                "version": self.manifest.appliance_version,
            },
            "target_abi": self.manifest.target_abi,
            "payload": {
                "path": self.manifest.payload_path,
                "sha256": self.manifest.payload_sha256,
                "size": self.payload_size,
            },
            "license": self.manifest.license,
            "entries": self.entries,
        });
        serde_json::to_string_pretty(&val).expect("inspect report json serialization")
    }
}

/// Package a recipe, Wasm payload, and LICENSE into a deterministic `.brix` ZIP archive.
pub fn package_brix(
    recipe: &Recipe,
    wasm_bytes: &[u8],
    license_bytes: &[u8],
) -> Result<Vec<u8>, PackageError> {
    if wasm_bytes.is_empty() {
        return Err(PackageError::new("wasm payload is empty"));
    }
    let payload_sha256 = sha256_hex(wasm_bytes);
    let manifest = PackageManifest {
        schema: PACKAGE_SCHEMA,
        appliance_name: recipe.appliance_name.clone(),
        appliance_version: recipe.appliance_version.clone(),
        target_abi: TARGET_ABI.to_string(),
        payload_path: PAYLOAD_PATH.to_string(),
        payload_sha256,
        license: DEFAULT_LICENSE.to_string(),
    };
    let manifest_json = manifest.to_json_pretty();

    write_deterministic_zip(&[
        (LICENSE_PATH, license_bytes),
        (MANIFEST_PATH, manifest_json.as_bytes()),
        (PAYLOAD_PATH, wasm_bytes),
    ])
}

/// Inspect and validate a `.brix` archive.
pub fn inspect_brix(archive_bytes: &[u8]) -> Result<InspectReport, PackageError> {
    let entries_map = read_deterministic_zip(archive_bytes)?;

    let manifest_bytes = entries_map
        .get(MANIFEST_PATH)
        .ok_or_else(|| PackageError::new("missing `manifest.json` in archive"))?;
    let manifest = PackageManifest::from_json_bytes(manifest_bytes)?;

    validate_archive_path(&manifest.payload_path)?;
    if !entries_map.contains_key(LICENSE_PATH) {
        return Err(PackageError::new("missing `LICENSE` in archive"));
    }

    let payload_bytes = entries_map.get(&manifest.payload_path).ok_or_else(|| {
        PackageError::new(format!(
            "missing payload `{}` in archive",
            manifest.payload_path
        ))
    })?;

    let actual_sha256 = sha256_hex(payload_bytes);
    if actual_sha256 != manifest.payload_sha256 {
        return Err(PackageError::new(format!(
            "digest mismatch for `{}`: expected {}, got {}",
            manifest.payload_path, manifest.payload_sha256, actual_sha256
        )));
    }

    let entries = entries_map.keys().cloned().collect();
    Ok(InspectReport {
        manifest,
        entries,
        payload_size: payload_bytes.len(),
    })
}

/// Validate that an archive entry path is relative, normalized with `/`, and has no `..` or `\`.
pub fn validate_archive_path(path: &str) -> Result<(), PackageError> {
    if path.is_empty() {
        return Err(PackageError::new("unsafe empty archive path"));
    }
    if path.starts_with('/') {
        return Err(PackageError::new(format!(
            "unsafe absolute archive path `{path}`"
        )));
    }
    if path.contains('\\') {
        return Err(PackageError::new(format!(
            "unsafe backslash in archive path `{path}`"
        )));
    }
    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(PackageError::new(format!(
                "unsafe path component in `{path}`"
            )));
        }
    }
    Ok(())
}

/// Write a deterministic ZIP archive (Stored method 0, fixed DOS timestamp, sorted entries).
pub fn write_deterministic_zip(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, PackageError> {
    let mut sorted: BTreeMap<String, &[u8]> = BTreeMap::new();
    for &(raw_path, data) in entries {
        validate_archive_path(raw_path)?;
        if sorted.insert(raw_path.to_string(), data).is_some() {
            return Err(PackageError::new(format!(
                "duplicate archive entry `{raw_path}`"
            )));
        }
    }

    let mut out = Vec::new();
    let mut central_dir = Vec::new();

    for (name, data) in &sorted {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| PackageError::new("archive entry name too long"))?;
        let data_len =
            u32::try_from(data.len()).map_err(|_| PackageError::new("archive entry too large"))?;
        let local_offset =
            u32::try_from(out.len()).map_err(|_| PackageError::new("archive offset overflow"))?;
        let crc = crc32(data);

        // Local file header (30 bytes + name)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed: 2.0
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // compression: 0 (Stored)
        out.extend_from_slice(&DOS_TIME_FIXED.to_le_bytes());
        out.extend_from_slice(&DOS_DATE_FIXED.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes()); // compressed size
        out.extend_from_slice(&data_len.to_le_bytes()); // uncompressed size
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header (46 bytes + name)
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes()); // UNIX, 2.0
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // flags
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // compression: 0 (Stored)
        central_dir.extend_from_slice(&DOS_TIME_FIXED.to_le_bytes());
        central_dir.extend_from_slice(&DOS_DATE_FIXED.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&data_len.to_le_bytes());
        central_dir.extend_from_slice(&data_len.to_le_bytes());
        central_dir.extend_from_slice(&name_len.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attr
        central_dir.extend_from_slice(&ZIP_EXTERNAL_ATTR_FILE_0644.to_le_bytes());
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len())
        .map_err(|_| PackageError::new("central directory offset overflow"))?;
    let cd_size = u32::try_from(central_dir.len())
        .map_err(|_| PackageError::new("central directory size overflow"))?;
    let entry_count =
        u16::try_from(sorted.len()).map_err(|_| PackageError::new("too many archive entries"))?;

    out.extend_from_slice(&central_dir);

    // End of central directory (22 bytes)
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    Ok(out)
}

/// Read a ZIP archive, rejecting unsafe paths, duplicates, and malformed headers.
fn read_deterministic_zip(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, PackageError> {
    if bytes.len() < 22 {
        return Err(PackageError::new("archive too small to be a valid ZIP"));
    }

    // Locate EOCD signature from the end (no comment or small comment).
    let search_start = bytes.len().saturating_sub(22 + 65535);
    let eocd_pos = (search_start..=bytes.len() - 22)
        .rev()
        .find(|&i| bytes[i..i + 4] == 0x0605_4b50u32.to_le_bytes())
        .ok_or_else(|| PackageError::new("missing ZIP end-of-central-directory record"))?;

    let entry_count = read_u16_le(bytes, eocd_pos + 10)? as usize;
    let cd_size = read_u32_le(bytes, eocd_pos + 12)? as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16)? as usize;

    if cd_offset.saturating_add(cd_size) > eocd_pos {
        return Err(PackageError::new("invalid ZIP central directory bounds"));
    }

    let mut entries = BTreeMap::new();
    let mut cursor = cd_offset;
    let cd_end = cd_offset + cd_size;

    for _ in 0..entry_count {
        if cursor + 46 > cd_end || bytes[cursor..cursor + 4] != 0x0201_4b50u32.to_le_bytes() {
            return Err(PackageError::new("invalid ZIP central directory header"));
        }
        let compression = read_u16_le(bytes, cursor + 10)?;
        if compression != 0 {
            return Err(PackageError::new(format!(
                "unsupported ZIP compression method {compression} (expected 0/Stored)"
            )));
        }
        let expected_crc = read_u32_le(bytes, cursor + 16)?;
        let comp_size = read_u32_le(bytes, cursor + 20)? as usize;
        let uncomp_size = read_u32_le(bytes, cursor + 24)? as usize;
        if comp_size != uncomp_size {
            return Err(PackageError::new("stored ZIP entry size mismatch"));
        }
        let name_len = read_u16_le(bytes, cursor + 28)? as usize;
        let extra_len = read_u16_le(bytes, cursor + 30)? as usize;
        let comment_len = read_u16_le(bytes, cursor + 32)? as usize;
        let local_offset = read_u32_le(bytes, cursor + 42)? as usize;

        let name_start = cursor + 46;
        let name_end = name_start + name_len;
        let next_cursor = name_end + extra_len + comment_len;
        if next_cursor > cd_end {
            return Err(PackageError::new("truncated ZIP central directory entry"));
        }

        let name = std::str::from_utf8(&bytes[name_start..name_end])
            .map_err(|_| PackageError::new("non-UTF8 archive entry name"))?;
        validate_archive_path(name)?;
        if entries.contains_key(name) {
            return Err(PackageError::new(format!(
                "duplicate archive entry `{name}`"
            )));
        }

        if local_offset + 30 > cd_offset
            || bytes[local_offset..local_offset + 4] != 0x0403_4b50u32.to_le_bytes()
        {
            return Err(PackageError::new("invalid ZIP local file header"));
        }
        let local_name_len = read_u16_le(bytes, local_offset + 26)? as usize;
        let local_extra_len = read_u16_le(bytes, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + local_name_len + local_extra_len;
        let data_end = data_start + comp_size;
        if data_end > cd_offset {
            return Err(PackageError::new("truncated ZIP local file data"));
        }

        let data = bytes[data_start..data_end].to_vec();
        if crc32(&data) != expected_crc {
            return Err(PackageError::new(format!(
                "CRC-32 mismatch for archive entry `{name}`"
            )));
        }

        entries.insert(name.to_string(), data);
        cursor = next_cursor;
    }

    Ok(entries)
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, PackageError> {
    let slice: [u8; 2] = bytes
        .get(offset..offset + 2)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| PackageError::new("unexpected EOF reading u16"))?;
    Ok(u16::from_le_bytes(slice))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, PackageError> {
    let slice: [u8; 4] = bytes
        .get(offset..offset + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| PackageError::new("unexpected EOF reading u32"))?;
    Ok(u32::from_le_bytes(slice))
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Compute lowercase hexadecimal SHA-256 digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *word = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(hex, "{word:08x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_recipe() -> Recipe {
        Recipe::parse_toml(
            r#"
schema = 1

[appliance]
name = "checkers-demo"
version = "0.1.0"
runtime = "direct"

[simulation]
tick_hz = 60
seed = 42

[display]
width = 1280
height = 720
format = "rgba8888"
target_hz = 10

[verification]
scenario = "fixtures/checkers-opening.json"
compare = ["canonical-state", "events"]
"#,
        )
        .expect("valid sample recipe")
    }

    #[test]
    fn packaging_same_inputs_is_byte_for_byte_reproducible() {
        let recipe = sample_recipe();
        let wasm = b"\x00asm\x01\x00\x00\x00dummy-wasm-payload";
        let license = b"MIT License\n";

        let archive_a = package_brix(&recipe, wasm, license).expect("package A");
        let archive_b = package_brix(&recipe, wasm, license).expect("package B");

        assert_eq!(archive_a, archive_b);
        assert_eq!(sha256_hex(&archive_a), sha256_hex(&archive_b));

        let report = inspect_brix(&archive_a).expect("inspect valid archive");
        assert_eq!(report.manifest.schema, 1);
        assert_eq!(report.manifest.appliance_name, "checkers-demo");
        assert_eq!(report.manifest.target_abi, "wasm32-unknown-unknown");
        assert_eq!(report.manifest.license, "MIT");
        assert_eq!(
            report.entries,
            vec!["LICENSE", "manifest.json", "payload/ldlt_brix_web.wasm"]
        );
    }

    #[test]
    fn inspect_rejects_tampered_payload_digest_mismatch() {
        let recipe = sample_recipe();
        let wasm = b"\x00asm\x01\x00\x00\x00original-payload";
        let license = b"MIT License\n";

        let mut archive = package_brix(&recipe, wasm, license).expect("package");
        let needle = b"original-payload";
        let pos = archive
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("payload bytes present in stored ZIP");
        archive[pos] ^= 0xFF;

        let err = inspect_brix(&archive).expect_err("tampered archive must fail");
        assert!(
            err.message.contains("CRC-32 mismatch") || err.message.contains("digest mismatch"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn inspect_rejects_unsafe_paths_and_duplicates() {
        assert!(validate_archive_path("../evil").is_err());
        assert!(validate_archive_path("/abs/path").is_err());
        assert!(validate_archive_path("a\\b").is_err());
        assert!(write_deterministic_zip(&[("a", b"1"), ("a", b"2")]).is_err());
    }
}
