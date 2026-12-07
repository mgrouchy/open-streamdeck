use super::{
    preview::Preview,
    scratch::{Scratch, publish},
    slots,
};
use open_streamdeck::{artwork, layout::slot_file};
use std::{
    cell::RefCell,
    collections::HashMap,
    env, fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

fn preview(panel: &Path) -> io::Result<Preview> {
    let scratch = Scratch::new(&env::temp_dir())?;
    let bmp = scratch.0.join("preview.bmp");
    artwork::preview_bmp(panel, &bmp)?;
    Preview::decode(&fs::read(bmp)?)
}

// Any file without a usable batch output is converted again on its own, so one bad
// icon cannot fail the others and its error names it.
fn previews(panels: &[PathBuf]) -> Vec<io::Result<Preview>> {
    if panels.is_empty() {
        return vec![];
    }
    let batch = Scratch::new(&env::temp_dir()).and_then(|out| {
        artwork::preview_bmps(panels, &out.0)?;
        Ok(out)
    });
    panels
        .iter()
        .map(|panel| {
            let converted = batch.as_ref().ok().and_then(|out| {
                let bmp = out.0.join(panel.file_stem()?).with_extension("bmp");
                Preview::decode(&fs::read(bmp).ok()?).ok()
            });
            converted.map_or_else(|| preview(panel), Ok)
        })
        .collect()
}

// Device, inode, modification time and length. Renames keep it, so moving or swapping
// a key never reconverts its icon.
pub type Stamp = (u64, u64, SystemTime, u64);

thread_local! {
    // Each conversion spawns sips, so previews live for the editor's lifetime.
    static PREVIEWS: RefCell<HashMap<Stamp, Rc<Preview>>> = RefCell::default();
}

pub fn stamp(path: &Path) -> io::Result<Stamp> {
    let meta = fs::metadata(path)?;
    Ok((meta.dev(), meta.ino(), meta.modified()?, meta.len()))
}

pub fn cached(stamp: Stamp) -> Option<Rc<Preview>> {
    PREVIEWS.with_borrow(|p| p.get(&stamp).cloned())
}

// Converts panels in one batch and caches each preview under its stamp.
pub fn load(panels: &[(PathBuf, Stamp)]) -> Vec<io::Result<Rc<Preview>>> {
    let paths: Vec<_> = panels.iter().map(|(path, _)| path.clone()).collect();
    panels
        .iter()
        .zip(previews(&paths))
        .map(|((_, stamp), icon)| {
            let icon = Rc::new(icon?);
            PREVIEWS.with_borrow_mut(|p| p.insert(*stamp, icon.clone()));
            Ok(icon)
        })
        .collect()
}

// A panel JPEG converted from an image, ready to save.
pub struct Icon {
    _scratch: Scratch,
    temp: PathBuf,
    preview: Rc<Preview>,
    stamp: Stamp,
}

pub fn convert_icon(dir: &Path, image: &Path) -> io::Result<Icon> {
    let scratch = Scratch::new(dir)?;
    let temp = scratch.0.join("icon.jpg");
    artwork::panel_jpeg(image, &temp)?;
    let preview = Rc::new(preview(&temp)?);
    // Rename keeps the stamp; taking it from the private temp file avoids racing other writers.
    let stamp = stamp(&temp)?;
    Ok(Icon {
        _scratch: scratch,
        temp,
        preview,
        stamp,
    })
}

pub fn save_icon(dir: &Path, n: usize, icon: &Icon) -> io::Result<()> {
    slots::check(n)?;
    publish(dir, &icon.temp, &slot_file(dir, n, "jpg"))?;
    PREVIEWS.with_borrow_mut(|p| p.insert(icon.stamp, icon.preview.clone()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            describe::summary,
            model::{load, read},
        },
        *,
    };
    use open_streamdeck::layout::valid_jpeg;
    use std::fs::File;

    const JPEG: &[u8] = include_bytes!("../../../example/01.jpg");

    #[test]
    fn previews_convert_once_until_the_icon_changes() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let icon = dir.join("01.jpg");
        fs::write(&icon, JPEG).unwrap();
        let first = |dir| load(dir).unwrap().swap_remove(0).icon.unwrap();
        let converted = first(dir);
        assert!(Rc::ptr_eq(&converted, &first(dir)));
        let file = File::options().write(true).open(&icon).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        let changed = first(dir);
        assert!(!Rc::ptr_eq(&converted, &changed));
        assert!(Rc::ptr_eq(&changed, &first(dir)));
        fs::write(dir.join("source.jpg"), JPEG).unwrap();
        let icon = convert_icon(dir, &dir.join("source.jpg")).unwrap();
        save_icon(dir, 1, &icon).unwrap();
        let saved = first(dir);
        assert!(!Rc::ptr_eq(&changed, &saved) && Rc::ptr_eq(&saved, &icon.preview));
    }

    // One sips run converts a layout's icons; a bad one is reported on its own key.
    #[test]
    fn previews_convert_in_one_batch_and_fail_per_icon() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let eoi = JPEG.len() - 2;
        // Valid framing, but the scan data is gone: it passes the check, not the decoder.
        let mut corrupt = JPEG[..JPEG.windows(2).position(|w| w == [0xff, 0xda]).unwrap()].to_vec();
        corrupt.extend_from_slice(&JPEG[eoi..]);
        assert!(valid_jpeg(&corrupt));
        for n in [1, 2, 3, 4, 5, 6] {
            fs::write(
                slot_file(dir, n, "jpg"),
                if n == 3 { &corrupt[..] } else { JPEG },
            )
            .unwrap();
        }
        // Distinct files, so none of them is cached already.
        let mut tweak = JPEG.to_vec();
        tweak.insert(eoi, 0);
        fs::write(dir.join("06.jpg"), &tweak).unwrap();
        let keys = read(dir).unwrap();
        for (i, key) in keys[..6].iter().enumerate() {
            assert_eq!(key.icon.is_some(), i != 2, "{}", summary(key));
            assert_eq!(key.invalid(), i == 2, "{}", summary(key));
        }
        let alone = preview(&dir.join("01.jpg")).unwrap();
        let batched = keys[0].icon.as_ref().unwrap();
        assert_eq!(alone.pixels(), batched.pixels());
    }
}
