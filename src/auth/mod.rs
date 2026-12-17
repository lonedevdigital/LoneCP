use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine};
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

use crate::crypto::{derive_subkey, random_token_hex};
use crate::error::{AppError, AppResult};
use crate::store::Store;

type HmacSha256 = Hmac<Sha256>;

pub const SESSION_COOKIE_NAME: &str = "lonecp_session";
const SESSION_TTL_SECS: i64 = 60 * 60 * 12; // 12 hours
const MAX_FAILED_ATTEMPTS: u32 = 5;
const LOCKOUT_SECS: u64 = 300; // 5 min lockout
const MAX_TRACKED_IPS: usize = 10_000;
const WS_TICKET_TTL_SECS: u64 = 30;
const MAX_WS_TICKETS: usize = 256;
const GLOBAL_BUCKET_CAPACITY: f64 = 120.0;
const GLOBAL_REFILL_PER_SEC: f64 = 2.0; // 120 req/min sustained per IP

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionClaims {
    pub uid: i64,
    pub usr: String,
    pub ver: i64,
    pub exp: i64,
    pub nonce: String,
}

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
    pub ip: String,
}

struct AttemptState {
    failures: u32,
    locked_until: Option<Instant>,
    last_seen: Instant,
}

struct WsTicket {
    user_id: i64,
    username: String,
    ip: String,
    expires_at: Instant,
}

struct TokenBucket {
    tokens: f64,
    last_refill: Instant,
}

pub struct AuthService {
    session_hmac_key: [u8; 32],
    attempts: Mutex<HashMap<IpAddr, AttemptState>>,
    ws_tickets: Mutex<HashMap<String, WsTicket>>,
    global_buckets: Mutex<HashMap<IpAddr, TokenBucket>>,
}

