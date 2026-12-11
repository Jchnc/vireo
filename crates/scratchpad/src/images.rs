//! The pictures of a drawing: kept as files beside it, one for each different picture, and
//! decoded and shrunk for the screen.
//!
//! A drawing's JSON names a picture by the name of its file, which is the hash of its bytes, so
//! pasting the same picture twice keeps one file and a drawing never holds the picture's pixels
//! itself.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};

/// The largest picture file that is taken in, in bytes.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// The most pixels a picture may have: what would take over a gigabyte once decoded is refused.
pub const MAX_PIXELS: u64 = 120_000_000;
/// The longest side of a picture as it is shown on screen, in pixels. A bigger picture is
/// shrunk to it, so that a photograph from a camera does not take a texture of its own size.
pub const DISPLAY_SIDE: u32 = 2048;

/// How many bytes of the hash a file's name keeps: 16, which is 32 digits.
const NAME_BYTES: usize = 16;
/// How long a picture's file is left alone after it was written or asked for, so that one that
/// is about to go on a drawing is not taken for one that is not on any.
const GRACE: Duration = Duration::from_secs(120);

/// What taking a picture in made of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    /// The name of its file in the drawing's folder of pictures.
    pub file: String,
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Whether the drawing already had the same picture, so that nothing was written.
    pub reused: bool,
}

/// A picture decoded for the screen.
#[derive(Clone, Debug)]
pub struct Decoded {
    /// The width of `rgba`, in pixels.
    pub width: u32,
    /// The height of `rgba`, in pixels.
    pub height: u32,
    /// The size the picture has in its file, which is more than `width` by `height` when it
    /// was shrunk.
    pub source: (u32, u32),
    /// The pixels, four bytes each, in rows from the top, not premultiplied.
    pub rgba: Vec<u8>,
}

/// The folder of the pictures of one drawing.
#[derive(Clone, Debug)]
pub struct ImageStore {
    dir: PathBuf,
}

