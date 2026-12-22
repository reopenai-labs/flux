use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};
use rust_embed::RustEmbed;

/// Embedded static UI icons compiled from `assets/icons/`.
#[derive(RustEmbed)]
#[folder = "../../assets/icons"]
pub struct FluxAssets;

impl AssetSource for FluxAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }

        Ok(Self::get(path).map(|file| file.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let normalized = path.trim_start_matches('/');
        let prefix = if normalized.is_empty() || normalized.ends_with('/') {
            Cow::Borrowed(normalized)
        } else {
            Cow::Owned(format!("{normalized}/"))
        };
        Ok(Self::iter()
            .filter(|entry| entry.starts_with(prefix.as_ref()))
            .map(SharedString::from)
            .collect())
    }
}
