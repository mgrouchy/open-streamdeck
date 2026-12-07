use open_streamdeck::layout::{
    Binding, KEYS, MARKER, REPORT, arguments, child_layout, family_root, in_elgato_profile,
    slot_file,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn check_location(path: &Path) -> io::Result<()> {
    if in_elgato_profile(path) {
        return Err(io::Error::other(
            "edit an imported copy, not an Elgato profile",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Profile,
    Page,
    Folder,
}

// "page-02" is page 2 and "folder-01" folder 1: the kind, and the number without
// leading zeros.
fn child(name: &str) -> Option<(Kind, &str)> {
    if !child_layout(name) {
        return None;
    }
    let (kind, n) = name.split_once('-')?;
    let kind = match kind {
        "page" => Kind::Page,
        "folder" => Kind::Folder,
        _ => return None,
    };
    let n = n.trim_start_matches('0');
    Some((kind, if n.is_empty() { "0" } else { n }))
}

fn label(kind: Kind, n: &str) -> String {
    let kind = if kind == Kind::Folder {
        "Folder"
    } else {
        "Page"
    };
    format!("{kind} {n}")
}

// "page-02" reads as "Page 2" and "folder-01" as "Folder 1".
pub fn child_label(name: &str) -> Option<String> {
    child(name).map(|(kind, n)| label(kind, n))
}

// A layout path relative to the library, with generated child names spelled out.
pub fn title(relative: &Path) -> String {
    let parts: Vec<_> = relative
        .iter()
        .map(|part| {
            let part = part.to_string_lossy();
            child_label(&part).unwrap_or_else(|| part.into_owned())
        })
        .collect();
    parts.join(" / ")
}

fn child_dirs(dir: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_type().is_ok_and(|t| t.is_dir())
                && !e.file_name().to_string_lossy().starts_with('.')
                && check_location(&e.path()).is_ok()
        })
        .map(|e| e.path())
        .collect())
}

// Bit n - 1 is set when key n has an action or image file. Kept Elgato settings alone do
// not count: this is the key count the library shows for a layout.
fn slots(dir: &Path) -> u16 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries.filter_map(Result::ok).fold(0, |used, e| {
        let name = e.file_name();
        let Some((n, ext)) = name.to_str().and_then(|s| s.split_once('.')) else {
            return used;
        };
        if n.len() == 2
            && n.bytes().all(|b| b.is_ascii_digit())
            && matches!(ext, "jpg" | "action")
            && let Ok(n @ 1..=KEYS) = n.parse::<usize>()
            && e.path().is_file()
        {
            used | 1 << (n - 1)
        } else {
            used
        }
    })
}

fn is_layout(dir: &Path) -> bool {
    dir.join(MARKER).is_file() || dir.join(REPORT).is_file() || slots(dir) != 0
}

// Keys in `dir` whose binding opens a folder, with the folder's directory name.
fn folder_keys(dir: &Path) -> Vec<(usize, String)> {
    (1..=KEYS)
        .filter_map(|n| {
            let text = fs::read_to_string(slot_file(dir, n, "action")).ok()?;
            match Binding::parse(&arguments(&text).ok()?)? {
                Binding::Folder(target) => Some((n, target.to_owned())),
                _ => None,
            }
        })
        .collect()
}

pub struct Entry {
    pub path: PathBuf,
    pub label: String,
    pub kind: Kind,
    pub parent: Option<usize>,
    pub keys: usize,
    pub imported: bool,
    // The key that opens a folder, such as "key 03" or "Page 2, key 05".
    pub opener: Option<String>,
}

impl Entry {
    fn new(path: PathBuf, label: String, kind: Kind, parent: Option<usize>) -> Self {
        Self {
            kind,
            keys: slots(&path).count_ones() as usize,
            imported: path.join(REPORT).is_file(),
            path,
            label,
            parent,
            opener: None,
        }
    }
    pub fn folder(&self) -> bool {
        self.kind == Kind::Folder
    }
}

pub struct Library {
    pub root: PathBuf,
    // Explicit edit also accepts empty legacy layouts without a marker.
    initial: Option<PathBuf>,
}

impl Library {
    pub fn at(root: &Path) -> io::Result<Self> {
        let root = root.canonicalize().map_err(|e| {
            io::Error::new(e.kind(), format!("profile library {}: {e}", root.display()))
        })?;
        check_location(&root)?;
        Ok(Self {
            root,
            initial: None,
        })
    }

    pub fn for_layout(layout: &Path) -> io::Result<Self> {
        let profile = family_root(layout);
        let mut library = Self::at(
            profile
                .parent()
                .ok_or_else(|| io::Error::other("expected a profile with a parent directory"))?,
        )?;
        library.initial = Some(profile.to_owned());
        Ok(library)
    }

