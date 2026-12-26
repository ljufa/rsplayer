//! [`Song`] — the central music-item type.
//!
//! A `Song` is identified by its `file` field (library-relative path, or a
//! URL for radio streams); that key is used across the queue, playlists,
//! statistics and the metadata database. Tag fields are optional because they
//! come from whatever the scanner could extract.

use std::{collections::HashMap, time::Duration};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::stat::PlayItemStatistics;

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize, Default)]
pub struct Song {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub disc: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<Duration>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub performer: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_id: Option<String>,

    /// Lyrics are left out when a song is sent to clients (no client shows
    /// them, and they would make every queue and album list larger); the
    /// library database keeps them, see [`Song::to_json_string_bytes`].
    #[serde(serialize_with = "serialize_tags_without_lyrics")]
    pub tags: HashMap<String, String>,

    pub file: String,

    pub file_date: DateTime<Utc>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub statistics: Option<PlayItemStatistics>,
}

impl Song {
    /// The song as stored in the database: unlike the serde form sent to
    /// clients, it keeps the lyrics tags.
    #[must_use]
    pub fn to_json_string_bytes(&self) -> Vec<u8> {
        if !self.tags.keys().any(|k| is_lyrics_tag(k)) {
            return serde_json::to_vec(self).expect("Song serialization failed!");
        }
        let mut value = serde_json::to_value(self).expect("Song serialization failed!");
        value["tags"] = serde_json::to_value(&self.tags).expect("Song serialization failed!");
        serde_json::to_vec(&value).expect("Song serialization failed!")
    }

    #[must_use]
    pub fn bytes_to_song(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }

    #[must_use]
    pub fn info_string(&self) -> Option<String> {
        let mut result = String::new();
        if let Some(artist) = self.artist.as_ref() {
            result.push_str(artist.as_str());
            result.push('-');
        }
        if let Some(album) = self.album.as_ref() {
            result.push_str(album.as_str());
            result.push('-');
        }
        if let Some(title) = self.title.as_ref() {
            result.push_str(title.as_str());
        } else {
            result.push_str(self.file.as_str());
        }

        if result.is_empty() { None } else { Some(result) }
    }
    #[must_use]
    pub fn get_title(&self) -> String {
        let mut result = String::new();
        if let Some(title) = self.title.as_ref() {
            result.push_str(title.as_str());
        }
        if result.is_empty() {
            result.push_str(self.file.as_str());
        }
        result
    }
    pub fn get_file_name_without_path(&self) -> String {
        self.file.rsplit('/').next().unwrap_or(&self.file).to_owned()
    }

    /// Returns the track-level gain from `R128_TRACK_GAIN` or `REPLAYGAIN_TRACK_GAIN` tags.
    /// The gain is in dB relative to the `ReplayGain` reference (-18 LUFS), whichever tag it
    /// comes from. It is not adjusted to the target LUFS setting.
    #[must_use]
    pub fn file_tag_track_gain(&self) -> Option<f64> {
        parse_r128_gain(&self.tags, "R128_TRACK_GAIN").or_else(|| parse_replaygain(&self.tags, "REPLAYGAIN_TRACK_GAIN"))
    }

    /// Returns the album-level gain from `R128_ALBUM_GAIN` or `REPLAYGAIN_ALBUM_GAIN` tags.
    /// Same reference level as [`Self::file_tag_track_gain`].
    #[must_use]
    pub fn file_tag_album_gain(&self) -> Option<f64> {
        parse_r128_gain(&self.tags, "R128_ALBUM_GAIN").or_else(|| parse_replaygain(&self.tags, "REPLAYGAIN_ALBUM_GAIN"))
    }

    /// Lowers a positive track gain so the track's peak (`REPLAYGAIN_TRACK_PEAK`) stays within
    /// full scale. Cuts, and songs without a peak tag, are returned unchanged.
    #[must_use]
    pub fn limit_track_gain(&self, gain_db: f64) -> f64 {
        limit_gain_to_peak(gain_db, parse_peak(&self.tags, "REPLAYGAIN_TRACK_PEAK"))
    }

