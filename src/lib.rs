use pyo3::prelude::*;

mod compile;
mod fastexpr;
mod render;

pyo3::create_exception!(astrea._core, CompileError, pyo3::exceptions::PyException);
pyo3::create_exception!(astrea._core, UnsafeURLError, pyo3::exceptions::PyValueError);

#[pymodule(gil_used = false)]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("CompileError", m.py().get_type::<CompileError>())?;
    m.add("UnsafeURLError", m.py().get_type::<UnsafeURLError>())?;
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
    m.add_function(wrap_pyfunction!(compile::compile_source, m)?)?;
    m.add("MISSING", render::missing(m.py())?)?;
    Ok(())
}
