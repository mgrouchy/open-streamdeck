use open_streamdeck::layout::{KEYS, MARKER, REPORT};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn check_location(path: &Path) -> io::Result<()> {
    if path.ancestors().any(|p| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("sdProfile"))
    }) {
        return Err(io::Error::other(
            "edit an imported copy, not an Elgato profile",
        ));
    }
    Ok(())
}

fn is_page(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(open_streamdeck::layout::child_layout)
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

fn is_layout(dir: &Path) -> bool {
    if dir.join(MARKER).is_file() || dir.join(REPORT).is_file() {
        return true;
    }
    fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|e| {
            let name = e.file_name();
            let Some((n, ext)) = name.to_str().and_then(|s| s.split_once('.')) else {
                return false;
            };
            n.len() == 2
                && n.bytes().all(|b| b.is_ascii_digit())
                && n.parse().is_ok_and(|n| (1..=KEYS).contains(&n))
                && matches!(ext, "jpg" | "action")
                && e.path().is_file()
        })
    })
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
        let mut profile = layout;
        if let Some(parent) = layout.parent()
            && is_page(layout)
            && parent.join(REPORT).is_file()
        {
            profile = parent;
        }
        let mut library = Self::at(
            profile
                .parent()
                .ok_or_else(|| io::Error::other("expected a profile with a parent directory"))?,
        )?;
        library.initial = Some(profile.to_owned());
        Ok(library)
    }

    pub fn layouts(&self) -> io::Result<Vec<PathBuf>> {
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
            let mut pages = if p.join(REPORT).is_file() {
                child_dirs(&p)?
            } else {
                vec![]
            };
            pages.retain(|p| is_page(p));
            pages.sort();
            result.push(p);
            result.extend(pages);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovers_layouts_and_pages_not_unrelated_dirs_or_links() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("deck-library-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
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
        assert_eq!(lib.root, root);
        assert_eq!(lib.layouts().unwrap(), expected);
        assert!(
            Library::for_layout(&root.join("Old"))
                .unwrap()
                .layouts()
                .unwrap()
                .contains(&root.join("Old"))
        );
        assert!(Library::at(&root.join("vendor.sdProfile")).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
