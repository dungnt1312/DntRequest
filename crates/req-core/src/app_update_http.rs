//! Self-update: the HTTP clients and small answers with a size limit. A request carries the User-Agent below, `Accept`,
//! and where it applies the ETag GitHub gave out or a `Range`: no token, cookie, referrer, machine or user name.

use crate::app_update_source::{MAX_REDIRECTS, UpdateServers};
use anyhow::{Context, Result};
use reqwest::blocking::{Client, ClientBuilder, Response};
use reqwest::redirect::Policy;
use std::io::Read;
use std::time::Duration;

const USER_AGENT: &str = "ReqStudio-updater";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Nothing is unpacked: a size limit then counts the bytes that were sent.
fn builder(servers: &UpdateServers) -> ClientBuilder {
    Client::builder().https_only(servers.https_only()).user_agent(USER_AGENT).connect_timeout(CONNECT_TIMEOUT).referer(false).no_gzip()
}

/// For the release list. It is not redirected, except for a renamed repository, whose new name the user must enter.
pub fn api_client(servers: &UpdateServers) -> Result<Client> {
    builder(servers).redirect(Policy::none()).build().context("couldn't create the HTTP client")
}

/// For the exe and its checksum: follows a few redirects, to GitHub's download servers only.
pub fn download_client(servers: &UpdateServers) -> Result<Client> {
    let allowed = servers.clone();
    let policy = Policy::custom(move |attempt| {
        // `previous` holds the first address too.
        if attempt.previous().len() > MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if allowed.is_download_redirect(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("redirected to a server that is not one of GitHub's download servers")
        }
    });
    builder(servers).redirect(policy).build().context("couldn't create the HTTP client")
}

/// The body, or an error as soon as it is larger than `limit`: no more than that is read.
pub fn read_limited(response: Response, limit: u64) -> Result<Vec<u8>> {
    anyhow::ensure!(response.content_length().is_none_or(|length| length <= limit), "the answer is larger than {limit} bytes");
    let mut body = Vec::new();
    response.take(limit + 1).read_to_end(&mut body).context("the connection was lost")?;
    anyhow::ensure!(body.len() as u64 <= limit, "the answer is larger than {limit} bytes");
    Ok(body)
}
