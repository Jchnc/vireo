//! The icons the application draws.
//!
//! The component library embeds only the icons its own widgets use. Every
//! other Lucide icon Vireo draws is listed here; an icon missing from this
//! list renders blank, which the test below catches.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use gpui_kit::assets::{AllAssets, Assets as ComponentAssets, IconName, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(
    AppIcons,
    [
        Activity,
        AppWindow,
        Archive,
        ArchiveRestore,
        ArrowDown,
        ArrowDownToDot,
        ArrowLeft,
        ArrowRight,
        ArrowRightToLine,
        ArrowUp,
        ArrowUpFromDot,
        AtSign,
        Ban,
        Binary,
        Bird,
        Blocks,
        BookOpen,
        BookOpenText,
        Bookmark,
        Boxes,
        BringToFront,
        Braces,
        Bug,
        Calculator,
        CalendarClock,
        CaseSensitive,
        Check,
        ChevronLeft,
        Cherry,
        ChevronDown,
        ChevronRight,
        ChevronUp,
        ChevronsDownUp,
        ChevronsUpDown,
        CircleCheck,
        CircleDot,
        CircleDashed,
        CircleSlash,
        CircleX,
        Circle,
        ClipboardCopy,
        ClipboardPaste,
        Clock,
        Cloud,
        CloudDownload,
        CloudUpload,
        Container,
        Cookie,
        Download,
        Code,
        Columns2,
        Command,
        Compass,
        Copy,
        CopyPlus,
        CopyX,
        Database,
        Diamond,
        Dices,
        Download,
        Ellipsis,
        CornerDownRight,
        Ellipsis,
        Eraser,
        ExternalLink,
        Eye,
        EyeOff,
        File,
        FileArchive,
        FileBraces,
        FileCode,
        FileDown,
        FileUp,
        FileCog,
        FileImage,
        FileKey,
        FileLock,
        FileMusic,
        FileClock,
        FilePlus,
        FileSpreadsheet,
        FileTerminal,
        FileText,
        FileType,
        FingerprintPattern,
        FileVideoCamera,
        FlaskConical,
        Focus,
        FoldVertical,
        Folder,
        FolderArchive,
        FolderBookmark,
        FolderCheck,
        FolderClock,
        FolderClosed,
        FolderCode,
        FolderCog,
        FolderGit,
        FolderGit2,
        FolderInput,
        FolderLock,
        FolderMinus,
        FolderOutput,
        FolderOpen,
        FolderPlus,
        FolderSearch,
        FolderTree,
        FolderUp,
        GitBranch,
        GitBranchPlus,
        GitCommitHorizontal,
        GitCompare,
        GitCompareArrows,
        GitGraph,
        GitMergeConflict,
        Globe,
        Group,
        GripVertical,
        Hand,
        Hammer,
        Hash,
        Import,
        Image,
        ImageDown,
        ImagePlus,
        Info,
        Keyboard,
        KeyRound,
        Layers,
        LayoutGrid,
        Link,
        Lightbulb,
        List,
        ListFilter,
        ListPlus,
        ListRestart,
        ListX,
        ListTodo,
        LoaderCircle,
        LocateFixed,
        Lock,
        LockOpen,
        Mail,
        MapPin,
        Maximize2,
        MessageSquare,
        Minimize2,
        MousePointer2,
        Minus,
        MousePointerClick,
        MoveUpRight,
        OctagonAlert,
        NotebookPen,
        Package,
        PanelLeft,
        PanelRight,
        PackageOpen,
        PanelTop,
        Palette,
        PanelTop,
        Pause,
        Pencil,
        Pilcrow,
        PencilLine,
        Pin,
        PinOff,
        Play,
        Pointer,
        Printer,
        Plus,
        Power,
        PowerOff,
        RefreshCw,
        RedoDot,
        Redo2,
        Regex,
        Replace,
        ReplaceAll,
        RotateCcw,
        RotateCcwSquare,
        Rocket,
        Rows2,
        Ruler,
        Save,
        ScanText,
        Scale,
        Scissors,
        SendHorizontal,
        SendToBack,
        Search,
        SearchX,
        Server,
        Shapes,
        Settings,
        ShieldCheck,
        Square,
        SquareFunction,
        SquareTerminal,
        Star,
        Tag,
        TextCursorInput,
        TextSearch,
        Trash,
        TriangleAlert,
        Type,
        Undo2,
        Upload,
        Ungroup,
        Unlink,
        UnfoldVertical,
        User,
        Users,
        Variable,
        Wand,
        WandSparkles,
        WholeWord,
        Wrench,
        ZoomIn,
        ZoomOut,
        X,
        Smartphone,
        Table,
        Tablet,
        Laptop,
        Monitor,
        RotateCw,
        Zap,
        Scaling,
        ListPlus,
        Rows3,
        TextWrap,
        TextAlignStart,
        Timer,
        BookMarked,
        FileX,
        FolderSync,
        Plug,
        StarOff,
        Unplug,
        ShieldAlert,
        Terminal,
        HardDriveUpload,
        Bell,
        ClipboardList,
        Cog,
        Flag,
        Inbox,
        ListChecks,
        ListTree,
        Notebook,
        NotebookText,
        Puzzle,
        StickyNote,
        Tags,
    ]
);

/// The Lucide icon called `name` in kebab case, such as `folder-open`. Extensions name their
/// icons this way, and any icon of the catalog will do.
pub fn lucide(name: &str) -> Option<IconName> {
    static BY_NAME: OnceLock<HashMap<String, IconName>> = OnceLock::new();
    // The names of the catalog, which is all there is to find: what is asked for is not kept, as
    // an extension can ask for any number of names that are not in it.
    BY_NAME
        .get_or_init(|| {
            IconName::ALL
                .iter()
                .filter_map(|icon| {
                    let path = icon.path();
                    let name = path.strip_prefix("icons/")?.strip_suffix(".svg")?;
                    Some((name.to_owned(), *icon))
                })
                .collect()
        })
        .get(name)
        .copied()
}

