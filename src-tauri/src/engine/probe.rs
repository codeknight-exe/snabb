use crate::models::ProbeResult;
use anyhow::{anyhow, Result};
use percent_encoding::percent_decode_str;
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE,
    CONTENT_TYPE, COOKIE, ETAG, RANGE, REFERER, USER_AGENT,
};
use reqwest::Client;
use url::Url;

pub const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Snabb/0.1.0";

pub fn build_request_headers(
    cookies: Option<&str>,
    referer: Option<&str>,
    user_agent: Option<&str>,
) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let ua = user_agent
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_USER_AGENT);
    if let Ok(v) = HeaderValue::from_str(ua) {
        headers.insert(USER_AGENT, v);
    }
    if let Some(c) = cookies.filter(|s| !s.trim().is_empty())
        && let Ok(v) = HeaderValue::from_str(c)
    {
        headers.insert(COOKIE, v);
    }
    if let Some(r) = referer.filter(|s| !s.trim().is_empty())
        && let Ok(v) = HeaderValue::from_str(r)
    {
        headers.insert(REFERER, v);
    }
    headers
}

pub async fn probe_url(
    client: &Client,
    url: &str,
    cookies: Option<&str>,
    referer: Option<&str>,
    user_agent: Option<&str>,
) -> Result<ProbeResult> {
    let parsed = Url::parse(url).map_err(|e| anyhow!("Invalid URL: {e}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(anyhow!("Only http:// and https:// URLs are supported"));
    }

    let base_headers = build_request_headers(cookies, referer, user_agent);

    // 1. Try HEAD first (cheap, no body).
    let head_res = client.head(url).headers(base_headers.clone()).send().await;
    if let Ok(resp) = head_res
        && resp.status().is_success()
    {
        let headers = resp.headers().clone();
        let final_url = resp.url().to_string();
        let total_size = headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0);
        let accept_ranges = headers
            .get(ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.eq_ignore_ascii_case("bytes"))
            .unwrap_or(false);

        if total_size.is_some() && accept_ranges {
            return Ok(build_probe_result(
                url,
                final_url,
                &headers,
                total_size,
                true,
            ));
        }

        // If HEAD didn't explicitly advertise bytes or size, verify with a 1-byte ranged GET.
        if let Ok(range_probe) = probe_via_ranged_get(client, url, &base_headers).await {
            return Ok(range_probe);
        }

        return Ok(build_probe_result(
            url,
            final_url,
            &headers,
            total_size,
            accept_ranges,
        ));
    }

    // 2. Fallback to GET with Range: bytes=0-0 (handles servers blocking HEAD).
    probe_via_ranged_get(client, url, &base_headers).await
}

async fn probe_via_ranged_get(
    client: &Client,
    url: &str,
    base_headers: &HeaderMap,
) -> Result<ProbeResult> {
    let mut headers = base_headers.clone();
    headers.insert(RANGE, HeaderValue::from_static("bytes=0-0"));

    let resp = client.get(url).headers(headers).send().await?;
    let status = resp.status();
    if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(anyhow!("Server responded with HTTP {}", status));
    }

    let resp_headers = resp.headers().clone();
    let final_url = resp.url().to_string();
    let accept_ranges = status == reqwest::StatusCode::PARTIAL_CONTENT
        || resp_headers
            .get(ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.eq_ignore_ascii_case("bytes"))
            .unwrap_or(false);

    let total_size = parse_content_range_total(&resp_headers).or_else(|| {
        if status == reqwest::StatusCode::OK {
            resp_headers
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&n| n > 0)
        } else {
            None
        }
    });

    Ok(build_probe_result(
        url,
        final_url,
        &resp_headers,
        total_size,
        accept_ranges && total_size.is_some(),
    ))
}

fn build_probe_result(
    original_url: &str,
    final_url: String,
    headers: &HeaderMap,
    total_size: Option<u64>,
    accept_ranges: bool,
) -> ProbeResult {
    let cd_name = headers
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_disposition);
    let url_name = extract_filename_from_url(&final_url)
        .or_else(|| extract_filename_from_url(original_url));
    let filename = sanitize_filename(
        &cd_name
            .or(url_name)
            .unwrap_or_else(|| "download.bin".to_string()),
    );

    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or(s).trim().to_string());
    let etag = headers
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    ProbeResult {
        url: original_url.to_string(),
        final_url,
        filename,
        total_size,
        accept_ranges,
        content_type,
        etag,
    }
}

fn parse_content_range_total(headers: &HeaderMap) -> Option<u64> {
    let val = headers.get(CONTENT_RANGE)?.to_str().ok()?;
    let slash = val.rfind('/')?;
    let total = val[slash + 1..].trim();
    if total == "*" {
        return None;
    }
    total.parse::<u64>().ok().filter(|&n| n > 0)
}

pub fn parse_content_disposition(header: &str) -> Option<String> {
    for part in header.split(';') {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("filename*=") {
            let value = trimmed[10..].trim().trim_matches('"');
            let decoded_part = if let Some(idx) = value.find("''") {
                &value[idx + 2..]
            } else {
                value
            };
            let decoded = percent_decode_str(decoded_part).decode_utf8_lossy().to_string();
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        }
    }
    for part in header.split(';') {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("filename=") {
            let value = trimmed[9..].trim().trim_matches('"').trim_matches('\'');
            let decoded = percent_decode_str(value).decode_utf8_lossy().to_string();
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        }
    }
    None
}

pub fn extract_filename_from_url(url_str: &str) -> Option<String> {
    let parsed = Url::parse(url_str).ok()?;
    let last = parsed.path_segments()?.next_back()?;
    if last.is_empty() {
        return None;
    }
    let decoded = percent_decode_str(last).decode_utf8_lossy().to_string();
    if decoded.trim().is_empty() {
        None
    } else {
        Some(decoded)
    }
}

/// Unicode-safe filename sanitization for Windows (preserves Devanagari, Gurmukhi, CJK, emoji, etc.).
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "download.bin".to_string()
    } else {
        trimmed.chars().take(200).collect()
    }
}
