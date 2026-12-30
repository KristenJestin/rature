//! The icons Rature adds to the kit's: Lucide icons by their file names, embedded here, the kit's
//! own served after them.

use std::borrow::Cow;

use gpui_design_system::{Icon, Icons};
use gpui_kit::{AssetSource, Result, SharedString};

pub const PANEL_LEFT: Icon = Icon::Lucide("panel-left-open");
pub const PANEL_LEFT_CLOSE: Icon = Icon::Lucide("panel-left-close");
pub const PANEL_RIGHT_CLOSE: Icon = Icon::Lucide("panel-right-close");
pub const FOLDER_OPEN: Icon = Icon::Lucide("folder-open");
pub const IMAGE: Icon = Icon::Lucide("image");
pub const TABLE: Icon = Icon::Lucide("sheet");
pub const DATA: Icon = Icon::Lucide("braces");
pub const CODE: Icon = Icon::Lucide("file-code");
pub const OUTLINE: Icon = Icon::Lucide("list-tree");
pub const ROW_ABOVE: Icon = Icon::Lucide("between-horizontal-start");
pub const ROW_BELOW: Icon = Icon::Lucide("between-horizontal-end");
pub const COLUMN_LEFT: Icon = Icon::Lucide("between-vertical-start");
pub const COLUMN_RIGHT: Icon = Icon::Lucide("between-vertical-end");
pub const LINK: Icon = Icon::Lucide("link");
pub const NEW_NOTE: Icon = Icon::Lucide("file-plus");
pub const DISCARD: Icon = Icon::Lucide("trash");
pub const SAVE: Icon = Icon::Lucide("save");
pub const NEW_CANVAS: Icon = Icon::Lucide("layout-dashboard");
pub const NEW_FOLDER: Icon = Icon::Lucide("folder-plus");
/// The bar's switch to a file's raw view, and back to the view it is drawn in.
pub const RAW: Icon = Icon::Lucide("code-xml");
pub const DRAWN: Icon = Icon::Lucide("eye");
/// The canvas's toolbar: its tools, then its actions.
pub const SELECT: Icon = Icon::Lucide("mouse-pointer-2");
pub const HAND: Icon = Icon::Lucide("hand");
pub const PEN: Icon = Icon::Lucide("pencil");
pub const EDGE: Icon = Icon::Lucide("move-up-right");
pub const TEXT_CARD: Icon = Icon::Lucide("type");
pub const GROUP: Icon = Icon::Lucide("square-dashed");
pub const UNDO: Icon = Icon::Lucide("undo-2");
pub const REDO: Icon = Icon::Lucide("redo-2");
pub const DUPLICATE: Icon = Icon::Lucide("copy-plus");
/// The settings' sections, and a setting's way back to its default.
pub const LOOK: Icon = Icon::Lucide("palette");
pub const LAYOUT: Icon = Icon::Lucide("panel-left");
pub const READING: Icon = Icon::Lucide("book-open");
pub const CANVAS: Icon = Icon::Lucide("workflow");
pub const COMMENTS: Icon = Icon::Lucide("message-square");
pub const ADD_COMMENT: Icon = Icon::Lucide("message-square-plus");
pub const RESET: Icon = Icon::Lucide("rotate-ccw");
/// The slide editor's bar, and a new deck.
pub const BOLD: Icon = Icon::Lucide("bold");
pub const ITALIC: Icon = Icon::Lucide("italic");
pub const HEADING: Icon = Icon::Lucide("heading");
pub const LIST: Icon = Icon::Lucide("list");
pub const SLIDE_LAYOUT: Icon = Icon::Lucide("layout-template");
pub const SOURCE: Icon = Icon::Lucide("file-text");
pub const PRESENTER: Icon = Icon::Lucide("monitor");
pub const NEW_DECK: Icon = Icon::Lucide("presentation");
/// After a link that leaves Rature: the kit's arrow out of a box.
pub const EXTERNAL: Icon = Icon::OpenInEditor;

gpui_kit::assets::icon_assets!(
    Lucide,
    [
        PanelLeftOpen,
        PanelLeftClose,
        PanelRightClose,
        FolderOpen,
        Image,
        Sheet,
        Braces,
        FileCode,
        ListTree,
        BetweenHorizontalStart,
        BetweenHorizontalEnd,
        BetweenVerticalStart,
        BetweenVerticalEnd,
        Link,
        FilePlus,
        Trash,
        Save,
        LayoutDashboard,
        FolderPlus,
        CodeXml,
        Eye,
        MousePointer2,
        Hand,
        Pencil,
        MoveUpRight,
        Type,
        SquareDashed,
        Undo2,
        Redo2,
        CopyPlus,
        Palette,
        PanelLeft,
        BookOpen,
        Workflow,
        RotateCcw,
        Bold,
        Italic,
        Heading,
        List,
        LayoutTemplate,
        FileText,
        Monitor,
        Presentation,
        MessageSquare,
        MessageSquarePlus
    ]
);

/// Rature's icons, then the kit's.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Lucide.load(path)? {
            Some(found) => Ok(Some(found)),
            None => Icons.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Icons.list(path)?;
        paths.extend(Lucide.list(path)?);
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_of_rature_is_served() {
        for icon in [
            PANEL_LEFT,
            PANEL_LEFT_CLOSE,
            PANEL_RIGHT_CLOSE,
            FOLDER_OPEN,
            IMAGE,
            TABLE,
            DATA,
            CODE,
            OUTLINE,
            ROW_ABOVE,
            ROW_BELOW,
            COLUMN_LEFT,
            COLUMN_RIGHT,
            LINK,
            NEW_NOTE,
            DISCARD,
            SAVE,
            NEW_CANVAS,
            NEW_FOLDER,
            RAW,
            DRAWN,
            EXTERNAL,
            SELECT,
            HAND,
            PEN,
            EDGE,
            TEXT_CARD,
            GROUP,
            UNDO,
            REDO,
            DUPLICATE,
            LOOK,
            LAYOUT,
            READING,
            CANVAS,
            COMMENTS,
            ADD_COMMENT,
            RESET,
            BOLD,
            ITALIC,
            HEADING,
            LIST,
            SLIDE_LAYOUT,
            SOURCE,
            PRESENTER,
            NEW_DECK,
        ] {
            assert!(Assets.load(&icon.path()).unwrap().is_some(), "{icon:?}");
        }
        assert!(Assets.load(&Icon::Search.path()).unwrap().is_some());
    }
}
