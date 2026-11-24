//! The icons tab groups wear, drawn in the same line style as the rest.

use vireo_ui::gpui::assets::IconName as Lucide;

use crate::group::GroupIcon;

/// The icon drawn for `icon`.
pub(super) fn lucide(icon: GroupIcon) -> Lucide {
    match icon {
        GroupIcon::Code => Lucide::Code,
        GroupIcon::Folder => Lucide::Folder,
        GroupIcon::File => Lucide::File,
        GroupIcon::Terminal => Lucide::SquareTerminal,
        GroupIcon::Test => Lucide::FlaskConical,
        GroupIcon::Bug => Lucide::Bug,
        GroupIcon::Wrench => Lucide::Wrench,
        GroupIcon::Database => Lucide::Database,
        GroupIcon::Globe => Lucide::Globe,
        GroupIcon::Server => Lucide::Server,
        GroupIcon::Cloud => Lucide::Cloud,
        GroupIcon::Package => Lucide::Package,
        GroupIcon::Lock => Lucide::Lock,
        GroupIcon::Star => Lucide::Star,
        GroupIcon::Bookmark => Lucide::Bookmark,
        GroupIcon::Rocket => Lucide::Rocket,
        GroupIcon::Lightbulb => Lucide::Lightbulb,
        GroupIcon::Settings => Lucide::Settings,
        GroupIcon::Branch => Lucide::GitBranch,
        GroupIcon::Book => Lucide::BookOpen,
    }
}
