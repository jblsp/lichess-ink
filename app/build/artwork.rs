//! Compile the reader's solid-color SVGs into static tiny-skia drawing commands.
#[path = "../src/status_line/glyphs.rs"]
mod glyphs;
mod status;

use std::{fmt::Write, fs, path::PathBuf};
use usvg::{Node, Paint, Transform};

pub fn compile() {
    println!("cargo::rerun-if-changed=build");
    println!("cargo::rerun-if-changed=src/status_line/glyphs.rs");
    println!("cargo::rerun-if-changed=assets/status/text.svg");
    let mut code = String::new();
    let mut cases = String::new();
    for (dir, stems) in [
        ("cburnett", "wP wN wB wR wQ wK bP bN bB bR bQ bK"),
        ("mono", "Q R B N P"),
        ("navigation", "analysis left left-bold motifs profile right"),
        #[cfg(feature = "development")]
        ("navigation", "left-development left-development-bold"),
    ] {
        for stem in stems.split_whitespace() {
            let file = format!("assets/{dir}/{stem}.svg");
            println!("cargo::rerun-if-changed={file}");
            let name = stem.replace('-', "_").to_uppercase();
            write!(code, "pub(crate) const {name}: Art = ").unwrap();
            compile_svg(&mut code, &fs::read_to_string(&file).unwrap(), &file);
            writeln!(code, ";").unwrap();
            writeln!(cases, "compare({name}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{file}\")), \"{file}\");").unwrap();
        }
    }
    writeln!(
        code,
        "pub(crate) const STATUS: [Art; {}] = [",
        glyphs::COUNT
    )
    .unwrap();
    for id in 0..glyphs::COUNT {
        let svg = status::svg(glyphs::units(id), glyphs::DESIGN_HEIGHT, &status::paths(id));
        compile_svg(&mut code, &svg, "status glyph");
        code.push_str(",\n");
    }
    writeln!(code, "];\n#[test] fn matches_svg_sources() {{ {cases} }}").unwrap();
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("artwork.rs"),
        code,
    )
    .unwrap();
}

fn compile_svg(code: &mut String, svg: &str, name: &str) {
    let tree = usvg::Tree::from_str(svg, &Default::default(), &Default::default())
        .unwrap_or_else(|err| panic!("{name}: {err}"));
    write!(code, "Art {{width: {:?}, shapes: &[", tree.size().width()).unwrap();
    let start = code.len();
    shapes(code, tree.root(), &mut Vec::new(), name);
    assert!(code.len() > start, "{name}: empty artwork");
    code.push_str("]}");
}

fn color(paint: &Paint, opacity: usvg::Opacity) -> [u8; 4] {
    let Paint::Color(c) = paint else {
        panic!("expected a solid SVG color")
    };
    [c.red, c.green, c.blue, opacity.to_u8()]
}

fn shapes(code: &mut String, group: &usvg::Group, transforms: &mut Vec<Transform>, name: &str) {
    assert!(!group.should_isolate(), "{name}: unsupported SVG layer");
    for node in group.children() {
        let path = match node {
            Node::Group(child) => {
                transforms.push(child.transform());
                shapes(code, child, transforms, name);
                transforms.pop();
                continue;
            }
            Node::Path(path) if !path.is_visible() => continue,
            Node::Path(path) => path,
            _ => panic!("{name}: expected outlined artwork"),
        };
        assert!(path.rendering_mode().use_shape_antialiasing());
        assert_eq!(path.paint_order(), usvg::PaintOrder::FillAndStroke);
        let fill = path.fill().map(|f| {
            (
                color(f.paint(), f.opacity()),
                f.rule() == usvg::FillRule::EvenOdd,
            )
        });
        write!(
            code,
            "Shape {{ transforms: &{transforms:?}, fill: {fill:?}, stroke: "
        )
        .unwrap();
        if let Some(s) = path.stroke() {
            let ink = color(s.paint(), s.opacity());
            let s = s.to_tiny_skia();
            assert!(s.dash.is_none(), "{name}: dashed stroke");
            write!(code, "Some(({ink:?}, &Stroke {{ width:{:?}, miter_limit:{:?}, line_cap:LineCap::{:?}, line_join:LineJoin::{:?}, dash:None }}))",
                s.width, s.miter_limit, s.line_cap, s.line_join).unwrap();
        } else {
            code.push_str("None");
        }
        code.push_str(", segments: &[");
        for segment in path.data().segments() {
            write!(code, "{segment:?},").unwrap();
        }
        code.push_str("]},\n");
    }
}
