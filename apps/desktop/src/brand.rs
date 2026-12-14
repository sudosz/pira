use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

pub const MARK: &str = "icons/pira.svg";

pub struct BrandAssets;

impl AssetSource for BrandAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = include_bytes!("../assets/pira-mark.svg");
        Ok((path == MARK).then_some(Cow::Borrowed(bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(if path.is_empty() || path == "icons" {
            vec![MARK.into()]
        } else {
            Vec::new()
        })
    }
}