impl AuthService {
    pub fn new(master_key: &[u8; 32]) -> Self {
        Self {
            session_hmac_key: derive_subkey(master_key, "lonecp-session-hmac-v1"),
            attempts: Mutex::new(HashMap::new()),
            ws_tickets: Mutex::new(HashMap::new()),
            global_buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn hash_password(password: &str) -> AppResult<String> {
        if password.len() < 8 {
            return Err(AppError::bad_request("Password must be at least 8 characters"));
        }
        let salt = SaltString::generate(&mut OsRng);
        let argon2 = Argon2::default();
        argon2
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|_| AppError::internal("Failed to hash password"))
    }

    pub fn verify_password(password: &str, hash: &str) -> bool {
        let Ok(parsed) = PasswordHash::new(hash) else {
            return false;
        };
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    }

    pub fn check_rate_limit(&self, ip: IpAddr) -> AppResult<()> {
        let mut guard = self
            .attempts
            .lock()
            .map_err(|_| AppError::internal("Auth rate limiter lock error"))?;
        let now = Instant::now();

        // Bound memory usage against distributed brute force
        if guard.len() > MAX_TRACKED_IPS {
            guard.retain(|_, v| now.duration_since(v.last_seen) < Duration::from_secs(900));
        }

        if let Some(rec) = guard.get(&ip) {
            if let Some(until) = rec.locked_until {
                if now < until {
                    let rem = (until - now).as_secs().max(1);
                    return Err(AppError::too_many_requests(format!(
                        "Too many failed login attempts. Try again in {rem}s."
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn record_failure(&self, ip: IpAddr) {
        if let Ok(mut guard) = self.attempts.lock() {
            let now = Instant::now();
            let entry = guard.entry(ip).or_insert(AttemptState {
                failures: 0,
                locked_until: None,
                last_seen: now,
            });
            if let Some(until) = entry.locked_until {
                if now >= until {
                    entry.failures = 0;
                    entry.locked_until = None;
                }
            }
            entry.failures += 1;
            entry.last_seen = now;
            if entry.failures >= MAX_FAILED_ATTEMPTS {
                entry.locked_until = Some(now + Duration::from_secs(LOCKOUT_SECS));
            }
        }
    }

    pub fn clear_failures(&self, ip: IpAddr) {
        if let Ok(mut guard) = self.attempts.lock() {
            guard.remove(&ip);
        }
    }

    /// Lightweight per-IP token bucket for API endpoints (120 burst, 2 req/s refill)
    pub fn check_global_rate_limit(&self, ip: IpAddr) -> AppResult<()> {
        let mut guard = self
            .global_buckets
            .lock()
            .map_err(|_| AppError::internal("Global rate limiter lock error"))?;
        let now = Instant::now();

        if guard.len() > MAX_TRACKED_IPS {
            guard.retain(|_, b| now.duration_since(b.last_refill) < Duration::from_secs(600));
        }

        let bucket = guard.entry(ip).or_insert(TokenBucket {
            tokens: GLOBAL_BUCKET_CAPACITY,
            last_refill: now,
        });

        let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * GLOBAL_REFILL_PER_SEC).min(GLOBAL_BUCKET_CAPACITY);
        bucket.last_refill = now;

        if bucket.tokens < 1.0 {
            return Err(AppError::too_many_requests(
                "Rate limit exceeded. Please slow down and retry shortly.",
            ));
        }
        bucket.tokens -= 1.0;
        Ok(())
    }

    pub fn issue_session_token(&self, user_id: i64, username: &str, token_version: i64) -> AppResult<String> {
        let claims = SessionClaims {
            uid: user_id,
            usr: username.to_string(),
            ver: token_version,
            exp: chrono::Utc::now().timestamp() + SESSION_TTL_SECS,
            nonce: random_token_hex(8),
        };
        let json = serde_json::to_vec(&claims)
            .map_err(|_| AppError::internal("Failed to encode session"))?;
        let payload = B64URL.encode(json);
        let sig = self.sign_payload(&payload);
        Ok(format!("{payload}.{sig}"))
    }

    pub fn verify_session_token(&self, token: &str, store: &Store) -> AppResult<SessionClaims> {
        let Some((payload, sig)) = token.split_once('.') else {
            return Err(AppError::unauthorized("Invalid session token"));
        };
        let expected = self.sign_payload(payload);
        if sig.as_bytes().ct_eq(expected.as_bytes()).unwrap_u8() != 1 {
            return Err(AppError::unauthorized("Invalid session signature"));
        }
        let decoded = B64URL
            .decode(payload)
            .map_err(|_| AppError::unauthorized("Malformed session payload"))?;
        let claims: SessionClaims = serde_json::from_slice(&decoded)
            .map_err(|_| AppError::unauthorized("Malformed session claims"))?;

        if chrono::Utc::now().timestamp() > claims.exp {
            return Err(AppError::unauthorized("Session expired"));
        }

        // Verify token_version against SQLite so "Revoke All Sessions" invalidates instantly
        let user = store
            .get_user_by_id(claims.uid)?
            .ok_or_else(|| AppError::unauthorized("User not found"))?;
        if user.token_version != claims.ver {
            return Err(AppError::unauthorized("Session has been revoked"));
        }
        Ok(claims)
    }

    fn sign_payload(&self, payload: &str) -> String {
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(&self.session_hmac_key).expect("HMAC accepts any key");
        mac.update(payload.as_bytes());
        B64URL.encode(mac.finalize().into_bytes())
    }

    pub fn build_session_cookie(&self, token: &str, tls_enabled: bool) -> String {
        let secure = if tls_enabled { "; Secure" } else { "" };
        format!(
            "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={SESSION_TTL_SECS}{secure}"
        )
    }

    pub fn clear_session_cookie(&self, tls_enabled: bool) -> String {
        let secure = if tls_enabled { "; Secure" } else { "" };
        format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0{secure}")
    }

    pub fn issue_ws_ticket(&self, user: &AuthUser) -> AppResult<String> {
        let mut guard = self
            .ws_tickets
            .lock()
            .map_err(|_| AppError::internal("WS ticket store locked"))?;
        let now = Instant::now();
        guard.retain(|_, t| now < t.expires_at);
        if guard.len() >= MAX_WS_TICKETS {
            return Err(AppError::too_many_requests("Too many pending WebSocket tickets"));
        }

        let ticket = random_token_hex(24);
        guard.insert(
            ticket.clone(),
            WsTicket {
                user_id: user.id,
                username: user.username.clone(),
                ip: user.ip.clone(),
                expires_at: now + Duration::from_secs(WS_TICKET_TTL_SECS),
            },
        );
        Ok(ticket)
    }

    pub fn consume_ws_ticket(&self, ticket: &str, client_ip: &str) -> AppResult<AuthUser> {
        let mut guard = self
            .ws_tickets
            .lock()
            .map_err(|_| AppError::internal("WS ticket store locked"))?;
        let now = Instant::now();
        guard.retain(|_, t| now < t.expires_at);

        let entry = guard
            .remove(ticket)
            .ok_or_else(|| AppError::unauthorized("Invalid or expired WebSocket ticket"))?;
        if now >= entry.expires_at || entry.ip != client_ip {
            return Err(AppError::unauthorized("WebSocket ticket expired or IP mismatch"));
        }
        Ok(AuthUser {
            id: entry.user_id,
            username: entry.username,
            ip: entry.ip,
        })
    }
}

pub fn extract_cookie(cookie_header: Option<&str>, name: &str) -> Option<String> {
    let header = cookie_header?;
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// Only trusts X-Real-IP / X-Forwarded-For when the TCP peer is loopback (local Nginx proxy),
/// preventing header-spoofing bypass when exposed directly in IP Mode.
pub fn extract_client_ip(
    peer_ip: IpAddr,
    real_ip_hdr: Option<&str>,
    forwarded_for_hdr: Option<&str>,
) -> IpAddr {
    if peer_ip.is_loopback() {
        if let Some(raw) = real_ip_hdr.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(parsed) = raw.parse::<IpAddr>() {
                return parsed;
            }
        }
        if let Some(xff) = forwarded_for_hdr {
            if let Some(first) = xff.split(',').next().map(str::trim).filter(|s| !s.is_empty()) {
                if let Ok(parsed) = first.parse::<IpAddr>() {
                    return parsed;
                }
            }
        }
    }
    peer_ip
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_and_verify() {
        let h = AuthService::hash_password("SuperSecure123!").unwrap();
        assert!(AuthService::verify_password("SuperSecure123!", &h));
        assert!(!AuthService::verify_password("WrongPass", &h));
    }

    #[test]
    fn ignores_spoofed_proxy_headers_from_public_ip() {
        let pub_ip: IpAddr = "203.0.113.10".parse().unwrap();
        assert_eq!(
            extract_client_ip(pub_ip, Some("1.2.3.4"), Some("5.6.7.8")),
            pub_ip
        );

        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        assert_eq!(
            extract_client_ip(loopback, Some("198.51.100.42"), None),
            "198.51.100.42".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn login_lockout_and_global_bucket_enforce_limits() {
        let auth = AuthService::new(&[9u8; 32]);
        let ip: IpAddr = "198.51.100.7".parse().unwrap();

        for _ in 0..MAX_FAILED_ATTEMPTS {
            assert!(auth.check_rate_limit(ip).is_ok());
            auth.record_failure(ip);
        }
        assert!(auth.check_rate_limit(ip).is_err());

        let bucket_ip: IpAddr = "198.51.100.8".parse().unwrap();
        for _ in 0..120 {
            assert!(auth.check_global_rate_limit(bucket_ip).is_ok());
        }
        assert!(auth.check_global_rate_limit(bucket_ip).is_err());
    }
}
