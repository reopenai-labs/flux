//! Minimal `AppKit` FFI bridge for platform capabilities GPUI does not expose.
//!
//! All `unsafe` in this crate is confined to bridging `raw-window-handle`
//! pointers into typed `objc2` objects on the `AppKit` main thread.

use raw_window_handle::HasWindowHandle;

#[cfg(target_os = "macos")]
use objc2::MainThreadMarker;
#[cfg(target_os = "macos")]
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSAutoresizingMaskOptions, NSUserInterfaceItemIdentification, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowOrderingMode,
};
#[cfg(target_os = "macos")]
use objc2_foundation::NSString;

#[cfg(target_os = "macos")]
const SIDEBAR_MATERIAL_IDENTIFIER: &str = "com.flux.sidebar-material";
#[cfg(target_os = "macos")]
use raw_window_handle::RawWindowHandle;

/// Installs or updates the native macOS sidebar material behind the window.
///
/// GPUI's `WindowBackgroundAppearance::Blurred` uses an `NSVisualEffectView`
/// but strips its material tint and color-saturation filters, leaving only the
/// raw blur of the desktop. This installs a standard `NSVisualEffectView`
/// configured with `NSVisualEffectMaterial::Sidebar` below GPUI's content view
/// so the sidebar renders with the same system material as Finder and other
/// native macOS apps.
///
/// The first call creates and attaches the effect view; later calls only sync
/// its light/dark appearance when `forced_dark` changes, so it is safe to invoke on
/// every render pass. Pass `None` to follow the macOS system appearance.
#[cfg(target_os = "macos")]
pub fn sync_sidebar_material(window: &impl HasWindowHandle, forced_dark: Option<bool>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };

    // SAFETY: `AppKitWindowHandle::ns_view` is documented to be a live `NSView`
    // owned by the platform window for the lifetime of the handle, and we
    // verified we are on the main thread above.
    let ns_view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };

    // SAFETY: `ns_view` is GPUI's content view installed in the window's
    // content view hierarchy, so it has a superview that stays alive for this
    // synchronous call while the window handle is borrowed.
    let Some(container) = (unsafe { ns_view.superview() }) else {
        return;
    };

    let effect_view = match find_sidebar_material(&container) {
        Some(view) => view,
        None => install_sidebar_material(&container, mtm),
    };

    if let Some(dark) = forced_dark {
        // SAFETY: AppKit's appearance name constants are immutable strings that
        // live for the entire process lifetime.
        let desired_name = unsafe {
            if dark {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            }
        };
        let already_matches = effect_view
            .appearance()
            .is_some_and(|current| current.name().isEqualToString(desired_name));
        if !already_matches && let Some(desired) = NSAppearance::appearanceNamed(desired_name) {
            effect_view.setAppearance(Some(&desired));
        }
        if let Some(window) = ns_view.window() {
            let window_matches = window
                .appearance()
                .is_some_and(|current| current.name().isEqualToString(desired_name));
            if !window_matches && let Some(desired) = NSAppearance::appearanceNamed(desired_name) {
                window.setAppearance(Some(&desired));
            }
        }
    } else {
        if effect_view.appearance().is_some() {
            effect_view.setAppearance(None);
        }
        if let Some(window) = ns_view.window()
            && window.appearance().is_some()
        {
            window.setAppearance(None);
        }
    }
}

#[cfg(target_os = "macos")]
fn find_sidebar_material(container: &NSView) -> Option<objc2::rc::Retained<NSVisualEffectView>> {
    let target_id = NSString::from_str(SIDEBAR_MATERIAL_IDENTIFIER);
    container.subviews().iter().find_map(|subview| {
        subview
            .downcast::<NSVisualEffectView>()
            .ok()
            .filter(|effect| {
                effect
                    .identifier()
                    .is_some_and(|id| id.isEqualToString(&target_id))
            })
    })
}

#[cfg(target_os = "macos")]
fn install_sidebar_material(
    container: &NSView,
    mtm: MainThreadMarker,
) -> objc2::rc::Retained<NSVisualEffectView> {
    let effect_view = NSVisualEffectView::new(mtm);
    let identifier = NSString::from_str(SIDEBAR_MATERIAL_IDENTIFIER);
    effect_view.setIdentifier(Some(&identifier));
    effect_view.setMaterial(NSVisualEffectMaterial::Sidebar);
    effect_view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect_view.setState(NSVisualEffectState::FollowsWindowActiveState);
    effect_view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    effect_view.setFrame(container.bounds());
    let effect_as_view: &NSView = &effect_view;
    container.addSubview_positioned_relativeTo(effect_as_view, NSWindowOrderingMode::Below, None);
    effect_view
}

/// Non-macOS stub so the workspace can still be checked and tested.
#[cfg(not(target_os = "macos"))]
pub fn sync_sidebar_material(_window: &impl HasWindowHandle, _forced_dark: Option<bool>) {}
