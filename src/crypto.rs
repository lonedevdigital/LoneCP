use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hmac::{Hmac, Mac};
use qrcode::QrCode;
use rand::RngCore;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::path::Path;
use subtle::ConstantTimeEq;

use crate::error::{AppError, AppResult};

type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;

pub fn load_or_create_master_key(path: &Path) -> AppResult<[u8; 32]> {
    if path.exists() {
        let raw = std::fs::read_to_string(path)?;
        let decoded = hex::decode(raw.trim())
            .map_err(|_| AppError::internal("Corrupted master.key file"))?;
        if decoded.len() != 32 {
            return Err(AppError::internal("Invalid master.key length"));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&decoded);
        return Ok(key);
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    let hex_key = hex::encode(key);
    std::fs::write(path, format!("{hex_key}\n"))?;
    set_owner_only_perms(path)?;
    Ok(key)
}

pub fn set_owner_only_perms(path: &Path) -> AppResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

pub fn derive_subkey(master_key: &[u8; 32], purpose: &str) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(master_key).expect("HMAC accepts any key");
    mac.update(purpose.as_bytes());
    let out = mac.finalize().into_bytes();
    let mut key = [0u8; 32];
    key.copy_from_slice(&out);
    key
}

pub fn encrypt_secret(master_key: &[u8; 32], plaintext: &str) -> AppResult<String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    let aes_key = derive_subkey(master_key, "lonecp-aes-gcm-secrets-v1");
    let cipher = Aes256Gcm::new_from_slice(&aes_key)
        .map_err(|_| AppError::internal("Cipher init error"))?;

    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|_| AppError::internal("Failed to encrypt secret"))?;

    let mut combined = Vec::with_capacity(12 + ciphertext.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&ciphertext);
    Ok(B64.encode(combined))
}

pub fn decrypt_secret(master_key: &[u8; 32], encoded: &str) -> AppResult<String> {
    if encoded.is_empty() {
        return Ok(String::new());
    }
    let raw = B64
        .decode(encoded.trim())
        .map_err(|_| AppError::internal("Corrupted encrypted secret"))?;
    if raw.len() < 13 {
        return Err(AppError::internal("Encrypted secret too short"));
    }
    let (nonce_bytes, ciphertext) = raw.split_at(12);
    let aes_key = derive_subkey(master_key, "lonecp-aes-gcm-secrets-v1");
    let cipher = Aes256Gcm::new_from_slice(&aes_key)
        .map_err(|_| AppError::internal("Cipher init error"))?;

    let plaintext = cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
        .map_err(|_| AppError::internal("Failed to decrypt secret"))?;
    String::from_utf8(plaintext).map_err(|_| AppError::internal("Invalid UTF-8 in secret"))
}

pub fn random_token_hex(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

pub fn random_password(len: usize) -> String {
    const CHARSET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*";
    let mut out = String::with_capacity(len);
    let mut rng = rand::thread_rng();
    for _ in 0..len {
        let idx = (rng.next_u32() as usize) % CHARSET.len();
        out.push(CHARSET[idx] as char);
    }
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

// --- Pure Rust RFC 6238 TOTP (SHA-1, 6 digits, 30s period) ---

const BASE32_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn generate_totp_secret() -> String {
    let mut raw = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut raw);
    base32_encode(&raw)
}

fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for &b in data {
        buffer = (buffer << 8) | (b as u32);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32_ALPHABET[((buffer >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32_ALPHABET[((buffer << (5 - bits)) & 0x1f) as usize] as char);
    }
    out
}

fn base32_decode(input: &str) -> AppResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for ch in input.trim().bytes() {
        if ch == b'=' || ch.is_ascii_whitespace() {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            b'A'..=b'Z' => ch.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => (ch - b'2') + 26,
            _ => return Err(AppError::bad_request("Invalid Base32 TOTP secret")),
        };
        buffer = (buffer << 5) | (val as u32);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

fn totp_at_counter(secret_bytes: &[u8], counter: u64) -> String {
    let mut mac = <HmacSha1 as Mac>::new_from_slice(secret_bytes).expect("HMAC accepts any key");
    mac.update(&counter.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[19] & 0x0f) as usize;
    let bin_code = ((hash[offset] as u32 & 0x7f) << 24)
        | ((hash[offset + 1] as u32) << 16)
        | ((hash[offset + 2] as u32) << 8)
        | (hash[offset + 3] as u32);
    format!("{:06}", bin_code % 1_000_000)
}

pub fn verify_totp_code(secret_b32: &str, code: &str) -> AppResult<bool> {
    let trimmed = code.trim();
    if trimmed.len() != 6 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(false);
    }
    let secret = base32_decode(secret_b32)?;
    let now = chrono::Utc::now().timestamp() as u64;
    let step = now / 30;
    for delta in [-1i64, 0, 1] {
        let ctr = (step as i64 + delta).max(0) as u64;
        let expected = totp_at_counter(&secret, ctr);
        if expected.as_bytes().ct_eq(trimmed.as_bytes()).into() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn totp_otpauth_uri(username: &str, secret_b32: &str) -> String {
    format!(
        "otpauth://totp/loneCP:{user}?secret={secret}&issuer=loneCP&digits=6&period=30",
        user = username,
        secret = secret_b32
    )
}

pub fn totp_qr_svg(uri: &str) -> AppResult<String> {
    let code = QrCode::new(uri.as_bytes())
        .map_err(|_| AppError::internal("Failed to generate QR code"))?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(180, 180)
        .dark_color(qrcode::render::svg::Color("#09090b"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build())
}

pub fn redact_secrets(input: &str, secrets: &[String]) -> String {
    let mut out = input.to_string();
    for s in secrets {
        if s.len() >= 6 {
            out = out.replace(s, "***REDACTED***");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aes_roundtrip() {
        let key = [7u8; 32];
        let enc = encrypt_secret(&key, "ghp_superSecret123").unwrap();
        assert_ne!(enc, "ghp_superSecret123");
        let dec = decrypt_secret(&key, &enc).unwrap();
        assert_eq!(dec, "ghp_superSecret123");
    }

    #[test]
    fn totp_verifies_current_window() {
        let sec = generate_totp_secret();
        let raw = base32_decode(&sec).unwrap();
        let step = (chrono::Utc::now().timestamp() as u64) / 30;
        let code = totp_at_counter(&raw, step);
        assert!(verify_totp_code(&sec, &code).unwrap());
        assert!(!verify_totp_code(&sec, "000000").unwrap_or(false) || code == "000000");
    }
}