/// The SVG files of the icon themes, by the path they are served at.
static THEME_SVGS: RwLock<BTreeMap<Arc<str>, Arc<[u8]>>> = RwLock::new(BTreeMap::new());

/// Serves the SVG files of an icon theme. A path names the content of its
/// file, so registering one again changes nothing.
pub(crate) fn register_theme_svgs<'a>(svgs: impl Iterator<Item = (&'a Arc<str>, &'a Arc<[u8]>)>) {
    let mut served = THEME_SVGS.write().unwrap_or_else(PoisonError::into_inner);
    for (path, content) in svgs {
        served
            .entry(Arc::clone(path))
            .or_insert_with(|| Arc::clone(content));
    }
}

/// The content of the SVG file of an icon theme served at `path`.
fn theme_svg(path: &str) -> Option<Cow<'static, [u8]>> {
    let served = THEME_SVGS.read().unwrap_or_else(PoisonError::into_inner);
    served.get(path).map(|content| Cow::Owned(content.to_vec()))
}

/// The icons Vireo draws itself: the component library's plus the ones listed above.
fn curated(path: &str) -> Result<Option<Cow<'static, [u8]>>> {
    match AppIcons.load(path)? {
        Some(data) => Ok(Some(data)),
        None => ComponentAssets.load(path),
    }
}

/// The component library's icons plus the ones Vireo adds, the SVG files of the icon themes,
/// and, for the icons extensions name, the rest of the Lucide catalog.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with(vireo_theme::ICON_ASSET_DIR) {
            return Ok(theme_svg(path));
        }
        // What the catalog lacks is an error from either, which is the one reported.
        if let Ok(Some(data)) = curated(path) {
            return Ok(Some(data));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = ComponentAssets.list(path)?;
        for extra in AppIcons.list(path)? {
            if !paths.contains(&extra) {
                paths.push(extra);
            }
        }
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;

    /// `GitCompare` → `icons/git-compare.svg`, `Undo2` → `icons/undo-2.svg`.
    fn icon_path(name: &str) -> String {
        let mut kebab = String::new();
        let mut previous: Option<char> = None;
        for ch in name.chars() {
            let boundary = match previous {
                Some(p) => ch.is_ascii_uppercase() || (ch.is_ascii_digit() && !p.is_ascii_digit()),
                None => false,
            };
            if boundary {
                kebab.push('-');
            }
            kebab.push(ch.to_ascii_lowercase());
            previous = Some(ch);
        }
        format!("icons/{kebab}.svg")
    }

    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("read dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    /// Icon names written as `IconName::Name`, or through an alias such as
    /// `use ...::IconName as Lucide`.
    fn referenced_icons() -> Vec<String> {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates directory");
        let mut files = Vec::new();
        rust_files(crates, &mut files);
        let mut names = Vec::new();
        for file in files
            .into_iter()
            // This file names the pattern in its own comments.
            .filter(|file| !file.ends_with(Path::new("ui").join("src").join("assets.rs")))
        {
            let text = fs::read_to_string(&file).expect("read source");
            let mut prefixes = vec!["IconName::".to_owned()];
            for (at, _) in text.match_indices("IconName as ") {
                let alias: String = text[at + "IconName as ".len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                prefixes.push(format!("{alias}::"));
            }
            for prefix in &prefixes {
                for (at, _) in text.match_indices(prefix) {
                    let rest = &text[at + prefix.len()..];
                    let name: String = rest
                        .chars()
                        .take_while(char::is_ascii_alphanumeric)
                        .collect();
                    if name.starts_with(|c: char| c.is_ascii_uppercase())
                        && name != "ALL"
                        && !names.contains(&name)
                    {
                        names.push(name);
                    }
                }
            }
        }
        names
    }

    #[test]
    fn extensions_name_the_icons_that_are_bundled() {
        assert_eq!(lucide("folder-open"), Some(IconName::FolderOpen));
        assert_eq!(lucide("puzzle"), Some(IconName::Puzzle));
        // Any icon of the catalog, whether or not Vireo draws it itself.
        assert_eq!(lucide("accessibility"), Some(IconName::Accessibility));
        assert!(matches!(
            Assets.load("icons/accessibility.svg"),
            Ok(Some(_))
        ));
        assert_eq!(lucide("not-an-icon"), None);
        // What is asked for and not there is no work to remember, however much of it there is.
        assert_eq!(lucide(&"x".repeat(100_000)), None);
        assert_eq!(lucide(""), None);
    }

    #[test]
    fn paths_follow_the_file_names() {
        assert_eq!(icon_path("GitCompare"), "icons/git-compare.svg");
        assert_eq!(icon_path("Undo2"), "icons/undo-2.svg");
        assert_eq!(icon_path("X"), "icons/x.svg");
    }

    #[test]
    fn every_icon_in_the_source_is_embedded() {
        let names = referenced_icons();
        assert!(names.len() > 10, "found {names:?}");
        let missing: Vec<_> = names
            .iter()
            // Component-only aliases resolve to other files inside the library.
            .filter(|name| !matches!(name.as_str(), "Close"))
            .filter(|name| !matches!(curated(&icon_path(name)), Ok(Some(_))))
            .collect();
        assert!(
            missing.is_empty(),
            "add these to the icon list in crates/ui/src/assets.rs: {missing:?}"
        );
    }
}
