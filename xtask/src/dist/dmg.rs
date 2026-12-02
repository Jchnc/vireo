//! The window the disk image of the macOS release opens in: a flat background with an arrow from
//! `Vireo.app` to the link to Applications, the icons where the arrow points, and the README under
//! them.
//!
//! The Finder keeps how a folder looks (the size of its window, its background, where each icon
//! sits) in a `.DS_Store` file of the image. [dmgbuild](https://github.com/dmgbuild/dmgbuild)
//! writes that file itself, without the Finder, so the image comes out the same on a runner that
//! nobody is logged in to as on a Mac with a screen; it is a Python tool, `pip install dmgbuild`.
//! Without it the image is still made, plain, and `cargo xtask dist` says so.
//!
//! The picture is drawn here from `packaging/macos/dmg-background.svg`, twice as large again for a
//! Retina screen, and joined into one TIFF that holds both, which is what the Finder picks the
//! right size from.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

/// The picture behind the icons, and the settings dmgbuild reads the layout from.
const BACKGROUND: &str = include_str!("../../../packaging/macos/dmg-background.svg");
const SETTINGS: &str = include_str!("../../../packaging/macos/dmg-settings.py");

/// The name the disk image has when it is opened.
pub(super) const VOLUME_NAME: &str = "Vireo";

/// The size of the window's picture in points.
const SIZE: (u32, u32) = (660, 420);

/// The picture as a PNG `scale` times the size of the window.
fn picture(scale: u32) -> Result<Vec<u8>> {
    let tree = Tree::from_str(BACKGROUND, &Options::default())
        .map_err(|err| anyhow!("the disk image's background is not a drawing: {err}"))?;
    let (width, height) = (SIZE.0 * scale, SIZE.1 * scale);
    let mut pixmap =
        Pixmap::new(width, height).ok_or_else(|| anyhow!("cannot draw {width}x{height} pixels"))?;
    #[expect(clippy::cast_precision_loss, reason = "scales are one and two")]
    let factor = scale as f32;
    resvg::render(
        &tree,
        Transform::from_scale(factor, factor),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|err| anyhow!("cannot encode the background: {err}"))
}

/// Writes the files the layout is made from into `work`: the settings, and the background as a
/// TIFF of both sizes. Gives the path of the TIFF.
fn prepare(work: &Path) -> Result<std::path::PathBuf> {
    fs::create_dir_all(work)?;
    fs::write(work.join("settings.py"), SETTINGS)?;
    fs::write(work.join("background.png"), picture(1)?)?;
    fs::write(work.join("background@2x.png"), picture(2)?)?;
    let tiff = work.join("background.tiff");
    let status = Command::new("tiffutil")
        .arg("-cathidpicheck")
        .arg(work.join("background.png"))
        .arg(work.join("background@2x.png"))
        .arg("-out")
        .arg(&tiff)
        .status()
        .context("failed to run tiffutil")?;
    if !status.success() {
        bail!("tiffutil exited with {status}");
    }
    Ok(tiff)
}

/// The arguments that make dmgbuild write `image` from the files in `folder`, with the layout of
/// the files in `work`.
fn dmgbuild_args(work: &Path, folder: &Path, image: &Path) -> Vec<OsString> {
    let define = |name: &str, path: &Path| -> [OsString; 2] {
        let mut value = OsString::from(format!("{name}="));
        value.push(path);
        ["-D".into(), value]
    };
    let mut args: Vec<OsString> = vec!["-s".into(), work.join("settings.py").into()];
    args.extend(define("app", &folder.join("Vireo.app")));
    args.extend(define("readme", &folder.join("README.txt")));
    args.extend(define("background", &work.join("background.tiff")));
    args.extend(define(
        "volume_icon",
        &folder.join("Vireo.app/Contents/Resources/vireo.icns"),
    ));
    args.push(VOLUME_NAME.into());
    args.push(image.into());
    args
}

/// Makes `image` from `folder`, which holds `Vireo.app` and `README.txt`, with `tool`, the dmgbuild
/// program, and the window described here. The files of the layout are made beside the image and
/// removed.
pub(super) fn laid_out(tool: &Path, image: &Path, folder: &Path) -> Result<()> {
    let work = folder.with_file_name("image-layout");
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    prepare(&work)?;
    let status = Command::new(tool)
        .args(dmgbuild_args(&work, folder, image))
        .status()
        .with_context(|| format!("failed to run {}", tool.display()))?;
    if !status.success() {
        bail!("dmgbuild exited with {status}");
    }
    fs::remove_dir_all(&work)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_background_draws_at_both_sizes() {
        for scale in [1, 2] {
            let png = picture(scale).expect("a picture");
            assert_eq!(&png[1..4], b"PNG");
            // The width and the height are the first two numbers of the header.
            let number =
                |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().expect("four bytes"));
            assert_eq!(number(16), SIZE.0 * scale);
            assert_eq!(number(20), SIZE.1 * scale);
        }
    }

    #[test]
    fn the_settings_place_what_the_image_holds() {
        for name in [
            "\"Vireo.app\"",
            "\"Applications\"",
            "\"README.txt\"",
            "defines[\"background\"]",
        ] {
            assert!(SETTINGS.contains(name), "{name}");
        }
        // The window is as large as the picture, and its title bar.
        assert!(SETTINGS.contains(&format!("({}, {} + 32)", SIZE.0, SIZE.1)));
    }

    #[test]
    fn dmgbuild_is_told_where_everything_is() {
        let args: Vec<String> = dmgbuild_args(
            Path::new("layout"),
            Path::new("image"),
            Path::new("out.dmg"),
        )
        .into_iter()
        .map(|arg| arg.to_string_lossy().replace('\\', "/"))
        .collect();
        assert_eq!(args[0], "-s");
        assert_eq!(args[1], "layout/settings.py");
        for define in [
            "app=image/Vireo.app",
            "readme=image/README.txt",
            "background=layout/background.tiff",
            "volume_icon=image/Vireo.app/Contents/Resources/vireo.icns",
        ] {
            assert!(args.contains(&define.to_owned()), "{define}");
        }
        assert_eq!(args[args.len() - 2], "Vireo");
        assert_eq!(args.last().map(String::as_str), Some("out.dmg"));
    }
}
