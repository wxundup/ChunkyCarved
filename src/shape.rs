use crate::selection::Selection;

pub mod shape_type {
    pub const CIRCLE: &str = "circle";
    pub const DIAMOND: &str = "diamond";
    pub const ELLIPSE: &str = "ellipse";
    pub const HEXAGON: &str = "hexagon";
    pub const OVAL: &str = "oval";
    pub const PENTAGON: &str = "pentagon";
    pub const RECTANGLE: &str = "rectangle";
    pub const SQUARE: &str = "square";
    pub const STAR: &str = "star";
    pub const TRIANGLE: &str = "triangle";
    pub const ALL: [&str; 9] = [
        CIRCLE, DIAMOND, ELLIPSE, HEXAGON, PENTAGON, RECTANGLE, SQUARE, STAR, TRIANGLE,
    ];
}

type Point = (f64, f64);

/// The area a selection covers, tested against chunk centres.
pub enum Shape {
    Circle { center: Point, radius: f64 },
    Ellipse { center: Point, radii: Point },
    Box { min: Point, max: Point },
    /// Convex polygon whose points wind so that the inside is left of every edge.
    Polygon(Vec<Point>),
    Star { points: [Point; 5] },
}

/// Port of Chunky's `ShapeUtil.insideLine`: C is left of the line A to B.
fn inside_line(a: Point, b: Point, c: Point) -> bool {
    (b.0 - a.0) * (c.1 - a.1) > (b.1 - a.1) * (c.0 - a.0)
}

fn on_circle(center: Point, radius: f64, degrees: f64) -> Point {
    let radians = degrees.to_radians();
    (center.0 + radius * radians.cos(), center.1 + radius * radians.sin())
}

impl Shape {
    /// Builds the shape for a selection; chunk-aligned shapes snap to whole chunks like Chunky's.
    pub fn new(selection: &Selection, chunk_aligned: bool) -> Self {
        let (center, radius_x, radius_z) = if chunk_aligned {
            let center = (
                f64::from(selection.center_chunk_x << 4) + 8.0,
                f64::from(selection.center_chunk_z << 4) + 8.0,
            );
            let diameter_x = f64::from(selection.diameter_chunks_x << 4);
            let diameter_z = f64::from(selection.diameter_chunks_z << 4);
            (center, diameter_x / 2.0, diameter_z / 2.0)
        } else {
            (
                (selection.center_x, selection.center_z),
                selection.radius_x,
                selection.radius_z,
            )
        };
        let (cx, cz) = center;
        let r = radius_x;
        match selection.shape.as_str() {
            shape_type::CIRCLE => Self::Circle { center, radius: r },
            shape_type::ELLIPSE | shape_type::OVAL => Self::Ellipse {
                center,
                radii: (radius_x, radius_z),
            },
            shape_type::RECTANGLE => Self::Box {
                min: (cx - radius_x, cz - radius_z),
                max: (cx + radius_x, cz + radius_z),
            },
            shape_type::DIAMOND => {
                Self::Polygon(vec![(cx, cz + r), (cx - r, cz), (cx, cz - r), (cx + r, cz)])
            }
            shape_type::TRIANGLE => {
                Self::Polygon(vec![(cx + r, cz + r), (cx - r, cz + r), (cx, cz - r)])
            }
            shape_type::PENTAGON => Self::Polygon(
                [54.0, 126.0, 198.0, 270.0, 342.0]
                    .iter()
                    .map(|&d| on_circle(center, r, d))
                    .collect(),
            ),
            shape_type::HEXAGON => Self::Polygon(
                [60.0, 120.0, 180.0, 240.0, 300.0, 360.0]
                    .iter()
                    .map(|&d| on_circle(center, r, d))
                    .collect(),
            ),
            shape_type::STAR => Self::Star {
                points: [54.0, 126.0, 198.0, 270.0, 342.0].map(|d| on_circle(center, r, d)),
            },
            _ => Self::Box {
                min: (cx - r, cz - r),
                max: (cx + r, cz + r),
            },
        }
    }

    pub fn is_bounding(&self, x: f64, z: f64) -> bool {
        let c = (x, z);
        match self {
            Self::Circle { center, radius } => (center.0 - x).hypot(center.1 - z) <= *radius,
            Self::Ellipse { center, radii } => {
                (x - center.0).powi(2) / radii.0.powi(2) + (z - center.1).powi(2) / radii.1.powi(2)
                    <= 1.0
            }
            Self::Box { min, max } => x >= min.0 && x <= max.0 && z >= min.1 && z <= max.1,
            Self::Polygon(points) => (0..points.len())
                .all(|i| inside_line(points[i], points[(i + 1) % points.len()], c)),
            Self::Star { points: [p1, p2, p3, p4, p5] } => {
                // A pentagram is the union of five overlapping quadrilaterals made of its lines.
                let l13 = inside_line(*p1, *p3, c);
                let l24 = inside_line(*p2, *p4, c);
                let l35 = inside_line(*p3, *p5, c);
                let l41 = inside_line(*p4, *p1, c);
                let l52 = inside_line(*p5, *p2, c);
                (l13 && l24 && l35 && l41)
                    || (l24 && l35 && l41 && l52)
                    || (l35 && l41 && l52 && l13)
                    || (l41 && l52 && l13 && l24)
                    || (l52 && l13 && l24 && l35)
            }
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iterator;
    use crate::selection::SelectionBuilder;

    // Ported from Chunky's ShapeTest.
    fn count(shape: &str) -> usize {
        let mut builder = SelectionBuilder::new("world");
        builder.center(-500.0, 500.0);
        builder.radius_x = 1000.0;
        builder.radius_z = 500.0;
        builder.shape = shape.to_string();
        let selection = builder.build();
        let shape = Shape::new(&selection, true);
        iterator::create(&selection, 0)
            .filter(|c| shape.is_bounding(f64::from((c.x << 4) + 8), f64::from((c.z << 4) + 8)))
            .count()
    }

    #[test]
    fn shape_counts_match_chunky() {
        assert_eq!(count("square"), 16129);
        assert_eq!(count("circle"), 12645);
        assert_eq!(count("triangle"), 8065);
        assert_eq!(count("diamond"), 8065);
        assert_eq!(count("pentagon"), 9593);
        assert_eq!(count("star"), 4518);
        assert_eq!(count("rectangle"), 8255);
        assert_eq!(count("ellipse"), 6503);
    }

}
