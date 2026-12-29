use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::browser::{Entry, is_audio, natural_cmp};
use crate::meta::{TagCache, TrackMeta};

#[derive(Default)]
struct Library(BTreeMap<String, BTreeMap<Option<String>, Vec<Entry>>>);

impl Library {
    fn add(&mut self, path: PathBuf, meta: &TrackMeta) {
        let name = meta.title.clone().unwrap_or_else(|| {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
        let mut artists: Vec<_> = meta.artists.iter().map(String::as_str).collect();
        if artists.is_empty() {
            artists.push(meta.artist.as_deref().unwrap_or("Unknown Artist"));
        }
        for artist in artists {
            self.0
                .entry(artist.to_owned())
                .or_default()
                .entry(meta.album.clone())
                .or_default()
                .push(Entry {
                    path: path.clone(),
                    name: name.clone(),
                    is_dir: false,
                    children: None,
                });
        }
    }

    fn finish(self) -> Vec<Entry> {
        let mut artists = Vec::new();
        for (artist, albums) in self.0 {
            let mut groups = Vec::new();
            for (album, songs) in albums {
                groups.push(group(album.unwrap_or_else(|| "Singles".into()), songs));
            }
            artists.push(group(artist, groups));
        }
        sort(&mut artists);
        artists
    }
}

fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| natural_cmp(&a.name, &b.name).then_with(|| a.path.cmp(&b.path)));
}

fn group(name: String, mut children: Vec<Entry>) -> Entry {
    sort(&mut children);
    Entry {
        name,
        path: PathBuf::new(),
        is_dir: true,
        children: Some(Arc::new(children)),
    }
}

pub fn scan(
    root: &Path,
    cache: &mut TagCache,
    cancelled: impl Fn() -> bool,
) -> std::io::Result<Vec<Entry>> {
    let mut library = Library::default();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        let files = match fs::read_dir(&dir) {
            Ok(files) => files,
            Err(e) if dir == root => return Err(e),
            Err(_) => continue,
        };
        for file in files.flatten() {
            if cancelled() {
                return Ok(Vec::new());
            }
            if file.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(kind) = file.file_type() else { continue };
            let path = file.path();
            // Never descend into directory symlinks, which can form cycles.
            if kind.is_dir() {
                pending.push(path);
            } else if is_audio(&path) && path.is_file() {
                cache.ensure([&path]);
                if let Some(meta) = cache.get(&path) {
                    library.add(path, meta);
                }
            }
        }
    }
    Ok(library.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_album_is_browsable_under_each_artist() {
        let mut library = Library::default();
        library.add(
            "song.flac".into(),
            &TrackMeta {
                artists: vec!["A".into(), "B".into()],
                artist: Some("A & B".into()),
                album: Some("Together".into()),
                ..Default::default()
            },
        );
        let artists = library.finish();
        assert_eq!(artists.len(), 2);
        for (artist, name) in artists.iter().zip(["A", "B"]) {
            assert_eq!(artist.name, name);
            let album = &artist.children.as_ref().unwrap()[0];
            assert_eq!(album.name, "Together");
            assert_eq!(
                album.children.as_ref().unwrap()[0].path,
                Path::new("song.flac")
            );
        }
    }

    #[test]
    fn groups_and_sorts_each_level() {
        let mut library = Library::default();
        for (artist, album, title) in [
            ("Zulu", None, "Solo"),
            ("alpha", None, "Demo"),
            ("alpha", Some("Blue"), "Z"),
            ("alpha", Some("Blue"), "a"),
        ] {
            library.add(
                format!("{title}.mp3").into(),
                &TrackMeta {
                    artist: Some(artist.into()),
                    album: album.map(str::to_owned),
                    title: Some(title.into()),
                    ..Default::default()
                },
            );
        }
        library.add("untagged.wav".into(), &TrackMeta::default());
        let artists = library.finish();
        let names = |rows: &[Entry]| rows.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&artists), ["alpha", "Unknown Artist", "Zulu"]);
        let albums = artists[0].children.as_ref().unwrap();
        assert_eq!(names(albums), ["Blue", "Singles"]);
        assert_eq!(names(albums[0].children.as_ref().unwrap()), ["a", "Z"]);
        assert_eq!(
            artists[1].children.as_ref().unwrap()[0]
                .children
                .as_ref()
                .unwrap()[0]
                .name,
            "untagged"
        );
    }
}
