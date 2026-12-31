//! Mixes held in one file, or one per side or part: the whole tracklist is
//! here, but the file count says nothing about missing tracks.
//!
//! Read from the folders on every call and never stored, like lyrics: a
//! tracklist or a category added later counts straight away, `track_count`
//! stays the true number of files, and nothing here is ever published.

use crate::{disc_subdirs, is_audio, is_video};
use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::AudioFile;
use lofty::probe::Probe;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// With no tracklist, a file this long in a release filed as a mix is the mix.
/// Length alone is not enough: some single tracks run 30 to 40 minutes.
const MIN_MIX: Duration = Duration::from_secs(30 * 60);

/// Tracks listed in an `.ndj` file (nplay `schema/ndj-v1.md`): every line that
/// is not blank, less the `[name:…]` headers before the first track.
fn ndj_tracks(text: &str) -> usize {
    let mut n = 0;
    for line in text.trim_start_matches('\u{feff}').split(['\r', '\n']) {
        let line = line.trim();
        if line.is_empty() || (n == 0 && is_header(line)) {
            continue;
        }
        n += 1;
    }
    n
}

/// `[ar:…]`. A time (`[03:12.40]`) starts with a digit, so it is not one.
fn is_header(line: &str) -> bool {
    line.strip_prefix('[')
        .and_then(|l| l.strip_suffix(']'))
        .and_then(|l| l.split_once(':'))
        .is_some_and(|(name, _)| {
            let mut c = name.chars();
            c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '#')
                && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
        })
}

/// The release's audio and video files, disc subfolders included.
fn media_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for d in std::iter::once(dir.to_path_buf()).chain(disc_subdirs(dir)) {
        let Ok(entries) = std::fs::read_dir(d) else { continue };
        found.extend(entries.flatten().map(|e| e.path()).filter(|p| {
            let hidden = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
            !hidden && (is_audio(p) || is_video(p)) && p.is_file()
        }));
    }
    found
}

/// None when the length can't be read (lofty has no AVI or Matroska support).
fn duration(file: &Path) -> Option<Duration> {
    let opts = ParseOptions::new()
        .parsing_mode(ParsingMode::Relaxed)
        .read_cover_art(false);
    let tagged = Probe::open(file).ok()?.options(opts).read().ok()?;
    Some(tagged.properties().duration())
}

/// What the catalogue says about a release.
struct Expected<'a> {
    tracks: usize,
    discs: Option<usize>,
    category: Option<&'a str>,
}

/// How many files hold this whole mix, or None when it is not one, or only part
/// of it is here.
///
/// The tracklists decide when every file has one: together they must list most
/// of the expected tracks, so one side of a tape does not pass for both. "Most",
/// because a tracklist and Discogs seldom agree line for line. With no
/// tracklists, a release filed as a mix is whole when every file is long and
/// there is a file for each disc (Discogs counts the tapes or sides there).
fn whole_mix(dir: &Path, want: &Expected) -> Option<usize> {
    let files = media_files(dir);
    // Fewer than two tracks to a file is an album, or a series of mixes counted
    // one track each: there a missing file is a missing track.
    if files.is_empty() || want.tracks < files.len() * 2 {
        return None;
    }
    let lists: Vec<usize> = files
        .iter()
        .filter_map(|f| std::fs::read(f.with_extension("ndj")).ok())
        .map(|b| ndj_tracks(&String::from_utf8_lossy(&b)))
        .filter(|&n| n > 0)
        .collect();
    let whole = if lists.len() == files.len() {
        lists.iter().sum::<usize>() * 4 >= want.tracks * 3
    } else {
        want.category == Some("mix")
            && files.len() >= want.discs.unwrap_or(1)
            && files.iter().all(|f| duration(f).is_some_and(|d| d >= MIN_MIX))
    };
    whole.then_some(files.len())
}