/// The format of a picture from its first bytes, when Vireo can show it.
fn format_of(bytes: &[u8]) -> Option<(ImageFormat, &'static str)> {
    match image::guess_format(bytes).ok()? {
        ImageFormat::Png => Some((ImageFormat::Png, "png")),
        ImageFormat::Jpeg => Some((ImageFormat::Jpeg, "jpg")),
        ImageFormat::Gif => Some((ImageFormat::Gif, "gif")),
        ImageFormat::WebP => Some((ImageFormat::WebP, "webp")),
        ImageFormat::Bmp => Some((ImageFormat::Bmp, "bmp")),
        _ => None,
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

/// Whether `bytes` are a picture Vireo can show.
pub fn is_image(bytes: &[u8]) -> bool {
    format_of(bytes).is_some()
}

/// The width and height of a picture, read from its header without decoding it.
fn dimensions(bytes: &[u8], format: ImageFormat) -> io::Result<(u32, u32)> {
    ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .map_err(|err| invalid(&format!("the picture cannot be read: {err}")))
}

/// Whether `file` is a name [`ImageStore::add`] makes: no path in it that could lead out of the
/// folder.
fn is_file_name(file: &str) -> bool {
    let Some((stem, extension)) = file.split_once('.') else {
        return false;
    };
    stem.len() == NAME_BYTES * 2
        && stem
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(extension, "png" | "jpg" | "gif" | "webp" | "bmp")
}

impl ImageStore {
    /// The pictures kept in the folder `dir`, which is made when the first one is added.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Fails when the folder is there but is a link to another place. A project can commit the
    /// folder of the pictures of a drawing so, and pictures read from it, written to it or
    /// deleted from it would be those of somewhere else.
    fn check_folder(&self) -> io::Result<()> {
        if fs::symlink_metadata(&self.dir).is_ok() && !vireo_fs::is_plain_dir(&self.dir) {
            return Err(invalid("the folder of the pictures is a link"));
        }
        Ok(())
    }

    /// The file of a picture, or none for a name that is not one of a picture's.
    pub fn path(&self, file: &str) -> Option<PathBuf> {
        is_file_name(file).then(|| self.dir.join(file))
    }

    /// Keeps a picture, given as the bytes of its file, and tells which file it is in. The same
    /// picture again is the same file. Anything that is not a picture, or is too big, is
    /// refused.
    pub fn add(&self, bytes: &[u8]) -> io::Result<Added> {
        if bytes.len() > MAX_BYTES {
            return Err(invalid("the picture is too big"));
        }
        self.check_folder()?;
        let (format, extension) = format_of(bytes).ok_or_else(|| {
            invalid("this is not a picture Vireo shows: PNG, JPEG, GIF, WebP and BMP are")
        })?;
        let (width, height) = dimensions(bytes, format)?;
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
            return Err(invalid("the picture has too many pixels"));
        }
        // A BMP is not compressed, which is what the clipboard hands over: it is kept as a PNG,
        // the same picture in a tenth of the room.
        let png;
        let (bytes, extension) = if format == ImageFormat::Bmp {
            png = as_png(bytes)?;
            (png.as_slice(), "png")
        } else {
            (bytes, extension)
        };
        let mut name = String::with_capacity(NAME_BYTES * 2);
        for byte in Sha256::digest(bytes).iter().take(NAME_BYTES) {
            let _ = write!(name, "{byte:02x}");
        }
        let file = format!("{name}.{extension}");
        let path = self.dir.join(&file);
        let reused = fs::metadata(&path).is_ok_and(|have| have.len() == bytes.len() as u64);
        if reused {
            // It is wanted again, which a pruning that is under way must not miss.
            let _ = fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(SystemTime::now()));
        } else {
            fs::create_dir_all(&self.dir)?;
            vireo_fs::write_atomic(&path, bytes)?;
        }
        Ok(Added {
            file,
            width,
            height,
            reused,
        })
    }

    /// Deletes the files of pictures that are not among `keep`, which no drawing holds any more,
    /// and returns how many there were. A file that is newer than a couple of minutes stays,
    /// for it may be on its way to a drawing, and so does anything in the folder that is not a
    /// picture's file.
    pub fn prune(&self, keep: &HashSet<&str>) -> io::Result<usize> {
        if self.check_folder().is_err() {
            return Ok(0);
        }
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !is_file_name(name) || keep.contains(name) {
                continue;
            }
            let recent = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|written| SystemTime::now().duration_since(written).ok())
                .is_none_or(|age| age < GRACE);
            if !recent && fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        // A folder with nothing left in it goes too.
        let _ = fs::remove_dir(&self.dir);
        Ok(removed)
    }

    /// The bytes of a picture's file.
    pub fn read(&self, file: &str) -> io::Result<Vec<u8>> {
        let path = self
            .path(file)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        self.check_folder()?;
        vireo_fs::read_plain(&path, MAX_BYTES as u64)
    }

    /// Decodes a picture for the screen, shrunk to at most `max_side` pixels on its longer side.
    pub fn decode(&self, file: &str, max_side: u32) -> io::Result<Decoded> {
        decode(&self.read(file)?, max_side)
    }
}

/// Decodes a picture, shrunk to at most `max_side` pixels on its longer side, with its
/// proportions kept.
pub fn decode(bytes: &[u8], max_side: u32) -> io::Result<Decoded> {
    let (format, _) = format_of(bytes).ok_or_else(|| invalid("not a picture"))?;
    let (width, height) = dimensions(bytes, format)?;
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(invalid("the picture has too many pixels"));
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let mut picture = reader
        .decode()
        .map_err(|err| invalid(&format!("the picture cannot be decoded: {err}")))?;
    if width.max(height) > max_side {
        picture = shrink(&picture, max_side);
    }
    let rgba = picture.into_rgba8();
    Ok(Decoded {
        width: rgba.width(),
        height: rgba.height(),
        source: (width, height),
        rgba: rgba.into_raw(),
    })
}

/// A picture of any format Vireo reads, as the bytes of a PNG.
fn as_png(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let (format, _) = format_of(bytes).ok_or_else(|| invalid("not a picture"))?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let picture = reader
        .decode()
        .map_err(|err| invalid(&format!("the picture cannot be decoded: {err}")))?;
    let mut out = Cursor::new(Vec::new());
    picture
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|err| invalid(&format!("the picture cannot be kept: {err}")))?;
    Ok(out.into_inner())
}

