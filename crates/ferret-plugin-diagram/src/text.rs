//! Diagrams that are written: Mermaid and Graphviz.
use merman::Renderer;
use merman::svg::SvgPipeline;

use crate::Page;

pub fn mermaid(source: &str) -> Result<Vec<Page>, String> {
    let draw = |safe: bool| {
        let mut renderer = Renderer::builder().fast_defaults();
        if safe {
            renderer = renderer.with_svg_pipeline(SvgPipeline::resvg_safe());
        }
        let renderer = renderer.build().map_err(|e| e.to_string())?;
        let drawn = renderer.render_svg(source).map_err(|e| e.to_string())?;
        Ok::<_, String>(drawn.svg().to_owned())
    };
    let mut svg = draw(false)?;
    // Letters of a web page are not seen in a drawing: asked for again as letters of SVG.
    if svg.contains("<foreignObject") {
        // With other letters they may take a little more than was thought.
        svg = draw(true)?.replace("overflow:hidden", "overflow:visible");
    }
    Ok(vec![Page {
        title: String::new(),
        svg,
    }])
}

pub fn graphviz(source: &str) -> Result<Vec<Page>, String> {
    let graph = layout::gv::DotParser::new(source).process()?;
    let mut builder = layout::gv::GraphBuilder::new();
    builder.visit_graph(&graph);
    let mut graph = builder.get();
    let mut out = layout::backends::svg::SVGWriter::new();
    graph.do_it(false, false, false, &mut out);
    Ok(vec![Page {
        title: String::new(),
        svg: out.finalize(),
    }])
}