/// Release id → number of files, for the mixes that are all here. Only releases
/// that would otherwise look short of tracks are looked at.
pub fn whole_mixes(conn: &Connection) -> rusqlite::Result<HashMap<i64, usize>> {
    let mut stmt = conn.prepare(
        "SELECT id, file_path, track_total, disc_total, category FROM main.releases \
         WHERE file_path IS NOT NULL AND file_path <> '' \
           AND track_total >= 2 * MAX(COALESCE(track_count, 0), 1)",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, dir, tracks, discs, category)| {
            let want = Expected {
                tracks: usize::try_from(tracks).ok()?,
                discs: discs.and_then(|d| usize::try_from(d).ok()),
                category: category.as_deref(),
            };
            Some((id, whole_mix(Path::new(&dir), &want)?))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A folder under temp, removed when dropped.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let d = std::env::temp_dir().join(format!("ndisc-mix-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            for (f, body) in files {
                let p = d.join(f);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, body).unwrap();
            }
            Dir(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A silent 8-bit mono WAV of `secs` at 100 Hz.
    fn wav(secs: u32) -> Vec<u8> {
        let n = secs * 100;
        let mut v = b"RIFF".to_vec();
        v.extend((36 + n).to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(100u32.to_le_bytes());
        v.extend(100u32.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(8u16.to_le_bytes());
        v.extend(b"data");
        v.extend(n.to_le_bytes());
        v.resize(v.len() + n as usize, 128);
        v
    }

    const LIST: &[u8] = b"One - A\nTwo - B\n";

    #[test]
    fn counts_the_tracks_of_a_tracklist() {
        let t = "\u{feff}[ar:Rob Hall]\r\n[ti:Vacant]\r\n\r\n[00:00.00]a - b\r\nc - d\r\n[72:30.00]e\r\n";
        assert_eq!(ndj_tracks(t), 3);
        // After the first track a bracketed line is a track, not a header.
        assert_eq!(ndj_tracks("one\n[x:y]\n"), 2);
        assert_eq!(ndj_tracks("[ar:Only headers]\n"), 0);
        assert_eq!(ndj_tracks(""), 0);
    }

    fn want(tracks: usize, discs: Option<usize>, category: Option<&str>) -> Expected<'_> {
        Expected { tracks, discs, category }
    }

    #[test]
    fn a_tracklist_beside_the_only_file_makes_a_mix() {
        let video = Dir::new("video", &[("m.mp4", b"x"), ("m.ndj", LIST), ("cover.jpg", b"x"), ("._m.mp4", b"x")]);
        assert_eq!(whole_mix(&video.0, &want(2, None, None)), Some(1));
        let disc = Dir::new("disc", &[("CD1/m.flac", b"x"), ("CD1/m.ndj", LIST)]);
        assert_eq!(whole_mix(&disc.0, &want(2, None, None)), Some(1));
        // One file off a two-disc release, with every track listed, is whole.
        assert_eq!(whole_mix(&video.0, &want(2, Some(2), None)), Some(1));
    }

    #[test]
    fn a_tracklist_that_does_not_fit_makes_no_mix() {
        let other = Dir::new("other", &[("m.mp4", b"x"), ("n.ndj", LIST)]);
        assert_eq!(whole_mix(&other.0, &want(2, None, None)), None);
        let empty = Dir::new("empty", &[("m.mp4", b"x"), ("m.ndj", b"[ar:Someone]\n")]);
        assert_eq!(whole_mix(&empty.0, &want(2, None, None)), None);
        assert_eq!(whole_mix(Path::new("/nonexistent/ndisc-mix"), &want(9, None, Some("mix"))), None);
    }

    #[test]
    fn a_tracklist_may_differ_a_little_from_discogs() {
        let nine = Dir::new("nine", &[("m.mp4", b"x"), ("m.ndj", "a - b\n".repeat(9).as_bytes())]);
        assert_eq!(whole_mix(&nine.0, &want(8, None, None)), Some(1));
        assert_eq!(whole_mix(&nine.0, &want(12, None, None)), Some(1));
        assert_eq!(whole_mix(&nine.0, &want(13, None, None)), None);
    }

    #[test]
    fn one_listed_side_is_not_the_whole_release() {
        let side = "a - b\n".repeat(15);
        let long = wav(30 * 60);
        let a = Dir::new("side-a", &[("a.wav", &long), ("a.ndj", side.as_bytes())]);
        // Even with the disc count unknown and the file long: the list says so.
        assert_eq!(whole_mix(&a.0, &want(31, None, Some("mix"))), None);
        let both = Dir::new(
            "sides",
            &[("a.flac", b"x"), ("a.ndj", side.as_bytes()), ("b.flac", b"x"), ("b.ndj", side.as_bytes())],
        );
        assert_eq!(whole_mix(&both.0, &want(31, Some(2), None)), Some(2));
    }

    #[test]
    fn length_counts_only_for_a_release_filed_as_a_mix() {
        let long = Dir::new("long", &[("m.wav", &wav(30 * 60))]);
        assert_eq!(whole_mix(&long.0, &want(9, None, Some("mix"))), Some(1));
        assert_eq!(whole_mix(&long.0, &want(9, None, Some("single"))), None);
        assert_eq!(whole_mix(&long.0, &want(9, None, None)), None);
        let short = Dir::new("short", &[("m.wav", &wav(30 * 60 - 1))]);
        assert_eq!(whole_mix(&short.0, &want(9, None, Some("mix"))), None);
        let unreadable = Dir::new("bad", &[("m.avi", b"x")]);
        assert_eq!(whole_mix(&unreadable.0, &want(9, None, Some("mix"))), None);
    }

    #[test]
    fn unlisted_sides_must_all_be_here_and_long() {
        let long = wav(30 * 60);
        let mix = |discs| want(31, discs, Some("mix"));
        let a = Dir::new("long-a", &[("a.wav", &long)]);
        assert_eq!(whole_mix(&a.0, &mix(Some(2))), None);
        let both = Dir::new("long-ab", &[("a.wav", &long), ("b.wav", &long)]);
        assert_eq!(whole_mix(&both.0, &mix(Some(2))), Some(2));
        let bonus = Dir::new("bonus", &[("a.wav", &long), ("b.wav", &wav(300))]);
        assert_eq!(whole_mix(&bonus.0, &mix(None)), None);
    }

    #[test]
    fn a_series_of_mixes_can_be_missing_one() {
        let long = wav(30 * 60);
        let s = Dir::new("series", &[("1.wav", &long), ("1.ndj", LIST), ("2.wav", &long), ("2.ndj", LIST)]);
        assert_eq!(whole_mix(&s.0, &want(3, None, Some("mix"))), None);
    }

    #[test]
    fn videos_count_towards_the_expected_tracks() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE releases (id INTEGER PRIMARY KEY, file_path TEXT, category TEXT, \
             track_count INTEGER, video_count INTEGER, track_total INTEGER, disc_total INTEGER); \
             INSERT INTO releases (id, track_count, video_count, track_total) VALUES \
             (1, 15, 1, 16), (2, 3, 4, 6), (3, 1, 1, 3), (4, 9, 0, 10), (5, 9, NULL, 10), (6, 17, 1, 17)",
        )
        .unwrap();
        assert_eq!(crate::incomplete_ids(&c, None).unwrap(), vec![3, 4, 5]);
    }

    #[test]
    fn only_releases_that_look_short_are_mixes() {
        let d = Dir::new("db", &[("m.mp4", b"x"), ("m.ndj", LIST)]);
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE releases (id INTEGER PRIMARY KEY, file_path TEXT, category TEXT, \
             track_count INTEGER, track_total INTEGER, disc_total INTEGER)",
        )
        .unwrap();
        let path = d.0.to_str().unwrap();
        for (id, dir, count, total) in [
            (1, Some(path), Some(0), Some(2)),
            (2, Some(path), None, Some(2)),
            (3, Some(path), Some(0), None),
            (4, Some(path), Some(2), Some(2)),
            (5, None, Some(0), Some(2)),
        ] {
            c.execute(
                "INSERT INTO releases (id, file_path, track_count, track_total) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![id, dir, count, total],
            )
            .unwrap();
        }
        assert_eq!(whole_mixes(&c).unwrap(), HashMap::from([(1, 1), (2, 1)]));
    }
}
