//! Real-time primitives for Insigh: wait-free SPSC ring buffer, triple buffer,
//! denormal guard, and zero-allocation helpers.

#![warn(missing_docs)]

pub mod guard;
pub mod spsc;
pub mod triple;

pub use guard::DenormalGuard;
pub use spsc::{Consumer, Producer, ring};
pub use triple::{TripleConsumer, TripleProducer, triple_buffer};