    /// Like [`Self::limit_track_gain`], but for an album gain: uses the album peak, so all tracks
    /// of the album are limited alike, and the track peak only when there is no album peak.
    #[must_use]
    pub fn limit_album_gain(&self, gain_db: f64) -> f64 {
        let peak = parse_peak(&self.tags, "REPLAYGAIN_ALBUM_PEAK")
            .or_else(|| parse_peak(&self.tags, "REPLAYGAIN_TRACK_PEAK"));
        limit_gain_to_peak(gain_db, peak)
    }

    #[must_use]
    pub fn all_text(&self) -> String {
        let mut result = String::new();
        if let Some(t) = self.title.as_ref() {
            result.push(' ');
            result.push_str(t.as_str());
        }
        if let Some(t) = self.artist.as_ref() {
            result.push(' ');
            result.push_str(t.as_str());
        }
        if let Some(t) = self.album.as_ref() {
            result.push(' ');
            result.push_str(t.as_str());
        }
        if let Some(t) = self.album_artist.as_ref() {
            result.push(' ');
            result.push_str(t.as_str());
        }
        if let Some(t) = self.genre.as_ref() {
            result.push(' ');
            result.push_str(t.as_str());
        }
        if let Some(t) = self.composer.as_ref() {
            result.push(' ');
            result.push_str(t.as_str());
        }
        if let Some(t) = self.performer.as_ref() {
            result.push(' ');
            result.push_str(t.as_str());
        }
        if let Some(t) = self.date.as_ref() {
            result.push(' ');
            result.push_str(t.as_str());
        }

        result
    }
}

/// `R128_*_GAIN` tags are relative to -23 LUFS (RFC 7845), `ReplayGain` tags to -18 LUFS.
const R128_TO_REPLAYGAIN_DB: f64 = 5.0;

/// Parse an EBU R128 gain tag, stored as a Q7.8 fixed-point integer string, and convert it to the
/// `ReplayGain` reference level (e.g. `"256"` → 1.0 dB at -23 LUFS → 6.0 dB).
fn parse_r128_gain(tags: &HashMap<String, String>, key: &str) -> Option<f64> {
    let value = tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)?;
    value.trim().parse::<i32>().ok().map(|n| f64::from(n) / 256.0 + R128_TO_REPLAYGAIN_DB)
}

/// Parse a `ReplayGain` text tag (e.g. `"+2.35 dB"`, `"-1.23 dB"`, or `"2.35"`).
fn parse_replaygain(tags: &HashMap<String, String>, key: &str) -> Option<f64> {
    let value = tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)?;
    value
        .trim()
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == ' ')
        .trim()
        .parse::<f64>()
        .ok()
}

/// Parse a `ReplayGain` peak tag: linear, 1.0 = full scale.
fn parse_peak(tags: &HashMap<String, String>, key: &str) -> Option<f64> {
    parse_replaygain(tags, key).filter(|p| p.is_finite() && *p > 0.0)
}

fn limit_gain_to_peak(gain_db: f64, peak: Option<f64>) -> f64 {
    match peak {
        Some(peak) if gain_db > 0.0 => gain_db.min((-20.0 * peak.log10()).max(0.0)),
        _ => gain_db,
    }
}

/// Whether a `Song.tags` key holds lyrics: `Lyrics` (the scanner's name for
/// the standard tag), and raw `LYRICS`/`UNSYNCEDLYRICS`/ID3 `USLT` keys.
#[must_use]
pub fn is_lyrics_tag(key: &str) -> bool {
    let name = key.rsplit(':').next().unwrap_or(key);
    ["lyrics", "unsyncedlyrics", "uslt"]
        .iter()
        .any(|l| name.eq_ignore_ascii_case(l) || key.eq_ignore_ascii_case(l))
}

