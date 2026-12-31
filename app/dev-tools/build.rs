use resvg::{tiny_skia, usvg};
use std::{env, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for (file, side) in [
        ("../assets/logo.svg", 128),
        ("assets/icon-macos.svg", 512),
        ("assets/icon-desktop.svg", 256),
    ] {
        println!("cargo::rerun-if-changed={file}");
        let svg = std::fs::read_to_string(file).unwrap();
        let tree = usvg::Tree::from_str(&svg, &Default::default(), &Default::default()).unwrap();
        let mut image = tiny_skia::Pixmap::new(side, side).unwrap();
        let scale = side as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut image.as_mut(),
        );
        let name = std::path::Path::new(file).file_name().unwrap();
        image
            .save_png(out.join(name).with_extension("png"))
            .unwrap();
    }
}
