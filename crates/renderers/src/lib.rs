pub mod dot;
pub mod html;
pub mod layout;
pub mod mermaid;
pub mod svg;

use std::fmt;
use std::str::FromStr;

use graph_core::CallGraph;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputFormat {
    #[default]
    Mermaid,
    Dot,
    Svg,
    Html,
    Json,
}

impl FromStr for OutputFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "mermaid" | "mmd" => Ok(Self::Mermaid),
            "dot" | "graphviz" => Ok(Self::Dot),
            "svg" => Ok(Self::Svg),
            "html" | "interactive" => Ok(Self::Html),
            "json" => Ok(Self::Json),
            other => Err(format!(
                "Unknown format '{other}'. Expected one of: mermaid, dot, svg, html, json"
            )),
        }
    }
}

impl fmt::Display for OutputFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mermaid => write!(f, "mermaid"),
            Self::Dot => write!(f, "dot"),
            Self::Svg => write!(f, "svg"),
            Self::Html => write!(f, "html"),
            Self::Json => write!(f, "json"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutDirection {
    #[default]
    TopDown,
    LeftRight,
}

#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub direction: LayoutDirection,
    pub show_fees: bool,
    pub show_args: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            direction: LayoutDirection::TopDown,
            show_fees: true,
            show_args: true,
        }
    }
}

/// Renders a `CallGraph` into the requested output format.
pub fn render(graph: &CallGraph, format: OutputFormat, opts: &RenderOptions) -> String {
    match format {
        OutputFormat::Mermaid => mermaid::render_mermaid(graph, opts),
        OutputFormat::Dot => dot::render_dot(graph, opts),
        OutputFormat::Svg => svg::render_svg(graph, opts),
        OutputFormat::Html => html::render_html(graph, opts),
        OutputFormat::Json => {
            serde_json::to_string_pretty(graph).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
        }
    }
}