/// `picture` made to fit a square of `side` pixels.
fn shrink(picture: &DynamicImage, side: u32) -> DynamicImage {
    picture.thumbnail(side, side)
}

#[cfg(test)]
mod tests {
    use image::{ImageBuffer, Rgba};
    use tempfile::TempDir;

    use super::*;

    /// A PNG of `width` by `height` pixels of one color.
    fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let picture: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_pixel(width, height, Rgba(color));
        let mut bytes = Cursor::new(Vec::new());
        picture
            .write_to(&mut bytes, ImageFormat::Png)
            .expect("encodes");
        bytes.into_inner()
    }

    fn store() -> (TempDir, ImageStore) {
        let dir = tempfile::tempdir().expect("a folder");
        let store = ImageStore::new(dir.path().join("plan.images"));
        (dir, store)
    }

    fn files(store: &ImageStore) -> usize {
        fs::read_dir(store.dir()).map_or(0, Iterator::count)
    }

    #[test]
    fn a_picture_is_kept_as_a_file_named_by_its_hash() {
        let (_dir, store) = store();
        let added = store.add(&png(3, 2, [255, 0, 0, 255])).expect("added");
        assert_eq!((added.width, added.height), (3, 2));
        assert!(!added.reused);
        assert_eq!(added.file.rsplit('.').next(), Some("png"));
        assert_eq!(added.file.len(), 32 + ".png".len());
        let path = store.path(&added.file).expect("a name of ours");
        assert!(path.is_file());
        assert_eq!(
            store.read(&added.file).expect("read"),
            fs::read(path).unwrap()
        );
    }

    #[test]
    fn a_bmp_is_kept_as_a_smaller_png_and_is_still_the_same_picture_twice() {
        let (_dir, store) = store();
        let picture: ImageBuffer<Rgba<u8>, _> =
            ImageBuffer::from_pixel(200, 100, Rgba([10, 120, 200, 255]));
        let mut bmp = Cursor::new(Vec::new());
        picture
            .write_to(&mut bmp, ImageFormat::Bmp)
            .expect("encodes");
        let bmp = bmp.into_inner();
        assert!(is_image(&bmp));
        let first = store.add(&bmp).expect("added");
        assert_eq!(first.file.rsplit('.').next(), Some("png"));
        assert_eq!((first.width, first.height), (200, 100));
        let kept = store.read(&first.file).expect("read");
        assert!(
            kept.len() < bmp.len() / 4,
            "{} of {}",
            kept.len(),
            bmp.len()
        );
        assert!(kept.starts_with(b"\x89PNG"));
        let second = store.add(&bmp).expect("added");
        assert_eq!(second.file, first.file);
        assert!(second.reused);
        let shown = store.decode(&first.file, DISPLAY_SIDE).expect("decoded");
        assert_eq!(&shown.rgba[..4], &[10, 120, 200, 255]);
    }

    #[test]
    fn the_same_picture_twice_is_one_file() {
        let (_dir, store) = store();
        let bytes = png(4, 4, [0, 0, 255, 255]);
        let first = store.add(&bytes).expect("added");
        let second = store.add(&bytes).expect("added");
        assert_eq!(first.file, second.file);
        assert!(!first.reused);
        assert!(second.reused);
        assert_eq!(files(&store), 1);
    }

    #[test]
    fn different_pictures_are_different_files() {
        let (_dir, store) = store();
        let a = store.add(&png(4, 4, [0, 0, 255, 255])).expect("added");
        let b = store.add(&png(4, 4, [0, 255, 0, 255])).expect("added");
        assert_ne!(a.file, b.file);
        assert_eq!(files(&store), 2);
    }

    #[test]
    fn what_is_not_a_picture_is_refused_and_leaves_nothing() {
        let (_dir, store) = store();
        assert!(store.add(b"just some text").is_err());
        assert!(store.add(&[]).is_err());
        // A header that says it is a PNG and holds nothing else.
        assert!(
            store
                .add(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])
                .is_err()
        );
        assert!(!store.dir().exists());
    }

    /// Makes a file look as if it was written long ago.
    fn age(store: &ImageStore, file: &str) {
        let old = SystemTime::now() - GRACE * 2;
        fs::File::options()
            .write(true)
            .open(store.path(file).expect("a name of ours"))
            .and_then(|file| file.set_modified(old))
            .expect("aged");
    }

    #[test]
    fn pictures_no_drawing_holds_are_pruned_once_they_are_not_new() {
        let (_dir, store) = store();
        let kept = store.add(&png(4, 4, [0, 0, 255, 255])).expect("added");
        let dropped = store.add(&png(4, 4, [0, 255, 0, 255])).expect("added");
        let fresh = store.add(&png(4, 4, [255, 0, 0, 255])).expect("added");
        fs::write(store.dir().join("notes.txt"), "mine").expect("written");
        age(&store, &kept.file);
        age(&store, &dropped.file);
        let keep: HashSet<&str> = [kept.file.as_str()].into();
        assert_eq!(store.prune(&keep).expect("pruned"), 1);
        assert!(store.path(&kept.file).expect("ours").is_file());
        assert!(!store.path(&dropped.file).expect("ours").exists());
        assert!(
            store.path(&fresh.file).expect("ours").is_file(),
            "too new to tell"
        );
        assert!(
            store.dir().join("notes.txt").is_file(),
            "not a picture's file"
        );
    }

    #[test]
    fn a_picture_that_is_added_again_is_new_again() {
        let (_dir, store) = store();
        let bytes = png(4, 4, [0, 0, 255, 255]);
        let first = store.add(&bytes).expect("added");
        age(&store, &first.file);
        let again = store.add(&bytes).expect("added");
        assert!(again.reused);
        assert_eq!(store.prune(&HashSet::new()).expect("pruned"), 0);
    }

    #[test]
    fn pruning_a_folder_that_is_not_there_is_nothing() {
        let (_dir, store) = store();
        assert_eq!(store.prune(&HashSet::new()).expect("pruned"), 0);
    }

    #[test]
    fn a_name_that_is_not_a_hash_leads_nowhere() {
        let (_dir, store) = store();
        for name in [
            "../secret.png",
            "a/b.png",
            "..",
            "",
            "x.png",
            "g".repeat(32).as_str(),
        ] {
            assert!(store.path(name).is_none(), "{name}");
            assert!(store.read(name).is_err(), "{name}");
        }
        let hash = "0123456789abcdef0123456789abcdef";
        assert!(store.path(&format!("{hash}.png")).is_some());
        assert!(store.path(&format!("{hash}.exe")).is_none());
        assert!(
            store
                .path(&format!("{}.png", hash.to_uppercase()))
                .is_none()
        );
    }

    #[test]
    fn a_big_picture_is_shrunk_for_the_screen_with_its_proportions() {
        let (_dir, store) = store();
        let added = store.add(&png(400, 100, [10, 20, 30, 255])).expect("added");
        let shown = store.decode(&added.file, 100).expect("decoded");
        assert_eq!(shown.source, (400, 100));
        assert_eq!((shown.width, shown.height), (100, 25));
        assert_eq!(shown.rgba.len(), 100 * 25 * 4);
        assert_eq!(&shown.rgba[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn a_small_picture_is_not_enlarged() {
        let shown = decode(&png(8, 6, [1, 2, 3, 255]), DISPLAY_SIDE).expect("decoded");
        assert_eq!((shown.width, shown.height), (8, 6));
        assert_eq!(shown.source, (8, 6));
    }

    #[test]
    fn transparency_is_kept() {
        let shown = decode(&png(2, 2, [9, 9, 9, 0]), DISPLAY_SIDE).expect("decoded");
        assert_eq!(shown.rgba[3], 0);
    }

    #[test]
    fn pictures_that_are_the_formats_shown_are_recognized() {
        assert!(is_image(&png(1, 1, [0, 0, 0, 255])));
        assert!(!is_image(b"<svg></svg>"));
        assert!(!is_image(b"%PDF-1.7"));
    }
}
