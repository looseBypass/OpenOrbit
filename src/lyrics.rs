// orbit_lib/src/lyrics.rs
//
// Reconstructed lyrics client.
//
// Evidence: module "orbit_lib::lyrics", type "orbit_lib::lyrics::LyricsCache",
// panic site "src\\lyrics.rs", the endpoint strings "https://lrclib.net/api"
// and "Orbit/1.5.0" (User-Agent), command lyrics_get with
// { title, artist, album, durationMs }.
//
// The returned document is the one the UI expects:
//   { lines: [{ t: <milliseconds>, text }], plain: <string|null>, instrumental: <bool> }
//
// Lyrics come from LRCLIB; the search falls back to the search endpoint when
// the exact signature lookup misses.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const USER_AGENT: &str = "Orbit/1.5.0";
const BASE: &str = "https://lrclib.net/api";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricLine {
    /// Start of the line, milliseconds from the beginning of the track.
    pub t: i64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    pub plain: Option<String>,
    pub instrumental: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibRecord {
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

pub struct LyricsCache {
    entries: Mutex<HashMap<String, Option<Lyrics>>>,
}

const CACHE_LIMIT: usize = 32;

impl LyricsCache {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn key(title: &str, artist: &str, duration_ms: i64) -> String {
        // Same key the bundle uses for its in-memory cache: title \u{1f} artist \u{1f} seconds.
        format!("{}\u{1f}{}\u{1f}{}", title, artist, duration_ms / 1000)
    }

    fn get(&self, key: &str) -> Option<Option<Lyrics>> {
        self.entries.lock().ok()?.get(key).cloned()
    }

    fn put(&self, key: String, value: Option<Lyrics>) {
        if let Ok(mut guard) = self.entries.lock() {
            if guard.len() >= CACHE_LIMIT {
                if let Some(first) = guard.keys().next().cloned() {
                    guard.remove(&first);
                }
            }
            guard.insert(key, value);
        }
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap_or_default()
}

/// Parses "[mm:ss.xx] text" LRC into timed lines. Empty lines are dropped, a
/// line with several timestamps is expanded into one entry per timestamp.
fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw in lrc.lines() {
        let mut rest = raw.trim_start();
        let mut stamps = Vec::new();
        while let Some(after) = rest.strip_prefix('[') {
            let Some(end) = after.find(']') else { break };
            let stamp = &after[..end];
            rest = &after[end + 1..];
            let parts: Vec<&str> = stamp.split(':').collect();
            if parts.len() != 2 {
                break;
            }
            let (Ok(min), Ok(sec)) = (parts[0].parse::<i64>(), parts[1].parse::<f64>()) else {
                break;
            };
            stamps.push(min * 60_000 + (sec * 1000.0) as i64);
        }
        let text = rest.trim().to_string();
        for t in stamps {
            out.push(LyricLine {
                t,
                text: text.clone(),
            });
        }
    }
    out.sort_by_key(|line| line.t);
    out
}

fn to_lyrics(record: LrcLibRecord) -> Option<Lyrics> {
    let lines = record
        .synced_lyrics
        .as_deref()
        .map(parse_lrc)
        .unwrap_or_default();

    if lines.is_empty() && record.plain_lyrics.is_none() && !record.instrumental {
        return None;
    }

    Some(Lyrics {
        lines,
        plain: record.plain_lyrics,
        instrumental: record.instrumental,
    })
}

async fn fetch(title: &str, artist: &str, album: &str, duration_ms: i64) -> Option<Lyrics> {
    let client = client();

    // 1. exact match by signature
    let exact = client
        .get(format!("{BASE}/get"))
        .query(&[
            ("track_name", title),
            ("artist_name", artist),
            ("album_name", album),
            ("duration", &format!("{}", duration_ms / 1000)),
        ])
        .send()
        .await;

    if let Ok(response) = exact {
        if response.status().is_success() {
            if let Ok(record) = response.json::<LrcLibRecord>().await {
                if let Some(lyrics) = to_lyrics(record) {
                    return Some(lyrics);
                }
            }
        }
    }

    // 2. search fallback: take the best hit for the same title
    let query = format!("{title} {artist}");
    let response = client
        .get(format!("{BASE}/search"))
        .query(&[("q", query.as_str())])
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let records = response.json::<Vec<LrcLibRecord>>().await.ok()?;

    let wanted = duration_ms / 1000;
    let mut best: Option<(i64, Lyrics)> = None;
    for record in records {
        let Some(lyrics) = to_lyrics(record) else {
            continue;
        };
        let first = lyrics.lines.first().map(|l| l.t / 1000).unwrap_or(0);
        let score = (first - wanted).abs();
        if best.as_ref().map(|(s, _)| score < *s).unwrap_or(true) {
            best = Some((score, lyrics));
        }
    }
    best.map(|(_, lyrics)| lyrics)
}

/// Looks a track up, using and filling the in-memory cache.
pub async fn lookup(
    cache: &LyricsCache,
    title: &str,
    artist: &str,
    album: &str,
    duration_ms: i64,
) -> Result<Option<Lyrics>, reqwest::Error> {
    if title.is_empty() || artist.is_empty() {
        return Ok(None);
    }
    let key = LyricsCache::key(title, artist, duration_ms);
    if let Some(cached) = cache.get(&key) {
        return Ok(cached);
    }

    let result = fetch(title, artist, album, duration_ms).await;
    cache.put(key, result.clone());
    Ok(result)
}
