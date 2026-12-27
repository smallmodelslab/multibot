//! The logins of another password manager, from the CSV file it exports:
//! 1Password, Apple Passwords, Bitwarden, Chrome, Edge, Firefox and LastPass,
//! told apart by nothing but what their columns are called.

use anyhow::{Result, bail};
use url::Url;

pub const LARGEST: u64 = 5 * 1024 * 1024;

pub struct Imported {
    pub website: String,
    pub username: String,
    pub password: String,
    /// Why it can't be imported, if it can't.
    pub problem: Option<&'static str>,
}

/// A website as the vault keeps it: its origin, https unless it says
/// otherwise; none when it is no website.
fn origin_of(website: &str) -> Option<String> {
    let text = website.trim();
    let host = text.split('/').next().unwrap_or_default();
    let port = host
        .rsplit_once(':')
        .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    let schemed = text.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    });
    let url = if schemed && !port {
        Url::parse(text)
    } else {
        Url::parse(&format!("https://{text}"))
    }
    .ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| !host.is_empty()))
    .then(|| url.origin().ascii_serialization())
}

pub fn logins_of(text: &str) -> Result<Vec<Imported>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes())
        .into_records()
        .filter(|row| !row.as_ref().is_ok_and(|row| row.iter().all(str::is_empty)));
    let head = rows.next().transpose()?.unwrap_or_default();
    let column = |wanted: &[&str]| {
        head.iter()
            .position(|name| wanted.contains(&name.trim().to_lowercase().as_str()))
    };
    let (Some(password), Some(website)) = (
        column(&["password", "login_password"]),
        column(&["url", "login_uri", "website"]),
    ) else {
        bail!(
            "This file has no website and password columns. Export your passwords as CSV and choose that file."
        );
    };
    let username = column(&["username", "login_username"]);
    rows.map(|row| {
        let row = row?;
        let cell = |at: usize| row.get(at).unwrap_or_default();
        // Bitwarden puts every address of a login in one column.
        let origins: Vec<String> = cell(website)
            .split([',', '\n'])
            .filter_map(origin_of)
            .collect();
        let origin = origins.iter().find(|each| each.starts_with("https:"));
        Ok(Imported {
            problem: if cell(password).is_empty() {
                Some("No password")
            } else if origins.is_empty() {
                Some("No website")
            } else if origin.is_none() {
                Some("Its website isn't https")
            } else {
                None
            },
            password: cell(password).to_owned(),
            username: username.map_or("", cell).trim().to_owned(),
            website: origin.map_or_else(|| cell(website).trim().to_owned(), Clone::clone),
        })
    })
    .collect()
}
