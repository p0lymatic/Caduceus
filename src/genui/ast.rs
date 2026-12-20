//! Closed AST for Generative UI documents (`caduceus-ui`).

#[derive(Debug, Clone)]
pub struct UiDocument {
    pub meta: UiMeta,
    pub raw_css: String,
    pub warnings: Vec<String>,
    pub root: Vec<UiNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiPlacement {
    #[default]
    Inline,
    Dock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationPreset {
    FadeIn,
    SlideUp,
    SlideDown,
    Pop,
    Pulse,
    Spin,
    Shimmer,
}

impl AnimationPreset {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fade-in" | "fade" => Some(Self::FadeIn),
            "slide-up" => Some(Self::SlideUp),
            "slide-down" => Some(Self::SlideDown),
            "pop" | "bounce" => Some(Self::Pop),
            "pulse" => Some(Self::Pulse),
            "spin" | "rotate" => Some(Self::Spin),
            "shimmer" => Some(Self::Shimmer),
            _ => None,
        }
    }

    pub fn css_class(self) -> &'static str {
        match self {
            Self::FadeIn => "genui-anim-fade-in",
            Self::SlideUp => "genui-anim-slide-up",
            Self::SlideDown => "genui-anim-slide-down",
            Self::Pop => "genui-anim-pop",
            Self::Pulse => "genui-anim-pulse",
            Self::Spin => "genui-anim-spin",
            Self::Shimmer => "genui-anim-shimmer",
        }
    }

    pub const ALL_CLASSES: &'static [&'static str] = &[
        "genui-anim-fade-in",
        "genui-anim-slide-up",
        "genui-anim-slide-down",
        "genui-anim-pop",
        "genui-anim-pulse",
        "genui-anim-spin",
        "genui-anim-shimmer",
    ];
}

#[derive(Debug, Clone, Default)]
pub struct UiMeta {
    pub id: Option<String>,
    pub title: String,
    pub subtitle: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub placement: UiPlacement,
}

#[derive(Debug, Clone)]
pub struct CommonAttrs {
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub visible: bool,
    pub expand: bool,
    pub halign: Align,
    pub valign: Align,
    pub tooltip: Option<String>,
    pub animate: Option<AnimationPreset>,
}

impl Default for CommonAttrs {
    fn default() -> Self {
        Self {
            id: None,
            classes: Vec::new(),
            visible: true,
            expand: false,
            halign: Align::Fill,
            valign: Align::Fill,
            tooltip: None,
            animate: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Fill,
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextStyle {
    #[default]
    Body,
    Title,
    Heading,
    Caption,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Default,
    Muted,
    Accent,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonStyle {
    #[default]
    Default,
    Suggested,
    Destructive,
    Flat,
    Pill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionSpec {
    None,
    Copy { payload: String },
    Toggle { target_id: String },
    Draft { payload: String },
    Send { payload: String },
}

#[derive(Debug, Clone)]
pub struct TabItem {
    pub title: String,
    pub icon: Option<String>,
    pub children: Vec<UiNode>,
}

#[derive(Debug, Clone)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChartKind {
    #[default]
    Bar,
    Line,
    Donut,
    Sparkline,
}

#[derive(Debug, Clone)]
pub struct ChartSeries {
    pub name: String,
    pub color: Option<String>,
    pub values: Vec<f64>,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ChartSpec {
    pub attrs: CommonAttrs,
    pub kind: ChartKind,
    pub title: Option<String>,
    pub height: i32,
    pub series: Vec<ChartSeries>,
}

#[derive(Debug, Clone)]
pub enum UiNode {
    Box {
        attrs: CommonAttrs,
        direction: Direction,
        gap: i32,
        children: Vec<UiNode>,
    },
    Grid {
        attrs: CommonAttrs,
        columns: u32,
        row_gap: i32,
        col_gap: i32,
        children: Vec<UiNode>,
    },
    Flow {
        attrs: CommonAttrs,
        gap: i32,
        children: Vec<UiNode>,
    },
    Scroll {
        attrs: CommonAttrs,
        max_height: Option<i32>,
        children: Vec<UiNode>,
    },
    Card {
        attrs: CommonAttrs,
        title: Option<String>,
        subtitle: Option<String>,
        children: Vec<UiNode>,
    },
    Divider {
        attrs: CommonAttrs,
        vertical: bool,
    },
    Group {
        attrs: CommonAttrs,
        title: Option<String>,
        description: Option<String>,
        children: Vec<UiNode>,
    },
    Row {
        attrs: CommonAttrs,
        title: String,
        subtitle: Option<String>,
        icon: Option<String>,
        children: Vec<UiNode>,
    },
    Expander {
        attrs: CommonAttrs,
        title: String,
        subtitle: Option<String>,
        expanded: bool,
        children: Vec<UiNode>,
    },
    Tabs {
        attrs: CommonAttrs,
        tabs: Vec<TabItem>,
    },
    Text {
        attrs: CommonAttrs,
        text: String,
        style: TextStyle,
        tone: Tone,
        selectable: bool,
    },
    Badge {
        attrs: CommonAttrs,
        text: String,
        tone: Tone,
    },
    Icon {
        attrs: CommonAttrs,
        name: String,
        size: i32,
    },
    Svg {
        attrs: CommonAttrs,
        xml: String,
        width: u32,
        height: u32,
    },
    Progress {
        attrs: CommonAttrs,
        value: f64,
        text: Option<String>,
    },
    Input {
        attrs: CommonAttrs,
        name: String,
        value: String,
        placeholder: Option<String>,
    },
    Textarea {
        attrs: CommonAttrs,
        name: String,
        value: String,
        placeholder: Option<String>,
        rows: i32,
    },
    Switch {
        attrs: CommonAttrs,
        name: String,
        checked: bool,
    },
    Select {
        attrs: CommonAttrs,
        name: String,
        selected: usize,
        options: Vec<SelectOption>,
    },
    Slider {
        attrs: CommonAttrs,
        name: String,
        min: f64,
        max: f64,
        value: f64,
        step: f64,
    },
    Chart(ChartSpec),
    Button {
        attrs: CommonAttrs,
        label: String,
        icon: Option<String>,
        style: ButtonStyle,
        action: ActionSpec,
    },
}
