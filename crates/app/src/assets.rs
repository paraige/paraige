//! Icons embedded in the binary.
//!
//! gpui-kit embeds about a hundred default icons. Paraige adds only the extra Lucide icons it
//! uses (listed below), instead of the full 1,800-icon catalog, to keep the binary small.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    pub ParaigeIcons,
    [
        House,
        ArrowLeftRight,
        CalendarRange,
        Landmark,
        Gem,
        Plane,
        Repeat,
        HandCoins,
        List,
        Tags,
        Upload,
        Users,
        Wallet,
        Package,
        ScrollText,
        Tag,
        Target,
        Monitor,
        Maximize2,
        Lock,
        Pencil,
        RefreshCw,
        ExternalLink,
        Trash,
        TrendingUp,
        Bot,
        Copy,
        X,
        LockOpen,
        KeyRound
    ]
);

/// Asset source given to GPUI: Paraige's extra icons first, then gpui-kit's defaults.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ParaigeIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ParaigeIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
