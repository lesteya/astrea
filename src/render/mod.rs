//! Rendering runtime: values → HTML, attributes, components, fast paths.
//!
//! - `value`: the `#(value)` output table, `Safe`/`raw`, `Tag`, `render_*`;
//! - `attributes`: attribute rules and `AttrTemplate` (`__rt.attrs`/`cattrs`);
//! - `component`: `Component`, `ComponentFactory`, `mkcomp`;
//! - `fast`: Rust-executed loops and component bodies;
//! - `ctx`: the render context stack (`current_ctx`);
//! - `debug`: error locations (bridge to `astrea._debug`);
//! - `escape`, `url`: escaping and URL checks.

mod attributes;
mod component;
mod ctx;
mod debug;
mod escape;
mod fast;
mod url;
mod value;

pub use attributes::{attrs, cattrs, AttrTemplate};
pub use component::{missing, mkcomp, Component, ComponentFactory};
pub use ctx::{ambient_var, current_ctx};
pub use fast::{each, make_body, make_loop, BodyTemplate, Frag, LoopRun, LoopTemplate};
pub use value::{raw, render_bytes, render_str, selfclose, tag, Safe, SelfClose, Tag};
