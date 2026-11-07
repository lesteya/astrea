//! `astrea._core`: the compiler (`.astrea` → Python module source) and the
//! rendering runtime used by the generated code.

use pyo3::prelude::*;

mod compile;
mod config;
mod render;

pyo3::create_exception!(astrea._core, CompileError, pyo3::exceptions::PyException);
pyo3::create_exception!(astrea._core, UnsafeURLError, pyo3::exceptions::PyValueError);

#[pymodule(gil_used = false)]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    config::init_from_env();
    let py = m.py();
    m.add("CompileError", py.get_type::<CompileError>())?;
    m.add("UnsafeURLError", py.get_type::<UnsafeURLError>())?;
    m.add_class::<render::Safe>()?;
    m.add_class::<render::Tag>()?;
    m.add_class::<render::Component>()?;
    m.add_class::<render::SelfClose>()?;
    m.add_class::<render::ComponentFactory>()?;
    m.add_class::<render::Frag>()?;
    m.add_class::<render::LoopRun>()?;
    m.add_class::<render::LoopTemplate>()?;
    m.add_class::<render::BodyTemplate>()?;
    m.add_class::<render::AttrTemplate>()?;
    m.add_function(wrap_pyfunction!(render::raw, m)?)?;
    m.add("safe", m.getattr("raw")?)?;
    m.add_function(wrap_pyfunction!(render::tag, m)?)?;
    m.add_function(wrap_pyfunction!(render::attrs, m)?)?;
    m.add_function(wrap_pyfunction!(render::cattrs, m)?)?;
    m.add_function(wrap_pyfunction!(render::selfclose, m)?)?;
    m.add_function(wrap_pyfunction!(render::mkcomp, m)?)?;
    m.add_function(wrap_pyfunction!(render::make_loop, m)?)?;
    m.add_function(wrap_pyfunction!(render::each, m)?)?;
    m.add_function(wrap_pyfunction!(render::make_body, m)?)?;
    m.add_function(wrap_pyfunction!(render::render_str, m)?)?;
    m.add_function(wrap_pyfunction!(render::render_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(render::current_ctx, m)?)?;
    m.add("ctx_var", render::ambient_var(py)?.clone_ref(py))?;
    m.add_function(wrap_pyfunction!(config::configure, m)?)?;
    m.add_function(wrap_pyfunction!(config::get_config, m)?)?;
    m.add_function(wrap_pyfunction!(compile::compile_source, m)?)?;
    m.add("MISSING", render::missing(py)?)?;
    Ok(())
}
