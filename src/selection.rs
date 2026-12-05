use crate::iterator::pattern;
use crate::shape::shape_type;

pub const DEFAULT_CENTER_X: f64 = 0.0;
pub const DEFAULT_CENTER_Z: f64 = 0.0;
pub const DEFAULT_RADIUS: f64 = 500.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChunkCoord {
    pub x: i32,
    pub z: i32,
}

impl ChunkCoord {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }
}

/// A pattern name with an optional value, written `type=value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub kind: String,
    pub value: Option<String>,
}

impl Parameter {
    pub fn new(kind: &str, value: Option<&str>) -> Self {
        Self {
            kind: kind.to_string(),
            value: value.map(str::to_string),
        }
    }

    /// Parses `type=value` the way Chunky's `Parameter.of(expression)` does.
    pub fn parse(expression: &str) -> Self {
        let mut parts = expression.split('=');
        let kind = parts.next().unwrap_or_default();
        Self::new(kind, parts.next())
    }
}

impl std::fmt::Display for Parameter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.value {
            Some(value) => write!(f, "{}={value}", self.kind),
            None => f.write_str(&self.kind),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub world: String,
    pub center_x: f64,
    pub center_z: f64,
    pub radius_x: f64,
    pub radius_z: f64,
    pub pattern: Parameter,
    pub shape: String,
    pub rate_limit: i32,
    pub center_chunk_x: i32,
    pub center_chunk_z: i32,
    pub radius_chunks_x: i32,
    pub radius_chunks_z: i32,
    pub diameter_chunks_x: i32,
    pub diameter_chunks_z: i32,
    pub center_region_x: i32,
    pub center_region_z: i32,
    pub radius_regions_x: i32,
    pub radius_regions_z: i32,
}

impl Selection {
    #[expect(clippy::cast_possible_truncation, reason = "Java casts double to int")]
    fn new(builder: &SelectionBuilder) -> Self {
        let center_chunk_x = (builder.center_x as i32) >> 4;
        let center_chunk_z = (builder.center_z as i32) >> 4;
        let radius_chunks_x = (builder.radius_x / 16.0).ceil() as i32;
        let radius_chunks_z = (builder.radius_z / 16.0).ceil() as i32;
        // Chunky divides by 32f here, so the division happens in single precision.
        #[expect(clippy::cast_precision_loss, reason = "matches Chunky's float math")]
        let regions = |chunks: i32| (chunks as f32 / 32.0).ceil() as i32;
        Self {
            world: builder.world.clone(),
            center_x: builder.center_x,
            center_z: builder.center_z,
            radius_x: builder.radius_x,
            radius_z: builder.radius_z,
            pattern: builder.pattern.clone(),
            shape: builder.shape.clone(),
            rate_limit: builder.rate_limit,
            center_chunk_x,
            center_chunk_z,
            radius_chunks_x,
            radius_chunks_z,
            diameter_chunks_x: 2 * radius_chunks_x + 1,
            diameter_chunks_z: 2 * radius_chunks_z + 1,
            center_region_x: center_chunk_x >> 5,
            center_region_z: center_chunk_z >> 5,
            radius_regions_x: regions(radius_chunks_x),
            radius_regions_z: regions(radius_chunks_z),
        }
    }
}

/// The command sender's working selection, edited by `/chunky world`, `radius` and so on.
#[derive(Clone, Debug)]
pub struct SelectionBuilder {
    pub world: String,
    pub center_x: f64,
    pub center_z: f64,
    pub radius_x: f64,
    pub radius_z: f64,
    pub pattern: Parameter,
    pub shape: String,
    pub rate_limit: i32,
}

impl SelectionBuilder {
    pub fn new(world: &str) -> Self {
        Self {
            world: world.to_string(),
            center_x: DEFAULT_CENTER_X,
            center_z: DEFAULT_CENTER_Z,
            radius_x: DEFAULT_RADIUS,
            radius_z: DEFAULT_RADIUS,
            pattern: Parameter::new(pattern::RING, None),
            shape: shape_type::SQUARE.to_string(),
            rate_limit: 0,
        }
    }

    pub fn center(&mut self, x: f64, z: f64) -> &mut Self {
        self.center_x = x;
        self.center_z = z;
        self
    }

    pub fn radius(&mut self, radius: f64) -> &mut Self {
        self.radius_x = radius;
        self.radius_z = radius;
        self
    }

    pub fn build(&self) -> Selection {
        Selection::new(self)
    }
}