fn serialize_tags_without_lyrics<S: serde::Serializer>(
    tags: &HashMap<String, String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_map(tags.iter().filter(|(k, _)| !is_lyrics_tag(k)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lyrics_reach_the_database_but_not_clients() {
        let song = song_with_tags(&[("Lyrics", "la la la"), ("TXXX:USLT", "lo"), ("SortArtist", "A, B")]);
        let sent = serde_json::to_string(&song).unwrap();
        assert!(!sent.contains("la la la") && !sent.contains("USLT"));
        assert!(sent.contains("SortArtist"));
        let stored = Song::bytes_to_song(&song.to_json_string_bytes()).unwrap();
        assert_eq!(stored, song);
        assert!(!is_lyrics_tag("LyricsWriter") && !is_lyrics_tag("Lyricist"));
    }

    fn song_with_tags(pairs: &[(&str, &str)]) -> Song {
        let mut song = Song::default();
        for (k, v) in pairs {
            song.tags.insert((*k).to_owned(), (*v).to_owned());
        }
        song
    }

    // --- ReplayGain parsing ---

    #[test]
    fn replaygain_track_gain_with_db_suffix() {
        let song = song_with_tags(&[("REPLAYGAIN_TRACK_GAIN", "+3.14 dB")]);
        let gain = song.file_tag_track_gain().unwrap();
        assert!((gain - 3.14).abs() < 1e-9);
    }

    #[test]
    fn replaygain_track_gain_negative() {
        let song = song_with_tags(&[("REPLAYGAIN_TRACK_GAIN", "-1.50 dB")]);
        let gain = song.file_tag_track_gain().unwrap();
        assert!((gain - (-1.50)).abs() < 1e-9);
    }

    #[test]
    fn replaygain_track_gain_without_db_suffix() {
        let song = song_with_tags(&[("REPLAYGAIN_TRACK_GAIN", "2.35")]);
        let gain = song.file_tag_track_gain().unwrap();
        assert!((gain - 2.35).abs() < 1e-9);
    }

    #[test]
    fn replaygain_key_lookup_is_case_insensitive() {
        let song = song_with_tags(&[("replaygain_track_gain", "+1.00 dB")]);
        assert!(song.file_tag_track_gain().is_some());
    }

    #[test]
    fn replaygain_album_gain_parsed() {
        let song = song_with_tags(&[("REPLAYGAIN_ALBUM_GAIN", "-1.50 dB")]);
        let gain = song.file_tag_album_gain().unwrap();
        assert!((gain - (-1.50)).abs() < 1e-9);
    }

    #[test]
    fn replaygain_returns_none_when_tag_absent() {
        let song = Song::default();
        assert!(song.file_tag_track_gain().is_none());
        assert!(song.file_tag_album_gain().is_none());
    }

    #[test]
    fn replaygain_returns_none_for_invalid_value() {
        let song = song_with_tags(&[("REPLAYGAIN_TRACK_GAIN", "not a number")]);
        assert!(song.file_tag_track_gain().is_none());
    }

    // --- R128 parsing ---

    #[test]
    fn r128_track_gain_positive() {
        // 512 / 256 = +2.0 dB at -23 LUFS, +7.0 dB at -18 LUFS
        let song = song_with_tags(&[("R128_TRACK_GAIN", "512")]);
        let gain = song.file_tag_track_gain().unwrap();
        assert!((gain - 7.0).abs() < 1e-9);
    }

    #[test]
    fn r128_track_gain_negative() {
        // -256 / 256 = -1.0 dB at -23 LUFS, +4.0 dB at -18 LUFS
        let song = song_with_tags(&[("R128_TRACK_GAIN", "-256")]);
        let gain = song.file_tag_track_gain().unwrap();
        assert!((gain - 4.0).abs() < 1e-9);
    }

    #[test]
    fn r128_album_gain_parsed() {
        // -256 / 256 = -1.0 dB at -23 LUFS, +4.0 dB at -18 LUFS
        let song = song_with_tags(&[("R128_ALBUM_GAIN", "-256")]);
        let gain = song.file_tag_album_gain().unwrap();
        assert!((gain - 4.0).abs() < 1e-9);
    }

    #[test]
    fn r128_key_lookup_is_case_insensitive() {
        let song = song_with_tags(&[("r128_track_gain", "256")]);
        assert!(song.file_tag_track_gain().is_some());
    }

    // --- Priority: R128 wins over ReplayGain when both present ---

    #[test]
    fn r128_takes_priority_over_replaygain_for_track() {
        let song = song_with_tags(&[
            ("R128_TRACK_GAIN", "256"), // +1.0 dB at -23 LUFS
            ("REPLAYGAIN_TRACK_GAIN", "+5.00 dB"),
        ]);
        let gain = song.file_tag_track_gain().unwrap();
        assert!((gain - 6.0).abs() < 1e-9, "R128 should take priority, got {gain}");
    }

    #[test]
    fn r128_takes_priority_over_replaygain_for_album() {
        let song = song_with_tags(&[
            ("R128_ALBUM_GAIN", "-256"), // -1.0 dB at -23 LUFS
            ("REPLAYGAIN_ALBUM_GAIN", "+5.00 dB"),
        ]);
        let gain = song.file_tag_album_gain().unwrap();
        assert!((gain - 4.0).abs() < 1e-9, "R128 should take priority, got {gain}");
    }

    // --- Peak limiting ---

    #[test]
    fn boost_is_limited_by_the_peak() {
        // A peak of 0.5 leaves 6.02 dB of headroom.
        let song = song_with_tags(&[("REPLAYGAIN_TRACK_PEAK", "0.500000")]);
        assert!((song.limit_track_gain(9.0) - 6.0206).abs() < 1e-3);
        assert!((song.limit_track_gain(3.0) - 3.0).abs() < 1e-9);
    }

    #[test]
    fn peak_never_changes_a_cut_or_turns_a_boost_into_one() {
        let song = song_with_tags(&[("REPLAYGAIN_TRACK_PEAK", "1.2")]);
        assert!((song.limit_track_gain(-4.0) - (-4.0)).abs() < 1e-9);
        assert!(song.limit_track_gain(4.0).abs() < 1e-9);
    }

    #[test]
    fn missing_or_unusable_peak_leaves_the_gain() {
        for tags in [&[][..], &[("REPLAYGAIN_TRACK_PEAK", "0.0")], &[("REPLAYGAIN_TRACK_PEAK", "x")]] {
            assert!((song_with_tags(tags).limit_track_gain(4.0) - 4.0).abs() < 1e-9);
        }
    }

    #[test]
    fn album_gain_uses_the_album_peak_then_the_track_peak() {
        let both = song_with_tags(&[("REPLAYGAIN_ALBUM_PEAK", "1.0"), ("REPLAYGAIN_TRACK_PEAK", "0.5")]);
        assert!(both.limit_album_gain(4.0).abs() < 1e-9);
        let track_only = song_with_tags(&[("REPLAYGAIN_TRACK_PEAK", "0.5")]);
        assert!((track_only.limit_album_gain(9.0) - 6.0206).abs() < 1e-3);
    }

    // --- Track vs album independence ---

    #[test]
    fn track_and_album_gains_are_independent() {
        let song = song_with_tags(&[("REPLAYGAIN_TRACK_GAIN", "+3.14 dB"), ("REPLAYGAIN_ALBUM_GAIN", "-1.50 dB")]);
        let track = song.file_tag_track_gain().unwrap();
        let album = song.file_tag_album_gain().unwrap();
        assert!((track - 3.14).abs() < 1e-9);
        assert!((album - (-1.50)).abs() < 1e-9);
    }
}
