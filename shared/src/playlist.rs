//! The videos of one folder, in name order.

use std::io;
use std::path::{Path, PathBuf};

const EXTENSIONS: [&str; 6] = ["mp4", "mkv", "mov", "webm", "wmv", "m4v"];

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(extension)))
}

/// Read again for each change, so added and removed files count at once.
pub fn videos(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut videos: Vec<PathBuf> = std::fs::read_dir(folder)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_video(path) && path.is_file())
        .collect();
    videos.sort_by_cached_key(|path| {
        let name = path.to_string_lossy().to_lowercase();
        (natural(&name), name)
    });
    Ok(videos)
}

/// One run of digits or of other characters. The order of the variants and
/// fields is the sort order: numbers by value, and before letters.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// Digits without leading zeros, after their count.
    Number(usize, String),
    Text(String),
}

/// Sorts `clip 2` before `clip 10`, as Explorer does.
fn natural(name: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut rest = name;
    while let Some(first) = rest.chars().next() {
        let digits = first.is_ascii_digit();
        let end = rest
            .find(|c: char| c.is_ascii_digit() != digits)
            .unwrap_or(rest.len());
        let (run, after) = rest.split_at(end);
        parts.push(if digits {
            let value = run.trim_start_matches('0');
            Part::Number(value.len(), value.to_owned())
        } else {
            Part::Text(run.to_owned())
        });
        rest = after;
    }
    parts
}

/// Windows ignores case in paths, so `D:\A.mp4` and `d:\a.MP4` are one file.
/// `Path` ignores a separator at the end.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    a == b || lower(a) == lower(b)
}

pub fn contains(videos: &[PathBuf], video: &Path) -> bool {
    videos.iter().any(|path| same_path(path, video))
}

/// The video after `current`, or the first when `current` is not in the list.
/// `None` when there is no other video.
pub fn next<'a>(videos: &'a [PathBuf], current: Option<&Path>) -> Option<&'a PathBuf> {
    let is_current = |path: &PathBuf| current.is_some_and(|current| same_path(path, current));
    let position = videos.iter().position(is_current);
    let next = videos.get(position.map_or(0, |at| (at + 1) % videos.len()))?;
    (!is_current(next)).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_wraps_and_skips_nothing_to_change_to() {
        let list = [PathBuf::from("a.mp4"), PathBuf::from("b.mp4")];
        assert_eq!(next(&list, Some(Path::new("a.mp4"))), Some(&list[1]));
        assert_eq!(next(&list, Some(Path::new("b.mp4"))), Some(&list[0]));
        assert_eq!(next(&list, Some(Path::new("gone.mp4"))), Some(&list[0]));
        assert_eq!(next(&list, None), Some(&list[0]));
        assert_eq!(next(&list[..1], Some(Path::new("a.mp4"))), None);
        assert_eq!(next(&[], Some(Path::new("a.mp4"))), None);
    }

    #[test]
    fn only_videos_count() {
        assert!(is_video(Path::new("a.MP4")));
        assert!(!is_video(Path::new("a.gif")));
        assert!(!is_video(Path::new("mp4")));
    }

    #[test]
    fn next_ignores_case() {
        let list = [PathBuf::from(r"D:\V\a.mp4"), PathBuf::from(r"D:\V\b.mp4")];
        assert_eq!(next(&list, Some(Path::new(r"d:\v\A.MP4"))), Some(&list[1]));
        assert_eq!(next(&list[..1], Some(Path::new(r"d:\v\A.MP4"))), None);
        assert!(contains(&list, Path::new(r"d:\v\B.mp4")));
    }

    #[test]
    fn a_folder_is_the_same_with_a_separator_at_the_end() {
        assert!(same_path(Path::new(r"D:\Videos"), Path::new(r"d:\videos\")));
        assert!(!same_path(
            Path::new(r"D:\Videos"),
            Path::new(r"D:\Videos\a")
        ));
    }

    #[test]
    fn numbers_sort_by_value() {
        let mut names = [
            "clip 10", "clip 2", "clip", "clip 02b", "a", "10", "9", "2 b",
        ];
        names.sort_by_key(|name| natural(name));
        assert_eq!(
            names,
            [
                "2 b", "9", "10", "a", "clip", "clip 2", "clip 02b", "clip 10"
            ]
        );
    }

    #[test]
    fn an_unreadable_folder_is_not_an_empty_one() {
        assert!(videos(Path::new(r"Z:\no\such\folder")).is_err());
    }
}
