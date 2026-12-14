//! tower-auth: users with argon2id passwords, opaque session tokens (stored hashed), per-session
//! CSRF token, login rate limit (5 failures / 15 min per user and per IP).

use anyhow::{Result, bail};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use tower_core::now;

pub const SESSION_DAYS: i64 = 30;
const MAX_FAILS: i64 = 5;
const WINDOW_S: i64 = 15 * 60;

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

pub fn hash_password(pw: &str) -> Result<String> {
    let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
    Ok(Argon2::default().hash_password(pw.as_bytes(), &salt).map_err(|e| anyhow::anyhow!("{e}"))?.to_string())
}

pub fn set_password(c: &Connection, user: &str, pw: &str) -> Result<()> {
    if pw.chars().count() < 10 {
        bail!("password must be at least 10 characters");
    }
    let h = hash_password(pw)?;
    c.execute(
        "INSERT INTO users (name, pw_hash, created_at) VALUES (?1, ?2, ?3) ON CONFLICT(name) DO UPDATE SET pw_hash = ?2",
        params![user.to_lowercase(), h, now()],
    )?;
    c.execute("DELETE FROM sessions WHERE user_id = (SELECT id FROM users WHERE name = ?)", [user.to_lowercase()])?;
    Ok(())
}

/// ADR 0052 §1: set a user's module-grant list. `*` = everything; a comma-separated list = unlocks; empty =
/// none. Never touches the password or sessions (grants are read live per request).
pub fn set_role(c: &Connection, user: &str, role: &str) -> Result<()> {
    let n = c.execute("UPDATE users SET role = ? WHERE name = ?", params![role, user.to_lowercase()])?;
    if n == 0 {
        bail!("unknown user {}", user.to_lowercase());
    }
    Ok(())
}

fn epoch() -> i64 {
    chrono::Utc::now().timestamp()
}

fn too_many(c: &Connection, key: &str) -> Result<bool> {
    let n: i64 = c.query_row("SELECT COUNT(*) FROM login_failures WHERE key = ? AND ts > ?", params![key, epoch() - WINDOW_S], |r| r.get(0))?;
    Ok(n >= MAX_FAILS)
}

pub struct Session {
    pub token: String,
    pub csrf: String,
    pub user: String,
}

pub enum LoginError {
    RateLimited,
    Bad,
}

pub fn login(c: &Connection, user: &str, pw: &str, ip: &str) -> Result<std::result::Result<Session, LoginError>> {
    let user = user.trim().to_lowercase();
    c.execute("DELETE FROM login_failures WHERE ts < ?", [epoch() - WINDOW_S])?;
    let (ku, ki) = (format!("u:{user}"), format!("ip:{ip}"));
    if too_many(c, &ku)? || too_many(c, &ki)? {
        return Ok(Err(LoginError::RateLimited));
    }
    let row: Option<(i64, String)> = c.query_row("SELECT id, pw_hash FROM users WHERE name = ?", [&user], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    // Verify against a dummy hash for unknown users so timing does not reveal which names exist.
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let hash = row
        .as_ref()
        .map(|r| r.1.clone())
        .unwrap_or_else(|| DUMMY.get_or_init(|| hash_password("dummy-password-x").unwrap_or_default()).clone());
    let ok = PasswordHash::new(&hash).map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok()).unwrap_or(false);
    let Some((uid, _)) = row.filter(|_| ok) else {
        c.execute("INSERT INTO login_failures (key, ts) VALUES (?, ?), (?, ?)", params![ku, epoch(), ki, epoch()])?;
        return Ok(Err(LoginError::Bad));
    };
    c.execute("DELETE FROM login_failures WHERE key = ?", [&ku])?;
    let token = random_token();
    let csrf = random_token();
    let exp = (chrono::Local::now() + chrono::Duration::days(SESSION_DAYS)).format("%Y-%m-%dT%H:%M:%S").to_string();
    c.execute(
        "INSERT INTO sessions (token_hash, user_id, csrf, created_at, expires_at) VALUES (?,?,?,?,?)",
        params![sha256_hex(token.as_bytes()), uid, csrf, now(), exp],
    )?;
    Ok(Ok(Session { token, csrf, user }))
}

/// Resolve a session cookie value -> (user name, csrf token).
pub fn session(c: &Connection, token: &str) -> Result<Option<(String, String)>> {
    if token.len() != 64 {
        return Ok(None);
    }
    Ok(c
        .query_row(
            "SELECT u.name, s.csrf FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ? AND s.expires_at > ?",
            params![sha256_hex(token.as_bytes()), now()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

pub fn logout(c: &Connection, token: &str) -> Result<()> {
    c.execute("DELETE FROM sessions WHERE token_hash = ?", [sha256_hex(token.as_bytes())])?;
    Ok(())
}

pub fn token_hash(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

#[cfg(test)]
mod tests {
    #[test]
    fn sha256_known_vector() {
        assert_eq!(super::sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(super::sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
}
