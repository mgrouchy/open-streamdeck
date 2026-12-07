use super::{model::Key, preview::Preview};
use open_streamdeck::layout::SIDE;

type Rgb = [u8; 3];
type Point = (f32, f32);

// The keybed behind the rounded corners must match theme::BED.
const BED: Rgb = [34, 35, 43];

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0., 1.);
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

// Signed distances in panel pixels; the one-pixel transition antialiases edges.
fn rounded((x, y): Point, inset: f32, r: f32) -> f32 {
    let half = SIDE as f32 / 2.;
    let dx = (x - half).abs() - (half - inset - r);
    let dy = (y - half).abs() - (half - inset - r);
    dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - r
}
fn circle(p: Point, c: Point, r: f32) -> f32 {
    (p.0 - c.0).hypot(p.1 - c.1) - r
}
fn line(p: Point, a: Point, b: Point) -> f32 {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * x + (p.1 - a.1) * y) / (x * x + y * y)).clamp(0., 1.);
    (p.0 - a.0 - t * x).hypot(p.1 - a.1 - t * y) - 1.4
}
fn path(p: Point, points: &[Point]) -> f32 {
    points
        .windows(2)
        .map(|w| line(p, w[0], w[1]))
        .fold(f32::INFINITY, f32::min)
}

#[derive(Clone, Copy)]
enum Legend {
    Moon,
    Globe,
    Speaker,
    Mic,
    Next,
    Back,
    Command,
    Plus,
    Warning,
    Unmapped,
}
impl Legend {
    fn for_key(key: &Key) -> Self {
        if key.invalid() {
            return Self::Warning;
        }
        match key.missing_import() {
            Some("com.elgato.streamdeck.system.sleep") => Self::Moon,
            Some("com.nuagic.myip.action") => Self::Globe,
            Some("com.elgato.volume-controller.output-device-control") => Self::Speaker,
            Some("com.elgato.volume-controller.input-device-control") => Self::Mic,
            Some("com.elgato.streamdeck.page.next") => Self::Next,
            Some("com.elgato.streamdeck.page.previous") => Self::Back,
            Some(_) => Self::Unmapped,
            None if key.args.is_empty() => Self::Plus,
            None => Self::Command,
        }
    }
    fn distance(self, p: Point) -> f32 {
        let (x, y) = p;
        match self {
            Self::Moon => {
                circle(p, (36., 36.), 12.)
                    .max(-circle(p, (41., 30.), 11.))
                    .abs()
                    - 1.2
            }
            Self::Globe => {
                circle(p, (36., 36.), 12.)
                    .abs()
                    .min((((x - 36.) / 5.).hypot((y - 36.) / 12.) - 1.).abs() * 5.)
                    .min(if (x - 36.).abs() < 11. {
                        (y - 36.).abs()
                    } else {
                        99.
                    })
                    - 1.
            }
            Self::Speaker => path(
                p,
                &[
                    (24., 32.),
                    (29., 32.),
                    (36., 26.),
                    (36., 46.),
                    (29., 40.),
                    (24., 40.),
                    (24., 32.),
                ],
            )
            .min(if x > 39. {
                circle(p, (34., 36.), 9.).abs() - 1.3
            } else {
                99.
            }),
            Self::Mic => ((line(p, (36., 27.), (36., 36.)) - 3.1).abs() - 1.2)
                .min((circle(p, (36., 36.), 9.).abs() - 1.2).max(36. - y))
                .min(line(p, (36., 45.), (36., 50.)))
                .min(line(p, (31., 50.), (41., 50.))),
            Self::Next | Self::Back => {
                let q = if matches!(self, Self::Back) {
                    (72. - x, y)
                } else {
                    p
                };
                line(q, (25., 36.), (46., 36.)).min(path(q, &[(38., 28.), (46., 36.), (38., 44.)]))
            }
            Self::Command => {
                path(p, &[(25., 30.), (32., 36.), (25., 42.)]).min(line(p, (35., 43.), (46., 43.)))
            }
            Self::Plus => line(p, (32., 36.), (40., 36.)).min(line(p, (36., 32.), (36., 40.))),
            Self::Warning => line(p, (36., 27.), (36., 38.)).min(circle(p, (36., 45.), 1.8)),
            Self::Unmapped => path(
                p,
                &[(36., 26.), (46., 36.), (36., 46.), (26., 36.), (36., 26.)],
            ),
        }
    }
}

// A chrome layer for the editor only. Zoom shows the actual unframed panel JPEG.
pub fn render(key: &Key) -> Preview {
    let legend = Legend::for_key(key);
    let (top, bottom, ink) = if key.invalid() {
        ([62, 39, 48], [33, 27, 34], [250, 155, 170])
    } else if key.needs_replacement() {
        ([62, 55, 49], [36, 35, 39], [209, 188, 160])
    } else if key.args.is_empty() {
        ([44, 46, 56], [33, 35, 43], [100, 105, 119])
    } else {
        ([62, 62, 81], [41, 41, 55], [204, 198, 248])
    };
    Preview::paint(|x, y| {
        let p = (x as f32 + 0.5, y as f32 + 0.5);
        let t = p.1 / SIDE as f32;
        let rim = mix([91, 93, 109], [15, 16, 21], t);
        let base = mix(BED, [14, 15, 20], 0.5 - rounded(p, 0., 10.));
        let edge = mix(base, rim, 0.5 - rounded((p.0, p.1 + 1.), 1.5, 9.));
        let mut face = mix(top, bottom, t);
        if let Some(icon) = &key.icon {
            let coord = |v: usize| v.saturating_sub(4).min(63) * SIDE / 64;
            face = mix(
                face,
                icon.pixels()[coord(y) * SIDE + coord(x)],
                0.5 - rounded(p, 4., 7.),
            );
        } else {
            face = mix(face, ink, 0.5 - legend.distance(p))
        }
        mix(edge, face, 0.5 - rounded(p, 3., 8.))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cap_has_transparent_looking_corners_and_a_quiet_empty_face() {
        let p = render(&Key::default());
        assert_eq!(p.pixels()[0], BED);
        assert_ne!(p.pixels()[SIDE * 36 + 36], p.pixels()[SIDE * 30 + 30]);
    }
}