    // Profiles by name, each followed by its imported pages in order, then its folders.
    pub fn entries(&self) -> io::Result<Vec<Entry>> {
        let mut profiles = child_dirs(&self.root)?;
        profiles.retain(|p| is_layout(p));
        if let Some(p) = &self.initial
            && p.is_dir()
            && !profiles.contains(p)
        {
            profiles.push(p.clone());
        }
        profiles.sort();
        let mut result = vec![];
        for p in profiles {
            let parent = result.len();
            let name = p.file_name().unwrap_or_default().to_string_lossy().into();
            let profile = Entry::new(p, name, Kind::Profile, None);
            let imported = profile.imported;
            result.push(profile);
            if !imported {
                continue;
            }
            let mut children: Vec<_> = child_dirs(&result[parent].path)?
                .into_iter()
                .filter_map(|path| {
                    let (kind, n) = child(path.file_name()?.to_str()?)?;
                    Some((kind, n.to_owned(), path))
                })
                .collect();
            children.sort_by_cached_key(|(kind, n, _)| (*kind, n.len(), n.clone()));
            for (kind, n, path) in children {
                result.push(Entry::new(path, label(kind, &n), kind, Some(parent)));
            }
            for i in parent..result.len() {
                for (n, target) in folder_keys(&result[i].path) {
                    let opener = if i == parent {
                        format!("key {n:02}")
                    } else {
                        format!("{}, key {n:02}", result[i].label)
                    };
                    if let Some(folder) = result[parent..]
                        .iter_mut()
                        .find(|e| e.path.file_name().is_some_and(|f| f == target.as_str()))
                    {
                        folder.opener.get_or_insert(opener);
                    }
                }
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_streamdeck::testing::TempDir;

    #[test]
    fn discovers_layouts_and_pages_not_unrelated_dirs_or_links() {
        let root = TempDir::new("deck-library");
        for dir in [
            "A/page-02",
            "A/Images",
            "B",
            "C",
            "Old",
            "vendor.sdProfile",
            ".hidden",
            "other",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for f in [
            "A/MIGRATION.txt",
            "B/15.jpg",
            "C/.deck-profile",
            ".hidden/02.action",
            "vendor.sdProfile/01.action",
            "other/16.action",
        ] {
            fs::write(root.join(f), []).unwrap();
        }
        std::os::unix::fs::symlink(root.join("B"), root.join("alias")).unwrap();
        let expected = ["A", "A/page-02", "B", "C"].map(|p| root.join(p));
        let lib = Library::for_layout(&root.join("A/page-02")).unwrap();
        assert_eq!(lib.root, *root);
        let paths = |lib: &Library| -> Vec<_> {
            lib.entries().unwrap().into_iter().map(|e| e.path).collect()
        };
        assert_eq!(paths(&lib), expected);
        assert!(
            paths(&Library::for_layout(&root.join("Old")).unwrap()).contains(&root.join("Old"))
        );
        assert!(Library::at(&root.join("vendor.sdProfile")).is_err());
    }

    #[test]
    fn groups_pages_then_folders_under_their_profile_with_human_labels() {
        let root = TempDir::new("deck-tree");
        for dir in ["Imported/folder-01", "Imported/page-10", "Imported/page-02"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for (file, text) in [
            ("Imported/MIGRATION.txt", ""),
            ("Imported/01.action", "deck:blank\n"),
            ("Imported/01.jpg", ""),
            ("Imported/page-02/05.action", "deck:folder\nfolder-01\n"),
            ("Imported/page-10/03.action", "deck:folder\nfolder-01\n"),
            ("Native/04.action", "/bin/true\n"),
            ("Native/09.jpg", ""),
        ] {
            fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            fs::write(root.join(file), text).unwrap();
        }
        let entries = Library::at(&root).unwrap().entries().unwrap();
        let rows: Vec<_> = entries
            .iter()
            .map(|e| (e.label.as_str(), e.parent, e.keys, e.opener.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Imported", None, 1, None),
                ("Page 2", Some(0), 1, None),
                ("Page 10", Some(0), 1, None),
                ("Folder 1", Some(0), 0, Some("Page 2, key 05")),
                ("Native", None, 2, None),
            ]
        );
        assert!(entries[3].folder() && !entries[1].folder() && entries[0].imported);
        assert_eq!(
            title(Path::new("Imported/folder-01")),
            "Imported / Folder 1"
        );
        assert_eq!(title(Path::new("page-02x/page-007")), "page-02x / Page 7");
    }
}
