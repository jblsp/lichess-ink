//! Build-generated paths are rasterized only when the caller's size cache misses.
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, PathBuilder, PathSegment, PathSegment::*, Pixmap, Point,
    Stroke, Transform,
};

#[derive(Clone, Copy)]
pub(crate) struct Art {
    width: f32,
    shapes: &'static [Shape],
}

struct Shape {
    transforms: &'static [Transform],
    fill: Option<([u8; 4], bool)>,
    stroke: Option<([u8; 4], &'static Stroke)>,
    segments: &'static [PathSegment],
}

// Literal coordinates from the artwork can happen to approximate constants.
#[allow(clippy::approx_constant)]
mod generated {
    use super::*;
    include!(concat!(env!("OUT_DIR"), "/artwork.rs"));
}
pub(crate) use generated::*;

impl Art {
    pub fn square(self, side: usize) -> Pixmap {
        let scale = side as f32 / self.width;
        self.raster(side, side, Transform::from_scale(scale, scale))
    }

    pub fn raster(self, width: usize, height: usize, transform: Transform) -> Pixmap {
        let mut image = Pixmap::new(width as u32, height as u32).expect("valid artwork size");
        self.draw(transform, &mut image);
        image
    }

    pub fn draw(self, transform: Transform, image: &mut Pixmap) {
        let mut builder = PathBuilder::new();
        let mut paint = Paint::default();
        for shape in self.shapes {
            for &segment in shape.segments {
                match segment {
                    MoveTo(p) => builder.move_to(p.x, p.y),
                    LineTo(p) => builder.line_to(p.x, p.y),
                    QuadTo(p, q) => builder.quad_to(p.x, p.y, q.x, q.y),
                    CubicTo(p, q, r) => builder.cubic_to(p.x, p.y, q.x, q.y, r.x, r.y),
                    Close => builder.close(),
                }
            }
            let path = builder.finish().expect("valid compiled path");
            // Keep the SVG group order so fractional transforms round as in resvg.
            let ts = shape
                .transforms
                .iter()
                .copied()
                .fold(transform, |ts, next| ts.pre_concat(next));
            if let Some(([r, g, b, a], even_odd)) = shape.fill {
                paint.set_color_rgba8(r, g, b, a);
                let rule = if even_odd {
                    FillRule::EvenOdd
                } else {
                    FillRule::Winding
                };
                image.fill_path(&path, &paint, rule, ts, None);
            }
            if let Some(([r, g, b, a], stroke)) = shape.stroke {
                paint.set_color_rgba8(r, g, b, a);
                image.stroke_path(&path, &paint, stroke, ts, None);
            }
            builder = path.clear();
        }
    }
}

#[cfg(test)]
fn compare(art: Art, svg: &str, name: &str) {
    let tree = resvg::usvg::Tree::from_str(svg, &Default::default(), &Default::default()).unwrap();
    for scale in [0.73, 1., 158. / 45.] {
        let ts = Transform::from_scale(scale, scale);
        let w = (tree.size().width() * scale).ceil() as usize;
        let h = (tree.size().height() * scale).ceil() as usize;
        let mut reference = Pixmap::new(w as u32, h as u32).unwrap();
        resvg::render(&tree, ts, &mut reference.as_mut());
        assert!(
            art.raster(w, h, ts).data() == reference.data(),
            "{name} at {scale}"
        );
    }
}
