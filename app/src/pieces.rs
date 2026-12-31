use crate::artwork::{self, Art};
use shakmaty::{Color, Piece, Role};
use std::cell::{OnceCell, RefCell};

// Each sprite stores premultiplied grayscale and transparency, so the
// same anti-aliased edges work on either square color.
pub(super) type Raster = std::sync::Arc<[(u8, u8)]>;
pub(crate) struct Sprite(pub(crate) Raster);

impl Sprite {
    fn promotion(art: Art, side: usize) -> Self {
        let inset = side / 10;
        let size = side - 2 * inset;
        let piece = Self::new(art, size);
        let mut pixels = vec![(0, 255); side * side];
        let radius = side as f32 / 2.;
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let (x, y) = (i % side, i / side);
            let dx = x as f32 + 0.5 - radius;
            let dy = y as f32 + 0.5 - radius;
            let d2 = dx * dx + dy * dy;
            let coverage = (radius + 0.5 - d2.sqrt()).clamp(0., 1.);
            if coverage == 0. {
                continue;
            }
            let mut gray = (255. - 72. * (d2 / (radius * radius)).min(1.)) as u8;
            if (inset..inset + size).contains(&x) && (inset..inset + size).contains(&y) {
                let (ink, inverse) = piece.0[(y - inset) * size + x - inset];
                gray = Pieces::blend(ink, inverse, gray);
            }
            *pixel = (
                (gray as f32 * coverage).round() as u8,
                255 - (255. * coverage).round() as u8,
            );
        }
        Self(pixels.into())
    }

    pub(crate) fn new(art: Art, side: usize) -> Self {
        let pixmap = art.square(side);
        Self(
            pixmap
                .pixels()
                .iter()
                .map(|p| (p.red(), 255 - p.alpha()))
                .collect(),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Orientation {
    #[default]
    Upright,
    FacePlayers(Color),
    UpsideDown,
}

impl Orientation {
    pub fn rotates(self, color: Color) -> bool {
        match self {
            Self::Upright => false,
            Self::FacePlayers(top) => color == top,
            Self::UpsideDown => true,
        }
    }
}

#[derive(Default)]
pub struct Pieces {
    side: usize,
    orientation: Orientation,
    sprites: Vec<Sprite>,
    promotions: [OnceCell<Sprite>; 12],
}

thread_local! {
    static CACHE: RefCell<Pieces> = RefCell::default();
}
const SOURCES: [Art; 12] = [
    artwork::WP,
    artwork::WN,
    artwork::WB,
    artwork::WR,
    artwork::WQ,
    artwork::WK,
    artwork::BP,
    artwork::BN,
    artwork::BB,
    artwork::BR,
    artwork::BQ,
    artwork::BK,
];
impl Pieces {
    pub fn with_size(side: usize, draw: impl FnOnce(&mut Self)) {
        CACHE.with_borrow_mut(|set| {
            if side != set.side {
                set.promotions = Default::default();
                set.sprites = SOURCES
                    .into_iter()
                    .map(|art| Sprite::new(art, side))
                    .collect();
                set.side = side;
                set.orientation = Orientation::Upright;
            }
            draw(set);
        });
    }
    pub fn with_orientation(side: usize, orientation: Orientation, draw: impl FnOnce(&Self)) {
        Self::with_size(side, |set| {
            // Rotate the cached rasters only when their facing changes. A retained
            // color check mask may still share its king's previous raster.
            if set.orientation != orientation {
                for color in [Color::White, Color::Black] {
                    if set.orientation.rotates(color) != orientation.rotates(color) {
                        let first = Self::index(color.pawn());
                        for sprite in &mut set.sprites[first..first + 6] {
                            std::sync::Arc::make_mut(&mut sprite.0).reverse();
                        }
                    }
                }
                set.orientation = orientation;
                set.promotions = Default::default();
            }
            draw(set);
        });
    }
    fn index(piece: Piece) -> usize {
        usize::from(piece.role) - usize::from(Role::Pawn)
            + if piece.color.is_black() { 6 } else { 0 }
    }
    #[cfg(feature = "color")]
    pub fn shared_sprite(&self, piece: Piece) -> Raster {
        self.sprites[Self::index(piece)].0.clone()
    }
    pub fn sprite(&self, piece: Piece) -> &[(u8, u8)] {
        &self.sprites[Self::index(piece)].0
    }
    pub fn upside_down(&self, piece: Piece) -> bool {
        self.orientation.rotates(piece.color)
    }
    // Cache only requested choices, dropping them with the current square size.
    pub fn promotion(&self, piece: Piece) -> &[(u8, u8)] {
        let index = Self::index(piece);
        &self.promotions[index]
            .get_or_init(|| {
                let mut sprite = Sprite::promotion(SOURCES[index], self.side);
                if self.upside_down(piece) {
                    std::sync::Arc::make_mut(&mut sprite.0).reverse();
                }
                sprite
            })
            .0
    }
    pub fn pixel(&self, piece: Piece, x: usize, y: usize, bg: u8) -> u8 {
        let (value, transparent) = self.sprite(piece)[y * self.side + x];
        Self::blend(value, transparent, bg)
    }
    pub fn blend(value: u8, transparent: u8, bg: u8) -> u8 {
        value + ((u16::from(bg) * u16::from(transparent) + 127) / 255) as u8
    }
}

#[test]
fn artwork_survives_resizing() {
    for side in [158, 134, 180, 158] {
        Pieces::with_size(side, |set| {
            let unique: std::collections::HashSet<_> = set.sprites.iter().map(|s| &s.0).collect();
            assert_eq!(unique.len(), 12);
            for sprite in &set.sprites {
                assert_eq!(sprite.0.len(), side * side);
                assert_eq!(sprite.0[0], (0, 255));
                assert!(sprite.0.contains(&(0, 0)));
            }
        });
    }
}
