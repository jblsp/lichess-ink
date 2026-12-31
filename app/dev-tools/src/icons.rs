use super::*;
use eframe::icon_data::from_png_bytes;

const MACOS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon-macos.png"));
const DESKTOP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon-desktop.png"));

pub fn dev_tools_icon() -> IconData {
    if cfg!(target_os = "macos") {
        // Let AppKit use the bundle's multi-resolution icon. Direct Cargo
        // launches of `ink-dev-tools` have no bundle and need a runtime icon.
        if std::env::current_exe().is_ok_and(|path| path.ends_with(APP_NAME)) {
            return IconData::default();
        }
        from_png_bytes(MACOS).expect("built macOS icon")
    } else {
        from_png_bytes(DESKTOP).expect("built desktop icon")
    }
}

#[test]
fn brand_and_dev_tools_icons_rasterize_cleanly() {
    let logo = include_bytes!(concat!(env!("OUT_DIR"), "/logo.png"));
    for (png, side) in [(logo.as_slice(), 128), (MACOS, 512), (DESKTOP, 256)] {
        let icon = from_png_bytes(png).unwrap();
        assert_eq!(icon.rgba.len(), (side * side * 4) as usize);
        assert!(
            icon.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 255),
            "icon must contain opaque artwork"
        );
        assert!(
            icon.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 0),
            "icon must preserve transparent canvas margins"
        );
    }
}
