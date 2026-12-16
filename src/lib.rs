#![cfg(unix)]

mod admission;
pub mod api;
pub mod backup;
pub mod browse;
pub mod config;
pub mod fetch;
pub mod git;
pub mod jobs;
pub mod policy;
mod pulls;
pub mod ssh;
pub mod store;
pub mod url_import;
pub mod web;
pub mod web_auth;

use anyhow::{Result, ensure};
use std::io::Read;

pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn valid_id(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value)
}
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
pub fn secret() -> Result<String> {
    let mut bytes = [0; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(hex::encode(bytes))
}
pub fn digest(value: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(value))
}
pub fn label(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty() && value.len() <= 200 && !value.chars().any(char::is_control),
        "invalid label"
    );
    Ok(())
}
