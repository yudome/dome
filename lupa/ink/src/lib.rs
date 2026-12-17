mod annotate;
mod board;
mod raster;
mod shape;
mod stroke;

pub use annotate::Annotation;
pub use board::{Entry, InkBoard};
pub use lupa_core::ids::AgentId;
pub use raster::{Canvas, EncodingError, Rgba, rasterize};
pub use shape::{Hint, classify};
pub use stroke::{MAX_POINTS, Point, Rect, Stroke, StrokeBuilder};
