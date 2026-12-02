//! `cargo xtask icon`: draws the application icon, `crates/app/resources/vireo.ico`,
//! from the two SVG files beside it.
//!
//! The large sizes come from `icon.svg`, with its gloss and fine shadow; the
//! small ones from `icon-small.svg`, whose bird is bigger and bolder so that
//! it still reads at 16 pixels. The file is committed, so building Vireo
//! needs no more than `cargo`.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

/// The sizes the icon file holds, which the shell picks from by where it
/// shows the icon.
const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The largest size drawn from the small design.
const LAST_SMALL: u32 = 32;

/// Where the designs are.
fn resources(root: &Path) -> std::path::PathBuf {
    root.join("crates").join("app").join("resources")
}

/// The icon as a PNG at each of `sizes`, each from the design that suits it.
pub fn pngs(root: &Path, sizes: &[u32]) -> Result<Vec<(u32, Vec<u8>)>> {
    let resources = resources(root);
    let large = read(&resources.join("icon.svg"))?;
    let small = read(&resources.join("icon-small.svg"))?;
    sizes
        .iter()
        .map(|&size| {
            let design = if size <= LAST_SMALL { &small } else { &large };
            render(design, size).map(|png| (size, png))
        })
        .collect()
}

/// The icon as a PNG at each of `sizes`, drawn the way macOS wants an icon: the tile fills 80% of
/// the square and a clear margin is left around it, which the system's own icons have, and which
/// keeps Vireo from looking larger than the applications beside it in the Dock.
pub fn padded_pngs(root: &Path, sizes: &[u32]) -> Result<Vec<(u32, Vec<u8>)>> {
    let resources = resources(root);
    let large = read(&resources.join("icon.svg"))?;
    let small = read(&resources.join("icon-small.svg"))?;
    sizes
        .iter()
        .map(|&size| {
            let design = if size <= LAST_SMALL { &small } else { &large };
            render_padded(design, size).map(|png| (size, png))
        })
        .collect()
}

pub fn run(root: &Path) -> Result<()> {
    let resources = resources(root);
    let images = pngs(root, &SIZES)?;
    let target = resources.join("vireo.ico");
    fs::write(&target, ico(&images))
        .with_context(|| format!("could not write {}", target.display()))?;
    println!("wrote {} ({} sizes)", target.display(), images.len());
    Ok(())
}

fn read(path: &Path) -> Result<Tree> {
    let text =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    Tree::from_str(&text, &Options::default()).map_err(|err| anyhow!("{}: {err}", path.display()))
}

/// How much of the square the tile fills in an icon of macOS: 824 of 1024 points.
const TILE_SHARE: f32 = 824.0 / 1024.0;

/// The drawing as a PNG of `size` pixels square, with a margin around it.
fn render_padded(tree: &Tree, size: u32) -> Result<Vec<u8>> {
    let mut pixmap = Pixmap::new(size, size).ok_or_else(|| anyhow!("cannot draw {size} pixels"))?;
    #[expect(clippy::cast_precision_loss, reason = "sizes are small")]
    let pixels = size as f32;
    let scale = pixels * TILE_SHARE / tree.size().width();
    let margin = pixels * (1.0 - TILE_SHARE) / 2.0;
    resvg::render(
        tree,
        Transform::from_scale(scale, scale).post_translate(margin, margin),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|err| anyhow!("cannot encode the icon: {err}"))
}

/// The drawing as a PNG of `size` pixels square.
fn render(tree: &Tree, size: u32) -> Result<Vec<u8>> {
    let mut pixmap = Pixmap::new(size, size).ok_or_else(|| anyhow!("cannot draw {size} pixels"))?;
    #[expect(clippy::cast_precision_loss, reason = "sizes are small")]
    let scale = size as f32 / tree.size().width();
    resvg::render(
        tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|err| anyhow!("cannot encode the icon: {err}"))
}

/// An icon file of PNG images, which Windows reads from Vista on.
fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    const HEADER: usize = 6;
    const ENTRY: usize = 16;
    let mut file = Vec::new();
    file.extend_from_slice(&0_u16.to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(
        &u16::try_from(images.len())
            .unwrap_or(u16::MAX)
            .to_le_bytes(),
    );
    let mut offset = HEADER + ENTRY * images.len();
    for (size, png) in images {
        // A side of 256 is written as 0.
        let side = u8::try_from(*size).unwrap_or(0);
        file.extend_from_slice(&[side, side, 0, 0]);
        file.extend_from_slice(&1_u16.to_le_bytes());
        file.extend_from_slice(&32_u16.to_le_bytes());
        file.extend_from_slice(&u32::try_from(png.len()).unwrap_or(u32::MAX).to_le_bytes());
        file.extend_from_slice(&u32::try_from(offset).unwrap_or(u32::MAX).to_le_bytes());
        offset += png.len();
    }
    for (_, png) in images {
        file.extend_from_slice(png);
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(bytes: &[u8]) -> u32 {
        u32::from_le_bytes(bytes.try_into().expect("four bytes"))
    }

    #[test]
    fn the_file_lists_every_image_at_its_offset() {
        let images = vec![(16, vec![1, 2, 3]), (256, vec![4, 5])];
        let file = ico(&images);
        assert_eq!(&file[..6], [0, 0, 1, 0, 2, 0]);
        // First entry: 16 px, 3 bytes after the header and two entries.
        assert_eq!(file[6], 16);
        assert_eq!(word(&file[14..18]), 3);
        assert_eq!(word(&file[18..22]), 38);
        // Second entry: 256 px is written as 0.
        assert_eq!(file[22], 0);
        assert_eq!(&file[38..], [1, 2, 3, 4, 5]);
    }

    #[test]
    fn the_designs_draw_at_every_size() {
        let resources = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace")
            .join("crates")
            .join("app")
            .join("resources");
        for name in ["icon.svg", "icon-small.svg"] {
            let tree = read(&resources.join(name)).expect("a drawing");
            for size in SIZES {
                let png = render(&tree, size).expect("a picture");
                assert_eq!(&png[1..4], b"PNG");
            }
        }
    }
}
