//! Subsetted Noto Sans Regular outlines share the navbar's typography.
//! Font data and attribution live in assets/status; no runtime font loading.
use super::glyphs::*;
use std::fmt::Write;

pub(super) const OUTLINES: &str = include_str!("../assets/status/text.svg");

fn draw(svg: &mut String, id: usize) {
    svg.push_str(r#"<g stroke="none" fill="black">"#);
    if id >= SMALL {
        write!(
            svg,
            r##"<use href="#status-{}" transform="translate(4.5 16) scale(.82) translate(-5.5 -16)"/>"##,
            id - SMALL
        )
        .unwrap();
    } else {
        write!(svg, r##"<use href="#status-{id}"/>"##).unwrap();
    }
    svg.push_str("</g>");
}

pub(super) fn paths(id: usize) -> String {
    let mut paths = String::new();
    match id {
        BATTERY => paths.push_str(
            r#"<rect x="4.5" y="7" width="35" height="18" rx="3"/><path d="M42.5 13v6"/>"#,
        ),
        WIFI..CELL => wifi(&mut paths, id - WIFI),
        CELL..SMALL => cellular(&mut paths, id - CELL),
        _ => draw(&mut paths, id),
    }
    paths
}

pub(super) fn svg(width: usize, height: usize, paths: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" fill="none" stroke="black" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round">{OUTLINES}{paths}</svg>"#
    )
}

// The battery and both radios span y=7..25 plus the round stroke caps.
// Use circular arcs centered on the dot, with a 3:4:5 triangle defining
// the same opening angle at each radius.
fn wifi(svg: &mut String, strength: usize) {
    svg.push_str(r#"<circle cx="19" cy="24" r="1" fill="black"/>"#);
    for (level, radius) in [(2, 6.), (3, 11.5), (4, 17.)] {
        let dx = radius * 0.8;
        let y = 24. - radius * 0.6;
        let shade = if strength >= level { "black" } else { "#aaa" };
        write!(
            svg,
            r#"<path stroke="{shade}" d="M{:.2} {y:.2}A{radius} {radius} 0 0 1 {:.2} {y:.2}"/>"#,
            19. - dx,
            19. + dx
        )
        .unwrap();
    }
    if strength == 0 {
        svg.push_str(r#"<path d="M10 7L28 25"/>"#);
    }
}

fn cellular(svg: &mut String, strength: usize) {
    // Downward antenna triangle with a stem, then tightly packed signal bars.
    svg.push_str(r#"<path d="M4 7H18L11 15.5Z M11 15.5V25"/>"#);
    for (index, top) in [21.4, 17.8, 14.2, 10.6, 7.].into_iter().enumerate() {
        let shade = if index < strength { "black" } else { "#aaa" };
        write!(
            svg,
            r#"<path stroke="{shade}" d="M{} 25V{top}"/>"#,
            19 + index * 5
        )
        .unwrap();
    }
    if strength == 0 {
        svg.push_str(r#"<path stroke="black" d="M22 7L36 25"/>"#);
    }
}
