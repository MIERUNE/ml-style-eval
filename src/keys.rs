// Regenerate this module with scripts/gen-property-keys.ts and reference/v8.json.

//! Layer and property identifiers, slot assignments, and metadata for the bundled style reference.

use crate::spec::{DefaultValue, Spec, Values};
use crate::style::Key;
use alloc::string::String;
use alloc::string::ToString;

/// Kind of layer declared by the style.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LayerType {
    /// `background`
    Background,
    /// `fill`
    Fill,
    /// `line`
    Line,
    /// `circle`
    Circle,
    /// `raster`
    Raster,
    /// `symbol`
    Symbol,
    /// `hillshade`
    Hillshade,
    /// `color-relief`
    ColorRelief,
    /// `heatmap`
    Heatmap,
    /// `fill-extrusion`
    FillExtrusion,
    /// Preserve the source name of a layer kind outside the bundled reference.
    Unsupported(String),
}

impl LayerType {
    /// Parse a layer type, preserving unknown names in `Unsupported`.
    pub fn parse(ty: &str) -> LayerType {
        match ty {
            "background" => LayerType::Background,
            "fill" => LayerType::Fill,
            "line" => LayerType::Line,
            "circle" => LayerType::Circle,
            "raster" => LayerType::Raster,
            "symbol" => LayerType::Symbol,
            "hillshade" => LayerType::Hillshade,
            "color-relief" => LayerType::ColorRelief,
            "heatmap" => LayerType::Heatmap,
            "fill-extrusion" => LayerType::FillExtrusion,
            _ => LayerType::Unsupported(ty.to_string()),
        }
    }

    /// The string accepted in a layer declaration.
    pub fn name(&self) -> &str {
        match self {
            LayerType::Background => "background",
            LayerType::Fill => "fill",
            LayerType::Line => "line",
            LayerType::Circle => "circle",
            LayerType::Raster => "raster",
            LayerType::Symbol => "symbol",
            LayerType::Hillshade => "hillshade",
            LayerType::ColorRelief => "color-relief",
            LayerType::Heatmap => "heatmap",
            LayerType::FillExtrusion => "fill-extrusion",
            LayerType::Unsupported(ty) => ty,
        }
    }

    /// Row in the layout and paint slot tables, if present.
    pub(crate) fn index(&self) -> Option<usize> {
        match self {
            LayerType::Background => Some(0),
            LayerType::Fill => Some(1),
            LayerType::Line => Some(2),
            LayerType::Circle => Some(3),
            LayerType::Raster => Some(4),
            LayerType::Symbol => Some(5),
            LayerType::Hillshade => Some(6),
            LayerType::ColorRelief => Some(7),
            LayerType::Heatmap => Some(8),
            LayerType::FillExtrusion => Some(9),
            LayerType::Unsupported(_) => None,
        }
    }
}

impl LayerType {
    /// The built-in `<type>-layer-opacity` property, when available.
    pub fn layer_opacity_key(&self) -> Option<Paint> {
        match self {
            Self::Fill => Some(Paint::FillLayerOpacity),
            Self::Line => Some(Paint::LineLayerOpacity),
            _ => None,
        }
    }
}

impl LayerType {
    /// The built-in `<type>-layer-blend` property, when available.
    pub fn layer_blend_key(&self) -> Option<Paint> {
        match self {
            Self::Fill => Some(Paint::FillLayerBlend),
            Self::Line => Some(Paint::LineLayerBlend),
            Self::Raster => Some(Paint::RasterLayerBlend),
            _ => None,
        }
    }
}

/// Enumerated property values, including element types of arrays.
pub mod values {
    property_enum! {
        Visibility {
            Visible => "visible",
            None => "none",
        }
    }
    property_enum! {
        LayerBlend {
            Normal => "normal",
            Multiply => "multiply",
            Color => "color",
            Luminosity => "luminosity",
            PlusLighter => "plus-lighter",
            Screen => "screen",
            Overlay => "overlay",
            Difference => "difference",
            Exclusion => "exclusion",
            SoftLight => "soft-light",
            HardLight => "hard-light",
            Darken => "darken",
            Lighten => "lighten",
            ColorDodge => "color-dodge",
            ColorBurn => "color-burn",
            Hue => "hue",
            Saturation => "saturation",
        }
    }
    property_enum! {
        TranslateAnchor {
            Map => "map",
            Viewport => "viewport",
        }
    }
    property_enum! {
        LineCap {
            Butt => "butt",
            Round => "round",
            Square => "square",
        }
    }
    property_enum! {
        LineJoin {
            Bevel => "bevel",
            Round => "round",
            Miter => "miter",
        }
    }
    property_enum! {
        CirclePitchScale {
            Map => "map",
            Viewport => "viewport",
        }
    }
    property_enum! {
        CirclePitchAlignment {
            Map => "map",
            Viewport => "viewport",
        }
    }
    property_enum! {
        Resampling {
            Linear => "linear",
            Nearest => "nearest",
        }
    }
    property_enum! {
        RasterResampling {
            Linear => "linear",
            Nearest => "nearest",
        }
    }
    property_enum! {
        SymbolPlacement {
            Point => "point",
            Line => "line",
            LineCenter => "line-center",
        }
    }
    property_enum! {
        SymbolZOrder {
            Auto => "auto",
            ViewportY => "viewport-y",
            Source => "source",
        }
    }
    property_enum! {
        Overlap {
            Never => "never",
            Always => "always",
            Cooperative => "cooperative",
        }
    }
    property_enum! {
        IconRotationAlignment {
            Map => "map",
            Viewport => "viewport",
            Auto => "auto",
        }
    }
    property_enum! {
        IconTextFit {
            None => "none",
            Width => "width",
            Height => "height",
            Both => "both",
        }
    }
    property_enum! {
        Anchor {
            Center => "center",
            Left => "left",
            Right => "right",
            Top => "top",
            Bottom => "bottom",
            TopLeft => "top-left",
            TopRight => "top-right",
            BottomLeft => "bottom-left",
            BottomRight => "bottom-right",
        }
    }
    property_enum! {
        IconPitchAlignment {
            Map => "map",
            Viewport => "viewport",
            Auto => "auto",
        }
    }
    property_enum! {
        TextPitchAlignment {
            Map => "map",
            Viewport => "viewport",
            Auto => "auto",
        }
    }
    property_enum! {
        TextRotationAlignment {
            Map => "map",
            Viewport => "viewport",
            ViewportGlyph => "viewport-glyph",
            Auto => "auto",
        }
    }
    property_enum! {
        TextJustify {
            Auto => "auto",
            Left => "left",
            Center => "center",
            Right => "right",
        }
    }
    property_enum! {
        TextWritingMode {
            Horizontal => "horizontal",
            Vertical => "vertical",
        }
    }
    property_enum! {
        TextTransform {
            None => "none",
            Uppercase => "uppercase",
            Lowercase => "lowercase",
        }
    }
    property_enum! {
        SymbolHeightAnchor {
            Ground => "ground",
            Absolute => "absolute",
        }
    }
    property_enum! {
        HillshadeIlluminationAnchor {
            Map => "map",
            Viewport => "viewport",
        }
    }
    property_enum! {
        HillshadeMethod {
            Standard => "standard",
            Basic => "basic",
            Combined => "combined",
            Igor => "igor",
            Multidirectional => "multidirectional",
        }
    }
    property_enum! {
        HeatmapGeometryMode {
            Point => "point",
            Line => "line",
            Polygon => "polygon",
        }
    }
    property_enum! {
        FillExtrusionRoofShape {
            Flat => "flat",
            Skillion => "skillion",
            Gabled => "gabled",
            Hipped => "hipped",
            HalfHipped => "half_hipped",
            Pyramidal => "pyramidal",
            Mansard => "mansard",
            Gambrel => "gambrel",
            Saltbox => "saltbox",
            Round => "round",
            Dome => "dome",
        }
    }
}

/// Typed identifier for a bundled layout property.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layout {
    /// `visibility`
    Visibility,
    /// `fill-sort-key`
    FillSortKey,
    /// `line-cap`
    LineCap,
    /// `line-join`
    LineJoin,
    /// `line-miter-limit`
    LineMiterLimit,
    /// `line-round-limit`
    LineRoundLimit,
    /// `line-sort-key`
    LineSortKey,
    /// `circle-sort-key`
    CircleSortKey,
    /// `symbol-placement`
    SymbolPlacement,
    /// `symbol-spacing`
    SymbolSpacing,
    /// `symbol-avoid-edges`
    SymbolAvoidEdges,
    /// `symbol-sort-key`
    SymbolSortKey,
    /// `symbol-z-order`
    SymbolZOrder,
    /// `icon-allow-overlap`
    IconAllowOverlap,
    /// `icon-overlap`
    IconOverlap,
    /// `icon-ignore-placement`
    IconIgnorePlacement,
    /// `icon-optional`
    IconOptional,
    /// `icon-rotation-alignment`
    IconRotationAlignment,
    /// `icon-size`
    IconSize,
    /// `icon-text-fit`
    IconTextFit,
    /// `icon-text-fit-padding`
    IconTextFitPadding,
    /// `icon-image`
    IconImage,
    /// `icon-rotate`
    IconRotate,
    /// `icon-padding`
    IconPadding,
    /// `icon-keep-upright`
    IconKeepUpright,
    /// `icon-offset`
    IconOffset,
    /// `icon-anchor`
    IconAnchor,
    /// `icon-pitch-alignment`
    IconPitchAlignment,
    /// `text-pitch-alignment`
    TextPitchAlignment,
    /// `text-rotation-alignment`
    TextRotationAlignment,
    /// `text-field`
    TextField,
    /// `text-font`
    TextFont,
    /// `text-size`
    TextSize,
    /// `text-max-width`
    TextMaxWidth,
    /// `text-line-height`
    TextLineHeight,
    /// `text-letter-spacing`
    TextLetterSpacing,
    /// `text-justify`
    TextJustify,
    /// `text-radial-offset`
    TextRadialOffset,
    /// `text-variable-anchor`
    TextVariableAnchor,
    /// `text-variable-anchor-offset`
    TextVariableAnchorOffset,
    /// `text-anchor`
    TextAnchor,
    /// `text-max-angle`
    TextMaxAngle,
    /// `text-writing-mode`
    TextWritingMode,
    /// `text-rotate`
    TextRotate,
    /// `text-padding`
    TextPadding,
    /// `text-keep-upright`
    TextKeepUpright,
    /// `text-transform`
    TextTransform,
    /// `text-offset`
    TextOffset,
    /// `text-allow-overlap`
    TextAllowOverlap,
    /// `text-overlap`
    TextOverlap,
    /// `text-ignore-placement`
    TextIgnorePlacement,
    /// `text-optional`
    TextOptional,
    /// `symbol-height-offset`
    SymbolHeightOffset,
    /// `symbol-height-anchor`
    SymbolHeightAnchor,
    /// `heatmap-geometry-mode`
    HeatmapGeometryMode,
    /// `fill-extrusion-rounded-corner-distance`
    FillExtrusionRoundedCornerDistance,
    /// `fill-extrusion-roof-shape`
    FillExtrusionRoofShape,
    /// `fill-extrusion-roof-direction`
    FillExtrusionRoofDirection,
}

impl Layout {
    /// Property identifiers indexed by their enum discriminant.
    #[rustfmt::skip]
    pub const ALL: [Layout; 58] = [
        Layout::Visibility,
        Layout::FillSortKey,
        Layout::LineCap,
        Layout::LineJoin,
        Layout::LineMiterLimit,
        Layout::LineRoundLimit,
        Layout::LineSortKey,
        Layout::CircleSortKey,
        Layout::SymbolPlacement,
        Layout::SymbolSpacing,
        Layout::SymbolAvoidEdges,
        Layout::SymbolSortKey,
        Layout::SymbolZOrder,
        Layout::IconAllowOverlap,
        Layout::IconOverlap,
        Layout::IconIgnorePlacement,
        Layout::IconOptional,
        Layout::IconRotationAlignment,
        Layout::IconSize,
        Layout::IconTextFit,
        Layout::IconTextFitPadding,
        Layout::IconImage,
        Layout::IconRotate,
        Layout::IconPadding,
        Layout::IconKeepUpright,
        Layout::IconOffset,
        Layout::IconAnchor,
        Layout::IconPitchAlignment,
        Layout::TextPitchAlignment,
        Layout::TextRotationAlignment,
        Layout::TextField,
        Layout::TextFont,
        Layout::TextSize,
        Layout::TextMaxWidth,
        Layout::TextLineHeight,
        Layout::TextLetterSpacing,
        Layout::TextJustify,
        Layout::TextRadialOffset,
        Layout::TextVariableAnchor,
        Layout::TextVariableAnchorOffset,
        Layout::TextAnchor,
        Layout::TextMaxAngle,
        Layout::TextWritingMode,
        Layout::TextRotate,
        Layout::TextPadding,
        Layout::TextKeepUpright,
        Layout::TextTransform,
        Layout::TextOffset,
        Layout::TextAllowOverlap,
        Layout::TextOverlap,
        Layout::TextIgnorePlacement,
        Layout::TextOptional,
        Layout::SymbolHeightOffset,
        Layout::SymbolHeightAnchor,
        Layout::HeatmapGeometryMode,
        Layout::FillExtrusionRoundedCornerDistance,
        Layout::FillExtrusionRoofShape,
        Layout::FillExtrusionRoofDirection,
    ];
}

/// JSON names indexed by discriminant.
const LAYOUT_NAMES: [&str; 58] = [
    "visibility",
    "fill-sort-key",
    "line-cap",
    "line-join",
    "line-miter-limit",
    "line-round-limit",
    "line-sort-key",
    "circle-sort-key",
    "symbol-placement",
    "symbol-spacing",
    "symbol-avoid-edges",
    "symbol-sort-key",
    "symbol-z-order",
    "icon-allow-overlap",
    "icon-overlap",
    "icon-ignore-placement",
    "icon-optional",
    "icon-rotation-alignment",
    "icon-size",
    "icon-text-fit",
    "icon-text-fit-padding",
    "icon-image",
    "icon-rotate",
    "icon-padding",
    "icon-keep-upright",
    "icon-offset",
    "icon-anchor",
    "icon-pitch-alignment",
    "text-pitch-alignment",
    "text-rotation-alignment",
    "text-field",
    "text-font",
    "text-size",
    "text-max-width",
    "text-line-height",
    "text-letter-spacing",
    "text-justify",
    "text-radial-offset",
    "text-variable-anchor",
    "text-variable-anchor-offset",
    "text-anchor",
    "text-max-angle",
    "text-writing-mode",
    "text-rotate",
    "text-padding",
    "text-keep-upright",
    "text-transform",
    "text-offset",
    "text-allow-overlap",
    "text-overlap",
    "text-ignore-placement",
    "text-optional",
    "symbol-height-offset",
    "symbol-height-anchor",
    "heatmap-geometry-mode",
    "fill-extrusion-rounded-corner-distance",
    "fill-extrusion-roof-shape",
    "fill-extrusion-roof-direction",
];

/// Map each layer kind's layout slots back to property identifiers.
#[rustfmt::skip]
const LAYOUT_SLOTS: [&[Option<Layout>]; 10] = [
    // background
    &[
        Some(Layout::Visibility),
    ],
    // fill
    &[
        Some(Layout::Visibility),
        Some(Layout::FillSortKey),
    ],
    // line
    &[
        Some(Layout::Visibility),
        Some(Layout::LineCap),
        Some(Layout::LineJoin),
        Some(Layout::LineMiterLimit),
        Some(Layout::LineRoundLimit),
        Some(Layout::LineSortKey),
    ],
    // circle
    &[
        Some(Layout::Visibility),
        Some(Layout::CircleSortKey),
    ],
    // raster
    &[
        Some(Layout::Visibility),
    ],
    // symbol
    &[
        Some(Layout::Visibility),
        Some(Layout::SymbolPlacement),
        Some(Layout::SymbolSpacing),
        Some(Layout::SymbolAvoidEdges),
        Some(Layout::SymbolSortKey),
        Some(Layout::SymbolZOrder),
        Some(Layout::IconAllowOverlap),
        Some(Layout::IconOverlap),
        Some(Layout::IconIgnorePlacement),
        Some(Layout::IconOptional),
        Some(Layout::IconRotationAlignment),
        Some(Layout::IconSize),
        Some(Layout::IconTextFit),
        Some(Layout::IconTextFitPadding),
        Some(Layout::IconImage),
        Some(Layout::IconRotate),
        Some(Layout::IconPadding),
        Some(Layout::IconKeepUpright),
        Some(Layout::IconOffset),
        Some(Layout::IconAnchor),
        Some(Layout::IconPitchAlignment),
        Some(Layout::TextPitchAlignment),
        Some(Layout::TextRotationAlignment),
        Some(Layout::TextField),
        Some(Layout::TextFont),
        Some(Layout::TextSize),
        Some(Layout::TextMaxWidth),
        Some(Layout::TextLineHeight),
        Some(Layout::TextLetterSpacing),
        Some(Layout::TextJustify),
        Some(Layout::TextRadialOffset),
        Some(Layout::TextVariableAnchor),
        Some(Layout::TextVariableAnchorOffset),
        Some(Layout::TextAnchor),
        Some(Layout::TextMaxAngle),
        Some(Layout::TextWritingMode),
        Some(Layout::TextRotate),
        Some(Layout::TextPadding),
        Some(Layout::TextKeepUpright),
        Some(Layout::TextTransform),
        Some(Layout::TextOffset),
        Some(Layout::TextAllowOverlap),
        Some(Layout::TextOverlap),
        Some(Layout::TextIgnorePlacement),
        Some(Layout::TextOptional),
        Some(Layout::SymbolHeightOffset),
        Some(Layout::SymbolHeightAnchor),
    ],
    // hillshade
    &[
        Some(Layout::Visibility),
    ],
    // color-relief
    &[
        Some(Layout::Visibility),
    ],
    // heatmap
    &[
        Some(Layout::Visibility),
        Some(Layout::HeatmapGeometryMode),
    ],
    // fill-extrusion
    &[
        Some(Layout::Visibility),
        Some(Layout::FillExtrusionRoundedCornerDistance),
        Some(Layout::FillExtrusionRoofShape),
        Some(Layout::FillExtrusionRoofDirection),
    ],
];

impl Key for Layout {
    fn name(self) -> &'static str {
        LAYOUT_NAMES[self as usize]
    }

    fn from_name(name: &str) -> Option<Layout> {
        match name.len() {
            8 => match name {
                "line-cap" => Some(Layout::LineCap),
                _ => None,
            },
            9 => match name {
                "line-join" => Some(Layout::LineJoin),
                "icon-size" => Some(Layout::IconSize),
                "text-font" => Some(Layout::TextFont),
                "text-size" => Some(Layout::TextSize),
                _ => None,
            },
            10 => match name {
                "visibility" => Some(Layout::Visibility),
                "icon-image" => Some(Layout::IconImage),
                "text-field" => Some(Layout::TextField),
                _ => None,
            },
            11 => match name {
                "icon-rotate" => Some(Layout::IconRotate),
                "icon-offset" => Some(Layout::IconOffset),
                "icon-anchor" => Some(Layout::IconAnchor),
                "text-anchor" => Some(Layout::TextAnchor),
                "text-rotate" => Some(Layout::TextRotate),
                "text-offset" => Some(Layout::TextOffset),
                _ => None,
            },
            12 => match name {
                "icon-overlap" => Some(Layout::IconOverlap),
                "icon-padding" => Some(Layout::IconPadding),
                "text-justify" => Some(Layout::TextJustify),
                "text-padding" => Some(Layout::TextPadding),
                "text-overlap" => Some(Layout::TextOverlap),
                _ => None,
            },
            13 => match name {
                "fill-sort-key" => Some(Layout::FillSortKey),
                "line-sort-key" => Some(Layout::LineSortKey),
                "icon-optional" => Some(Layout::IconOptional),
                "icon-text-fit" => Some(Layout::IconTextFit),
                "text-optional" => Some(Layout::TextOptional),
                _ => None,
            },
            14 => match name {
                "symbol-spacing" => Some(Layout::SymbolSpacing),
                "symbol-z-order" => Some(Layout::SymbolZOrder),
                "text-max-width" => Some(Layout::TextMaxWidth),
                "text-max-angle" => Some(Layout::TextMaxAngle),
                "text-transform" => Some(Layout::TextTransform),
                _ => None,
            },
            15 => match name {
                "circle-sort-key" => Some(Layout::CircleSortKey),
                "symbol-sort-key" => Some(Layout::SymbolSortKey),
                _ => None,
            },
            16 => match name {
                "line-miter-limit" => Some(Layout::LineMiterLimit),
                "line-round-limit" => Some(Layout::LineRoundLimit),
                "symbol-placement" => Some(Layout::SymbolPlacement),
                "text-line-height" => Some(Layout::TextLineHeight),
                _ => None,
            },
            17 => match name {
                "icon-keep-upright" => Some(Layout::IconKeepUpright),
                "text-writing-mode" => Some(Layout::TextWritingMode),
                "text-keep-upright" => Some(Layout::TextKeepUpright),
                _ => None,
            },
            18 => match name {
                "symbol-avoid-edges" => Some(Layout::SymbolAvoidEdges),
                "icon-allow-overlap" => Some(Layout::IconAllowOverlap),
                "text-radial-offset" => Some(Layout::TextRadialOffset),
                "text-allow-overlap" => Some(Layout::TextAllowOverlap),
                _ => None,
            },
            19 => match name {
                "text-letter-spacing" => Some(Layout::TextLetterSpacing),
                _ => None,
            },
            20 => match name {
                "icon-pitch-alignment" => Some(Layout::IconPitchAlignment),
                "text-pitch-alignment" => Some(Layout::TextPitchAlignment),
                "text-variable-anchor" => Some(Layout::TextVariableAnchor),
                "symbol-height-offset" => Some(Layout::SymbolHeightOffset),
                "symbol-height-anchor" => Some(Layout::SymbolHeightAnchor),
                _ => None,
            },
            21 => match name {
                "icon-ignore-placement" => Some(Layout::IconIgnorePlacement),
                "icon-text-fit-padding" => Some(Layout::IconTextFitPadding),
                "text-ignore-placement" => Some(Layout::TextIgnorePlacement),
                "heatmap-geometry-mode" => Some(Layout::HeatmapGeometryMode),
                _ => None,
            },
            23 => match name {
                "icon-rotation-alignment" => Some(Layout::IconRotationAlignment),
                "text-rotation-alignment" => Some(Layout::TextRotationAlignment),
                _ => None,
            },
            25 => match name {
                "fill-extrusion-roof-shape" => Some(Layout::FillExtrusionRoofShape),
                _ => None,
            },
            27 => match name {
                "text-variable-anchor-offset" => Some(Layout::TextVariableAnchorOffset),
                _ => None,
            },
            29 => match name {
                "fill-extrusion-roof-direction" => Some(Layout::FillExtrusionRoofDirection),
                _ => None,
            },
            38 => match name {
                "fill-extrusion-rounded-corner-distance" => Some(Layout::FillExtrusionRoundedCornerDistance),
                _ => None,
            },
            _ => None,
        }
    }
}

impl crate::style::properties::Storage for Layout {
    fn slot(self) -> usize {
        match self {
            Layout::Visibility => 0,
            Layout::FillSortKey => 1,
            Layout::LineCap => 1,
            Layout::LineJoin => 2,
            Layout::LineMiterLimit => 3,
            Layout::LineRoundLimit => 4,
            Layout::LineSortKey => 5,
            Layout::CircleSortKey => 1,
            Layout::SymbolPlacement => 1,
            Layout::SymbolSpacing => 2,
            Layout::SymbolAvoidEdges => 3,
            Layout::SymbolSortKey => 4,
            Layout::SymbolZOrder => 5,
            Layout::IconAllowOverlap => 6,
            Layout::IconOverlap => 7,
            Layout::IconIgnorePlacement => 8,
            Layout::IconOptional => 9,
            Layout::IconRotationAlignment => 10,
            Layout::IconSize => 11,
            Layout::IconTextFit => 12,
            Layout::IconTextFitPadding => 13,
            Layout::IconImage => 14,
            Layout::IconRotate => 15,
            Layout::IconPadding => 16,
            Layout::IconKeepUpright => 17,
            Layout::IconOffset => 18,
            Layout::IconAnchor => 19,
            Layout::IconPitchAlignment => 20,
            Layout::TextPitchAlignment => 21,
            Layout::TextRotationAlignment => 22,
            Layout::TextField => 23,
            Layout::TextFont => 24,
            Layout::TextSize => 25,
            Layout::TextMaxWidth => 26,
            Layout::TextLineHeight => 27,
            Layout::TextLetterSpacing => 28,
            Layout::TextJustify => 29,
            Layout::TextRadialOffset => 30,
            Layout::TextVariableAnchor => 31,
            Layout::TextVariableAnchorOffset => 32,
            Layout::TextAnchor => 33,
            Layout::TextMaxAngle => 34,
            Layout::TextWritingMode => 35,
            Layout::TextRotate => 36,
            Layout::TextPadding => 37,
            Layout::TextKeepUpright => 38,
            Layout::TextTransform => 39,
            Layout::TextOffset => 40,
            Layout::TextAllowOverlap => 41,
            Layout::TextOverlap => 42,
            Layout::TextIgnorePlacement => 43,
            Layout::TextOptional => 44,
            Layout::SymbolHeightOffset => 45,
            Layout::SymbolHeightAnchor => 46,
            Layout::HeatmapGeometryMode => 1,
            Layout::FillExtrusionRoundedCornerDistance => 1,
            Layout::FillExtrusionRoofShape => 2,
            Layout::FillExtrusionRoofDirection => 3,
        }
    }

    fn supports_tokens(self) -> bool {
        matches!(self, Layout::IconImage | Layout::TextField)
    }

    fn types(self) -> u16 {
        match self {
            Layout::Visibility => 0b1111111111,
            Layout::FillSortKey => 0b0000000010,
            Layout::LineCap => 0b0000000100,
            Layout::LineJoin => 0b0000000100,
            Layout::LineMiterLimit => 0b0000000100,
            Layout::LineRoundLimit => 0b0000000100,
            Layout::LineSortKey => 0b0000000100,
            Layout::CircleSortKey => 0b0000001000,
            Layout::SymbolPlacement => 0b0000100000,
            Layout::SymbolSpacing => 0b0000100000,
            Layout::SymbolAvoidEdges => 0b0000100000,
            Layout::SymbolSortKey => 0b0000100000,
            Layout::SymbolZOrder => 0b0000100000,
            Layout::IconAllowOverlap => 0b0000100000,
            Layout::IconOverlap => 0b0000100000,
            Layout::IconIgnorePlacement => 0b0000100000,
            Layout::IconOptional => 0b0000100000,
            Layout::IconRotationAlignment => 0b0000100000,
            Layout::IconSize => 0b0000100000,
            Layout::IconTextFit => 0b0000100000,
            Layout::IconTextFitPadding => 0b0000100000,
            Layout::IconImage => 0b0000100000,
            Layout::IconRotate => 0b0000100000,
            Layout::IconPadding => 0b0000100000,
            Layout::IconKeepUpright => 0b0000100000,
            Layout::IconOffset => 0b0000100000,
            Layout::IconAnchor => 0b0000100000,
            Layout::IconPitchAlignment => 0b0000100000,
            Layout::TextPitchAlignment => 0b0000100000,
            Layout::TextRotationAlignment => 0b0000100000,
            Layout::TextField => 0b0000100000,
            Layout::TextFont => 0b0000100000,
            Layout::TextSize => 0b0000100000,
            Layout::TextMaxWidth => 0b0000100000,
            Layout::TextLineHeight => 0b0000100000,
            Layout::TextLetterSpacing => 0b0000100000,
            Layout::TextJustify => 0b0000100000,
            Layout::TextRadialOffset => 0b0000100000,
            Layout::TextVariableAnchor => 0b0000100000,
            Layout::TextVariableAnchorOffset => 0b0000100000,
            Layout::TextAnchor => 0b0000100000,
            Layout::TextMaxAngle => 0b0000100000,
            Layout::TextWritingMode => 0b0000100000,
            Layout::TextRotate => 0b0000100000,
            Layout::TextPadding => 0b0000100000,
            Layout::TextKeepUpright => 0b0000100000,
            Layout::TextTransform => 0b0000100000,
            Layout::TextOffset => 0b0000100000,
            Layout::TextAllowOverlap => 0b0000100000,
            Layout::TextOverlap => 0b0000100000,
            Layout::TextIgnorePlacement => 0b0000100000,
            Layout::TextOptional => 0b0000100000,
            Layout::SymbolHeightOffset => 0b0000100000,
            Layout::SymbolHeightAnchor => 0b0000100000,
            Layout::HeatmapGeometryMode => 0b0100000000,
            Layout::FillExtrusionRoundedCornerDistance => 0b1000000000,
            Layout::FillExtrusionRoofShape => 0b1000000000,
            Layout::FillExtrusionRoofDirection => 0b1000000000,
        }
    }

    fn slots(ty: usize) -> &'static [Option<Layout>] {
        LAYOUT_SLOTS[ty]
    }
}

#[rustfmt::skip]
impl crate::style::Builtin for Layout {
    const KIND: &'static str = "layout";
    const IDS: &'static [&'static [u8]] = &[
        &[0], // background
        &[0, 1], // fill
        &[0, 2, 3, 4, 5, 1], // line
        &[0, 1], // circle
        &[0], // raster
        &[0, 6, 7, 8, 1, 9, 8, 10, 8, 8, 11, 12, 13, 14, 15, 16, 17, 8, 18, 19, 20, 20, 21, 22, 23, 24, 25, 26, 16, 27, 16, 28, 29, 19, 30, 31, 16, 32, 33, 34, 18, 8, 10, 8, 8, 16, 35], // symbol
        &[0], // hillshade
        &[0], // color-relief
        &[0, 36], // heatmap
        &[0, 37, 38, 1], // fill-extrusion
    ];
}

/// Typed identifier for a bundled paint property.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Paint {
    /// `resampling`
    Resampling,
    /// `background-color`
    BackgroundColor,
    /// `background-pattern`
    BackgroundPattern,
    /// `background-opacity`
    BackgroundOpacity,
    /// `fill-antialias`
    FillAntialias,
    /// `fill-opacity`
    FillOpacity,
    /// `fill-layer-opacity`
    FillLayerOpacity,
    /// `fill-layer-blend`
    FillLayerBlend,
    /// `fill-color`
    FillColor,
    /// `fill-outline-color`
    FillOutlineColor,
    /// `fill-translate`
    FillTranslate,
    /// `fill-translate-anchor`
    FillTranslateAnchor,
    /// `fill-pattern`
    FillPattern,
    /// `fill-rounded-corner-distance`
    FillRoundedCornerDistance,
    /// `line-opacity`
    LineOpacity,
    /// `line-layer-opacity`
    LineLayerOpacity,
    /// `line-layer-blend`
    LineLayerBlend,
    /// `line-color`
    LineColor,
    /// `line-translate`
    LineTranslate,
    /// `line-translate-anchor`
    LineTranslateAnchor,
    /// `line-width`
    LineWidth,
    /// `line-gap-width`
    LineGapWidth,
    /// `line-offset`
    LineOffset,
    /// `line-blur`
    LineBlur,
    /// `line-dasharray`
    LineDasharray,
    /// `line-pattern`
    LinePattern,
    /// `line-gradient`
    LineGradient,
    /// `circle-radius`
    CircleRadius,
    /// `circle-color`
    CircleColor,
    /// `circle-blur`
    CircleBlur,
    /// `circle-opacity`
    CircleOpacity,
    /// `circle-translate`
    CircleTranslate,
    /// `circle-translate-anchor`
    CircleTranslateAnchor,
    /// `circle-pitch-scale`
    CirclePitchScale,
    /// `circle-pitch-alignment`
    CirclePitchAlignment,
    /// `circle-stroke-width`
    CircleStrokeWidth,
    /// `circle-stroke-color`
    CircleStrokeColor,
    /// `circle-stroke-opacity`
    CircleStrokeOpacity,
    /// `raster-opacity`
    RasterOpacity,
    /// `raster-layer-blend`
    RasterLayerBlend,
    /// `raster-hue-rotate`
    RasterHueRotate,
    /// `raster-brightness-min`
    RasterBrightnessMin,
    /// `raster-brightness-max`
    RasterBrightnessMax,
    /// `raster-saturation`
    RasterSaturation,
    /// `raster-contrast`
    RasterContrast,
    /// `raster-resampling`
    RasterResampling,
    /// `raster-fade-duration`
    RasterFadeDuration,
    /// `icon-opacity`
    IconOpacity,
    /// `icon-color`
    IconColor,
    /// `icon-halo-color`
    IconHaloColor,
    /// `icon-halo-width`
    IconHaloWidth,
    /// `icon-halo-blur`
    IconHaloBlur,
    /// `icon-translate`
    IconTranslate,
    /// `icon-translate-anchor`
    IconTranslateAnchor,
    /// `text-opacity`
    TextOpacity,
    /// `text-color`
    TextColor,
    /// `text-halo-color`
    TextHaloColor,
    /// `text-halo-width`
    TextHaloWidth,
    /// `text-halo-blur`
    TextHaloBlur,
    /// `text-translate`
    TextTranslate,
    /// `text-translate-anchor`
    TextTranslateAnchor,
    /// `hillshade-illumination-direction`
    HillshadeIlluminationDirection,
    /// `hillshade-illumination-altitude`
    HillshadeIlluminationAltitude,
    /// `hillshade-illumination-anchor`
    HillshadeIlluminationAnchor,
    /// `hillshade-exaggeration`
    HillshadeExaggeration,
    /// `hillshade-shadow-color`
    HillshadeShadowColor,
    /// `hillshade-highlight-color`
    HillshadeHighlightColor,
    /// `hillshade-accent-color`
    HillshadeAccentColor,
    /// `hillshade-method`
    HillshadeMethod,
    /// `color-relief-opacity`
    ColorReliefOpacity,
    /// `color-relief-color`
    ColorReliefColor,
    /// `heatmap-radius`
    HeatmapRadius,
    /// `heatmap-weight`
    HeatmapWeight,
    /// `heatmap-intensity`
    HeatmapIntensity,
    /// `heatmap-color`
    HeatmapColor,
    /// `heatmap-opacity`
    HeatmapOpacity,
    /// `fill-extrusion-opacity`
    FillExtrusionOpacity,
    /// `fill-extrusion-color`
    FillExtrusionColor,
    /// `fill-extrusion-roof-color`
    FillExtrusionRoofColor,
    /// `fill-extrusion-roof-height`
    FillExtrusionRoofHeight,
    /// `fill-extrusion-translate`
    FillExtrusionTranslate,
    /// `fill-extrusion-translate-anchor`
    FillExtrusionTranslateAnchor,
    /// `fill-extrusion-pattern`
    FillExtrusionPattern,
    /// `fill-extrusion-height`
    FillExtrusionHeight,
    /// `fill-extrusion-base`
    FillExtrusionBase,
    /// `fill-extrusion-vertical-gradient`
    FillExtrusionVerticalGradient,
    /// `fill-extrusion-ambient-occlusion-wall-intensity`
    FillExtrusionAmbientOcclusionWallIntensity,
    /// `fill-extrusion-ambient-occlusion-wall-radius`
    FillExtrusionAmbientOcclusionWallRadius,
    /// `fill-extrusion-ambient-occlusion-ground-intensity`
    FillExtrusionAmbientOcclusionGroundIntensity,
    /// `fill-extrusion-ambient-occlusion-ground-radius`
    FillExtrusionAmbientOcclusionGroundRadius,
}

impl Paint {
    /// Property identifiers indexed by their enum discriminant.
    #[rustfmt::skip]
    pub const ALL: [Paint; 90] = [
        Paint::Resampling,
        Paint::BackgroundColor,
        Paint::BackgroundPattern,
        Paint::BackgroundOpacity,
        Paint::FillAntialias,
        Paint::FillOpacity,
        Paint::FillLayerOpacity,
        Paint::FillLayerBlend,
        Paint::FillColor,
        Paint::FillOutlineColor,
        Paint::FillTranslate,
        Paint::FillTranslateAnchor,
        Paint::FillPattern,
        Paint::FillRoundedCornerDistance,
        Paint::LineOpacity,
        Paint::LineLayerOpacity,
        Paint::LineLayerBlend,
        Paint::LineColor,
        Paint::LineTranslate,
        Paint::LineTranslateAnchor,
        Paint::LineWidth,
        Paint::LineGapWidth,
        Paint::LineOffset,
        Paint::LineBlur,
        Paint::LineDasharray,
        Paint::LinePattern,
        Paint::LineGradient,
        Paint::CircleRadius,
        Paint::CircleColor,
        Paint::CircleBlur,
        Paint::CircleOpacity,
        Paint::CircleTranslate,
        Paint::CircleTranslateAnchor,
        Paint::CirclePitchScale,
        Paint::CirclePitchAlignment,
        Paint::CircleStrokeWidth,
        Paint::CircleStrokeColor,
        Paint::CircleStrokeOpacity,
        Paint::RasterOpacity,
        Paint::RasterLayerBlend,
        Paint::RasterHueRotate,
        Paint::RasterBrightnessMin,
        Paint::RasterBrightnessMax,
        Paint::RasterSaturation,
        Paint::RasterContrast,
        Paint::RasterResampling,
        Paint::RasterFadeDuration,
        Paint::IconOpacity,
        Paint::IconColor,
        Paint::IconHaloColor,
        Paint::IconHaloWidth,
        Paint::IconHaloBlur,
        Paint::IconTranslate,
        Paint::IconTranslateAnchor,
        Paint::TextOpacity,
        Paint::TextColor,
        Paint::TextHaloColor,
        Paint::TextHaloWidth,
        Paint::TextHaloBlur,
        Paint::TextTranslate,
        Paint::TextTranslateAnchor,
        Paint::HillshadeIlluminationDirection,
        Paint::HillshadeIlluminationAltitude,
        Paint::HillshadeIlluminationAnchor,
        Paint::HillshadeExaggeration,
        Paint::HillshadeShadowColor,
        Paint::HillshadeHighlightColor,
        Paint::HillshadeAccentColor,
        Paint::HillshadeMethod,
        Paint::ColorReliefOpacity,
        Paint::ColorReliefColor,
        Paint::HeatmapRadius,
        Paint::HeatmapWeight,
        Paint::HeatmapIntensity,
        Paint::HeatmapColor,
        Paint::HeatmapOpacity,
        Paint::FillExtrusionOpacity,
        Paint::FillExtrusionColor,
        Paint::FillExtrusionRoofColor,
        Paint::FillExtrusionRoofHeight,
        Paint::FillExtrusionTranslate,
        Paint::FillExtrusionTranslateAnchor,
        Paint::FillExtrusionPattern,
        Paint::FillExtrusionHeight,
        Paint::FillExtrusionBase,
        Paint::FillExtrusionVerticalGradient,
        Paint::FillExtrusionAmbientOcclusionWallIntensity,
        Paint::FillExtrusionAmbientOcclusionWallRadius,
        Paint::FillExtrusionAmbientOcclusionGroundIntensity,
        Paint::FillExtrusionAmbientOcclusionGroundRadius,
    ];
}

/// JSON names indexed by discriminant.
const PAINT_NAMES: [&str; 90] = [
    "resampling",
    "background-color",
    "background-pattern",
    "background-opacity",
    "fill-antialias",
    "fill-opacity",
    "fill-layer-opacity",
    "fill-layer-blend",
    "fill-color",
    "fill-outline-color",
    "fill-translate",
    "fill-translate-anchor",
    "fill-pattern",
    "fill-rounded-corner-distance",
    "line-opacity",
    "line-layer-opacity",
    "line-layer-blend",
    "line-color",
    "line-translate",
    "line-translate-anchor",
    "line-width",
    "line-gap-width",
    "line-offset",
    "line-blur",
    "line-dasharray",
    "line-pattern",
    "line-gradient",
    "circle-radius",
    "circle-color",
    "circle-blur",
    "circle-opacity",
    "circle-translate",
    "circle-translate-anchor",
    "circle-pitch-scale",
    "circle-pitch-alignment",
    "circle-stroke-width",
    "circle-stroke-color",
    "circle-stroke-opacity",
    "raster-opacity",
    "raster-layer-blend",
    "raster-hue-rotate",
    "raster-brightness-min",
    "raster-brightness-max",
    "raster-saturation",
    "raster-contrast",
    "raster-resampling",
    "raster-fade-duration",
    "icon-opacity",
    "icon-color",
    "icon-halo-color",
    "icon-halo-width",
    "icon-halo-blur",
    "icon-translate",
    "icon-translate-anchor",
    "text-opacity",
    "text-color",
    "text-halo-color",
    "text-halo-width",
    "text-halo-blur",
    "text-translate",
    "text-translate-anchor",
    "hillshade-illumination-direction",
    "hillshade-illumination-altitude",
    "hillshade-illumination-anchor",
    "hillshade-exaggeration",
    "hillshade-shadow-color",
    "hillshade-highlight-color",
    "hillshade-accent-color",
    "hillshade-method",
    "color-relief-opacity",
    "color-relief-color",
    "heatmap-radius",
    "heatmap-weight",
    "heatmap-intensity",
    "heatmap-color",
    "heatmap-opacity",
    "fill-extrusion-opacity",
    "fill-extrusion-color",
    "fill-extrusion-roof-color",
    "fill-extrusion-roof-height",
    "fill-extrusion-translate",
    "fill-extrusion-translate-anchor",
    "fill-extrusion-pattern",
    "fill-extrusion-height",
    "fill-extrusion-base",
    "fill-extrusion-vertical-gradient",
    "fill-extrusion-ambient-occlusion-wall-intensity",
    "fill-extrusion-ambient-occlusion-wall-radius",
    "fill-extrusion-ambient-occlusion-ground-intensity",
    "fill-extrusion-ambient-occlusion-ground-radius",
];

/// Map each layer kind's paint slots back to property identifiers.
#[rustfmt::skip]
const PAINT_SLOTS: [&[Option<Paint>]; 10] = [
    // background
    &[
        None,
        Some(Paint::BackgroundColor),
        Some(Paint::BackgroundPattern),
        Some(Paint::BackgroundOpacity),
    ],
    // fill
    &[
        None,
        Some(Paint::FillAntialias),
        Some(Paint::FillOpacity),
        Some(Paint::FillLayerOpacity),
        Some(Paint::FillLayerBlend),
        Some(Paint::FillColor),
        Some(Paint::FillOutlineColor),
        Some(Paint::FillTranslate),
        Some(Paint::FillTranslateAnchor),
        Some(Paint::FillPattern),
        Some(Paint::FillRoundedCornerDistance),
    ],
    // line
    &[
        None,
        Some(Paint::LineOpacity),
        Some(Paint::LineLayerOpacity),
        Some(Paint::LineLayerBlend),
        Some(Paint::LineColor),
        Some(Paint::LineTranslate),
        Some(Paint::LineTranslateAnchor),
        Some(Paint::LineWidth),
        Some(Paint::LineGapWidth),
        Some(Paint::LineOffset),
        Some(Paint::LineBlur),
        Some(Paint::LineDasharray),
        Some(Paint::LinePattern),
        Some(Paint::LineGradient),
    ],
    // circle
    &[
        None,
        Some(Paint::CircleRadius),
        Some(Paint::CircleColor),
        Some(Paint::CircleBlur),
        Some(Paint::CircleOpacity),
        Some(Paint::CircleTranslate),
        Some(Paint::CircleTranslateAnchor),
        Some(Paint::CirclePitchScale),
        Some(Paint::CirclePitchAlignment),
        Some(Paint::CircleStrokeWidth),
        Some(Paint::CircleStrokeColor),
        Some(Paint::CircleStrokeOpacity),
    ],
    // raster
    &[
        Some(Paint::Resampling),
        Some(Paint::RasterOpacity),
        Some(Paint::RasterLayerBlend),
        Some(Paint::RasterHueRotate),
        Some(Paint::RasterBrightnessMin),
        Some(Paint::RasterBrightnessMax),
        Some(Paint::RasterSaturation),
        Some(Paint::RasterContrast),
        Some(Paint::RasterResampling),
        Some(Paint::RasterFadeDuration),
    ],
    // symbol
    &[
        None,
        Some(Paint::IconOpacity),
        Some(Paint::IconColor),
        Some(Paint::IconHaloColor),
        Some(Paint::IconHaloWidth),
        Some(Paint::IconHaloBlur),
        Some(Paint::IconTranslate),
        Some(Paint::IconTranslateAnchor),
        Some(Paint::TextOpacity),
        Some(Paint::TextColor),
        Some(Paint::TextHaloColor),
        Some(Paint::TextHaloWidth),
        Some(Paint::TextHaloBlur),
        Some(Paint::TextTranslate),
        Some(Paint::TextTranslateAnchor),
    ],
    // hillshade
    &[
        Some(Paint::Resampling),
        Some(Paint::HillshadeIlluminationDirection),
        Some(Paint::HillshadeIlluminationAltitude),
        Some(Paint::HillshadeIlluminationAnchor),
        Some(Paint::HillshadeExaggeration),
        Some(Paint::HillshadeShadowColor),
        Some(Paint::HillshadeHighlightColor),
        Some(Paint::HillshadeAccentColor),
        Some(Paint::HillshadeMethod),
    ],
    // color-relief
    &[
        Some(Paint::Resampling),
        Some(Paint::ColorReliefOpacity),
        Some(Paint::ColorReliefColor),
    ],
    // heatmap
    &[
        None,
        Some(Paint::HeatmapRadius),
        Some(Paint::HeatmapWeight),
        Some(Paint::HeatmapIntensity),
        Some(Paint::HeatmapColor),
        Some(Paint::HeatmapOpacity),
    ],
    // fill-extrusion
    &[
        None,
        Some(Paint::FillExtrusionOpacity),
        Some(Paint::FillExtrusionColor),
        Some(Paint::FillExtrusionRoofColor),
        Some(Paint::FillExtrusionRoofHeight),
        Some(Paint::FillExtrusionTranslate),
        Some(Paint::FillExtrusionTranslateAnchor),
        Some(Paint::FillExtrusionPattern),
        Some(Paint::FillExtrusionHeight),
        Some(Paint::FillExtrusionBase),
        Some(Paint::FillExtrusionVerticalGradient),
        Some(Paint::FillExtrusionAmbientOcclusionWallIntensity),
        Some(Paint::FillExtrusionAmbientOcclusionWallRadius),
        Some(Paint::FillExtrusionAmbientOcclusionGroundIntensity),
        Some(Paint::FillExtrusionAmbientOcclusionGroundRadius),
    ],
];

impl Key for Paint {
    fn name(self) -> &'static str {
        PAINT_NAMES[self as usize]
    }

    fn from_name(name: &str) -> Option<Paint> {
        match name.len() {
            9 => match name {
                "line-blur" => Some(Paint::LineBlur),
                _ => None,
            },
            10 => match name {
                "resampling" => Some(Paint::Resampling),
                "fill-color" => Some(Paint::FillColor),
                "line-color" => Some(Paint::LineColor),
                "line-width" => Some(Paint::LineWidth),
                "icon-color" => Some(Paint::IconColor),
                "text-color" => Some(Paint::TextColor),
                _ => None,
            },
            11 => match name {
                "line-offset" => Some(Paint::LineOffset),
                "circle-blur" => Some(Paint::CircleBlur),
                _ => None,
            },
            12 => match name {
                "fill-opacity" => Some(Paint::FillOpacity),
                "fill-pattern" => Some(Paint::FillPattern),
                "line-opacity" => Some(Paint::LineOpacity),
                "line-pattern" => Some(Paint::LinePattern),
                "circle-color" => Some(Paint::CircleColor),
                "icon-opacity" => Some(Paint::IconOpacity),
                "text-opacity" => Some(Paint::TextOpacity),
                _ => None,
            },
            13 => match name {
                "line-gradient" => Some(Paint::LineGradient),
                "circle-radius" => Some(Paint::CircleRadius),
                "heatmap-color" => Some(Paint::HeatmapColor),
                _ => None,
            },
            14 => match name {
                "fill-antialias" => Some(Paint::FillAntialias),
                "fill-translate" => Some(Paint::FillTranslate),
                "line-translate" => Some(Paint::LineTranslate),
                "line-gap-width" => Some(Paint::LineGapWidth),
                "line-dasharray" => Some(Paint::LineDasharray),
                "circle-opacity" => Some(Paint::CircleOpacity),
                "raster-opacity" => Some(Paint::RasterOpacity),
                "icon-halo-blur" => Some(Paint::IconHaloBlur),
                "icon-translate" => Some(Paint::IconTranslate),
                "text-halo-blur" => Some(Paint::TextHaloBlur),
                "text-translate" => Some(Paint::TextTranslate),
                "heatmap-radius" => Some(Paint::HeatmapRadius),
                "heatmap-weight" => Some(Paint::HeatmapWeight),
                _ => None,
            },
            15 => match name {
                "raster-contrast" => Some(Paint::RasterContrast),
                "icon-halo-color" => Some(Paint::IconHaloColor),
                "icon-halo-width" => Some(Paint::IconHaloWidth),
                "text-halo-color" => Some(Paint::TextHaloColor),
                "text-halo-width" => Some(Paint::TextHaloWidth),
                "heatmap-opacity" => Some(Paint::HeatmapOpacity),
                _ => None,
            },
            16 => match name {
                "background-color" => Some(Paint::BackgroundColor),
                "fill-layer-blend" => Some(Paint::FillLayerBlend),
                "line-layer-blend" => Some(Paint::LineLayerBlend),
                "circle-translate" => Some(Paint::CircleTranslate),
                "hillshade-method" => Some(Paint::HillshadeMethod),
                _ => None,
            },
            17 => match name {
                "raster-hue-rotate" => Some(Paint::RasterHueRotate),
                "raster-saturation" => Some(Paint::RasterSaturation),
                "raster-resampling" => Some(Paint::RasterResampling),
                "heatmap-intensity" => Some(Paint::HeatmapIntensity),
                _ => None,
            },
            18 => match name {
                "background-pattern" => Some(Paint::BackgroundPattern),
                "background-opacity" => Some(Paint::BackgroundOpacity),
                "fill-layer-opacity" => Some(Paint::FillLayerOpacity),
                "fill-outline-color" => Some(Paint::FillOutlineColor),
                "line-layer-opacity" => Some(Paint::LineLayerOpacity),
                "circle-pitch-scale" => Some(Paint::CirclePitchScale),
                "raster-layer-blend" => Some(Paint::RasterLayerBlend),
                "color-relief-color" => Some(Paint::ColorReliefColor),
                _ => None,
            },
            19 => match name {
                "circle-stroke-width" => Some(Paint::CircleStrokeWidth),
                "circle-stroke-color" => Some(Paint::CircleStrokeColor),
                "fill-extrusion-base" => Some(Paint::FillExtrusionBase),
                _ => None,
            },
            20 => match name {
                "raster-fade-duration" => Some(Paint::RasterFadeDuration),
                "color-relief-opacity" => Some(Paint::ColorReliefOpacity),
                "fill-extrusion-color" => Some(Paint::FillExtrusionColor),
                _ => None,
            },
            21 => match name {
                "fill-translate-anchor" => Some(Paint::FillTranslateAnchor),
                "line-translate-anchor" => Some(Paint::LineTranslateAnchor),
                "circle-stroke-opacity" => Some(Paint::CircleStrokeOpacity),
                "raster-brightness-min" => Some(Paint::RasterBrightnessMin),
                "raster-brightness-max" => Some(Paint::RasterBrightnessMax),
                "icon-translate-anchor" => Some(Paint::IconTranslateAnchor),
                "text-translate-anchor" => Some(Paint::TextTranslateAnchor),
                "fill-extrusion-height" => Some(Paint::FillExtrusionHeight),
                _ => None,
            },
            22 => match name {
                "circle-pitch-alignment" => Some(Paint::CirclePitchAlignment),
                "hillshade-exaggeration" => Some(Paint::HillshadeExaggeration),
                "hillshade-shadow-color" => Some(Paint::HillshadeShadowColor),
                "hillshade-accent-color" => Some(Paint::HillshadeAccentColor),
                "fill-extrusion-opacity" => Some(Paint::FillExtrusionOpacity),
                "fill-extrusion-pattern" => Some(Paint::FillExtrusionPattern),
                _ => None,
            },
            23 => match name {
                "circle-translate-anchor" => Some(Paint::CircleTranslateAnchor),
                _ => None,
            },
            24 => match name {
                "fill-extrusion-translate" => Some(Paint::FillExtrusionTranslate),
                _ => None,
            },
            25 => match name {
                "hillshade-highlight-color" => Some(Paint::HillshadeHighlightColor),
                "fill-extrusion-roof-color" => Some(Paint::FillExtrusionRoofColor),
                _ => None,
            },
            26 => match name {
                "fill-extrusion-roof-height" => Some(Paint::FillExtrusionRoofHeight),
                _ => None,
            },
            28 => match name {
                "fill-rounded-corner-distance" => Some(Paint::FillRoundedCornerDistance),
                _ => None,
            },
            29 => match name {
                "hillshade-illumination-anchor" => Some(Paint::HillshadeIlluminationAnchor),
                _ => None,
            },
            31 => match name {
                "hillshade-illumination-altitude" => Some(Paint::HillshadeIlluminationAltitude),
                "fill-extrusion-translate-anchor" => Some(Paint::FillExtrusionTranslateAnchor),
                _ => None,
            },
            32 => match name {
                "hillshade-illumination-direction" => Some(Paint::HillshadeIlluminationDirection),
                "fill-extrusion-vertical-gradient" => Some(Paint::FillExtrusionVerticalGradient),
                _ => None,
            },
            44 => match name {
                "fill-extrusion-ambient-occlusion-wall-radius" => Some(Paint::FillExtrusionAmbientOcclusionWallRadius),
                _ => None,
            },
            46 => match name {
                "fill-extrusion-ambient-occlusion-ground-radius" => {
                    Some(Paint::FillExtrusionAmbientOcclusionGroundRadius)
                }
                _ => None,
            },
            47 => match name {
                "fill-extrusion-ambient-occlusion-wall-intensity" => {
                    Some(Paint::FillExtrusionAmbientOcclusionWallIntensity)
                }
                _ => None,
            },
            49 => match name {
                "fill-extrusion-ambient-occlusion-ground-intensity" => {
                    Some(Paint::FillExtrusionAmbientOcclusionGroundIntensity)
                }
                _ => None,
            },
            _ => None,
        }
    }
}

impl crate::style::properties::Storage for Paint {
    fn slot(self) -> usize {
        match self {
            Paint::Resampling => 0,
            Paint::BackgroundColor => 1,
            Paint::BackgroundPattern => 2,
            Paint::BackgroundOpacity => 3,
            Paint::FillAntialias => 1,
            Paint::FillOpacity => 2,
            Paint::FillLayerOpacity => 3,
            Paint::FillLayerBlend => 4,
            Paint::FillColor => 5,
            Paint::FillOutlineColor => 6,
            Paint::FillTranslate => 7,
            Paint::FillTranslateAnchor => 8,
            Paint::FillPattern => 9,
            Paint::FillRoundedCornerDistance => 10,
            Paint::LineOpacity => 1,
            Paint::LineLayerOpacity => 2,
            Paint::LineLayerBlend => 3,
            Paint::LineColor => 4,
            Paint::LineTranslate => 5,
            Paint::LineTranslateAnchor => 6,
            Paint::LineWidth => 7,
            Paint::LineGapWidth => 8,
            Paint::LineOffset => 9,
            Paint::LineBlur => 10,
            Paint::LineDasharray => 11,
            Paint::LinePattern => 12,
            Paint::LineGradient => 13,
            Paint::CircleRadius => 1,
            Paint::CircleColor => 2,
            Paint::CircleBlur => 3,
            Paint::CircleOpacity => 4,
            Paint::CircleTranslate => 5,
            Paint::CircleTranslateAnchor => 6,
            Paint::CirclePitchScale => 7,
            Paint::CirclePitchAlignment => 8,
            Paint::CircleStrokeWidth => 9,
            Paint::CircleStrokeColor => 10,
            Paint::CircleStrokeOpacity => 11,
            Paint::RasterOpacity => 1,
            Paint::RasterLayerBlend => 2,
            Paint::RasterHueRotate => 3,
            Paint::RasterBrightnessMin => 4,
            Paint::RasterBrightnessMax => 5,
            Paint::RasterSaturation => 6,
            Paint::RasterContrast => 7,
            Paint::RasterResampling => 8,
            Paint::RasterFadeDuration => 9,
            Paint::IconOpacity => 1,
            Paint::IconColor => 2,
            Paint::IconHaloColor => 3,
            Paint::IconHaloWidth => 4,
            Paint::IconHaloBlur => 5,
            Paint::IconTranslate => 6,
            Paint::IconTranslateAnchor => 7,
            Paint::TextOpacity => 8,
            Paint::TextColor => 9,
            Paint::TextHaloColor => 10,
            Paint::TextHaloWidth => 11,
            Paint::TextHaloBlur => 12,
            Paint::TextTranslate => 13,
            Paint::TextTranslateAnchor => 14,
            Paint::HillshadeIlluminationDirection => 1,
            Paint::HillshadeIlluminationAltitude => 2,
            Paint::HillshadeIlluminationAnchor => 3,
            Paint::HillshadeExaggeration => 4,
            Paint::HillshadeShadowColor => 5,
            Paint::HillshadeHighlightColor => 6,
            Paint::HillshadeAccentColor => 7,
            Paint::HillshadeMethod => 8,
            Paint::ColorReliefOpacity => 1,
            Paint::ColorReliefColor => 2,
            Paint::HeatmapRadius => 1,
            Paint::HeatmapWeight => 2,
            Paint::HeatmapIntensity => 3,
            Paint::HeatmapColor => 4,
            Paint::HeatmapOpacity => 5,
            Paint::FillExtrusionOpacity => 1,
            Paint::FillExtrusionColor => 2,
            Paint::FillExtrusionRoofColor => 3,
            Paint::FillExtrusionRoofHeight => 4,
            Paint::FillExtrusionTranslate => 5,
            Paint::FillExtrusionTranslateAnchor => 6,
            Paint::FillExtrusionPattern => 7,
            Paint::FillExtrusionHeight => 8,
            Paint::FillExtrusionBase => 9,
            Paint::FillExtrusionVerticalGradient => 10,
            Paint::FillExtrusionAmbientOcclusionWallIntensity => 11,
            Paint::FillExtrusionAmbientOcclusionWallRadius => 12,
            Paint::FillExtrusionAmbientOcclusionGroundIntensity => 13,
            Paint::FillExtrusionAmbientOcclusionGroundRadius => 14,
        }
    }

    fn supports_tokens(self) -> bool {
        false
    }

    fn types(self) -> u16 {
        match self {
            Paint::Resampling => 0b0011010000,
            Paint::BackgroundColor => 0b0000000001,
            Paint::BackgroundPattern => 0b0000000001,
            Paint::BackgroundOpacity => 0b0000000001,
            Paint::FillAntialias => 0b0000000010,
            Paint::FillOpacity => 0b0000000010,
            Paint::FillLayerOpacity => 0b0000000010,
            Paint::FillLayerBlend => 0b0000000010,
            Paint::FillColor => 0b0000000010,
            Paint::FillOutlineColor => 0b0000000010,
            Paint::FillTranslate => 0b0000000010,
            Paint::FillTranslateAnchor => 0b0000000010,
            Paint::FillPattern => 0b0000000010,
            Paint::FillRoundedCornerDistance => 0b0000000010,
            Paint::LineOpacity => 0b0000000100,
            Paint::LineLayerOpacity => 0b0000000100,
            Paint::LineLayerBlend => 0b0000000100,
            Paint::LineColor => 0b0000000100,
            Paint::LineTranslate => 0b0000000100,
            Paint::LineTranslateAnchor => 0b0000000100,
            Paint::LineWidth => 0b0000000100,
            Paint::LineGapWidth => 0b0000000100,
            Paint::LineOffset => 0b0000000100,
            Paint::LineBlur => 0b0000000100,
            Paint::LineDasharray => 0b0000000100,
            Paint::LinePattern => 0b0000000100,
            Paint::LineGradient => 0b0000000100,
            Paint::CircleRadius => 0b0000001000,
            Paint::CircleColor => 0b0000001000,
            Paint::CircleBlur => 0b0000001000,
            Paint::CircleOpacity => 0b0000001000,
            Paint::CircleTranslate => 0b0000001000,
            Paint::CircleTranslateAnchor => 0b0000001000,
            Paint::CirclePitchScale => 0b0000001000,
            Paint::CirclePitchAlignment => 0b0000001000,
            Paint::CircleStrokeWidth => 0b0000001000,
            Paint::CircleStrokeColor => 0b0000001000,
            Paint::CircleStrokeOpacity => 0b0000001000,
            Paint::RasterOpacity => 0b0000010000,
            Paint::RasterLayerBlend => 0b0000010000,
            Paint::RasterHueRotate => 0b0000010000,
            Paint::RasterBrightnessMin => 0b0000010000,
            Paint::RasterBrightnessMax => 0b0000010000,
            Paint::RasterSaturation => 0b0000010000,
            Paint::RasterContrast => 0b0000010000,
            Paint::RasterResampling => 0b0000010000,
            Paint::RasterFadeDuration => 0b0000010000,
            Paint::IconOpacity => 0b0000100000,
            Paint::IconColor => 0b0000100000,
            Paint::IconHaloColor => 0b0000100000,
            Paint::IconHaloWidth => 0b0000100000,
            Paint::IconHaloBlur => 0b0000100000,
            Paint::IconTranslate => 0b0000100000,
            Paint::IconTranslateAnchor => 0b0000100000,
            Paint::TextOpacity => 0b0000100000,
            Paint::TextColor => 0b0000100000,
            Paint::TextHaloColor => 0b0000100000,
            Paint::TextHaloWidth => 0b0000100000,
            Paint::TextHaloBlur => 0b0000100000,
            Paint::TextTranslate => 0b0000100000,
            Paint::TextTranslateAnchor => 0b0000100000,
            Paint::HillshadeIlluminationDirection => 0b0001000000,
            Paint::HillshadeIlluminationAltitude => 0b0001000000,
            Paint::HillshadeIlluminationAnchor => 0b0001000000,
            Paint::HillshadeExaggeration => 0b0001000000,
            Paint::HillshadeShadowColor => 0b0001000000,
            Paint::HillshadeHighlightColor => 0b0001000000,
            Paint::HillshadeAccentColor => 0b0001000000,
            Paint::HillshadeMethod => 0b0001000000,
            Paint::ColorReliefOpacity => 0b0010000000,
            Paint::ColorReliefColor => 0b0010000000,
            Paint::HeatmapRadius => 0b0100000000,
            Paint::HeatmapWeight => 0b0100000000,
            Paint::HeatmapIntensity => 0b0100000000,
            Paint::HeatmapColor => 0b0100000000,
            Paint::HeatmapOpacity => 0b0100000000,
            Paint::FillExtrusionOpacity => 0b1000000000,
            Paint::FillExtrusionColor => 0b1000000000,
            Paint::FillExtrusionRoofColor => 0b1000000000,
            Paint::FillExtrusionRoofHeight => 0b1000000000,
            Paint::FillExtrusionTranslate => 0b1000000000,
            Paint::FillExtrusionTranslateAnchor => 0b1000000000,
            Paint::FillExtrusionPattern => 0b1000000000,
            Paint::FillExtrusionHeight => 0b1000000000,
            Paint::FillExtrusionBase => 0b1000000000,
            Paint::FillExtrusionVerticalGradient => 0b1000000000,
            Paint::FillExtrusionAmbientOcclusionWallIntensity => 0b1000000000,
            Paint::FillExtrusionAmbientOcclusionWallRadius => 0b1000000000,
            Paint::FillExtrusionAmbientOcclusionGroundIntensity => 0b1000000000,
            Paint::FillExtrusionAmbientOcclusionGroundRadius => 0b1000000000,
        }
    }

    fn slots(ty: usize) -> &'static [Option<Paint>] {
        PAINT_SLOTS[ty]
    }
}

#[rustfmt::skip]
impl crate::style::Builtin for Paint {
    const KIND: &'static str = "paint";
    const IDS: &'static [&'static [u8]] = &[
        &[u8::MAX, 39, 40, 41], // background
        &[u8::MAX, 33, 12, 41, 42, 43, 44, 45, 46, 15, 47], // fill
        &[u8::MAX, 12, 41, 42, 43, 45, 46, 12, 16, 16, 16, 48, 15, 49], // line
        &[u8::MAX, 50, 43, 16, 12, 45, 46, 46, 51, 16, 43, 12], // circle
        &[52, 41, 42, 47, 47, 41, 47, 47, 52, 53], // raster
        &[u8::MAX, 12, 43, 54, 16, 16, 45, 46, 12, 43, 54, 16, 16, 45, 46], // symbol
        &[52, 55, 56, 51, 57, 58, 59, 39, 60], // hillshade
        &[52, 41, 49], // color-relief
        &[u8::MAX, 61, 12, 41, 62, 41], // heatmap
        &[u8::MAX, 12, 43, 44, 63, 45, 46, 15, 16, 16, 33, 47, 64, 47, 64], // fill-extrusion
    ];
}

/// Typed identifier for a bundled light property.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Light {
    /// `anchor`
    Anchor,
    /// `position`
    Position,
    /// `color`
    Color,
    /// `intensity`
    Intensity,
    /// `shadow-intensity`
    ShadowIntensity,
    /// `ambient-color`
    AmbientColor,
    /// `ambient-intensity`
    AmbientIntensity,
}

impl Light {
    /// Property identifiers indexed by their enum discriminant.
    #[rustfmt::skip]
    pub const ALL: [Light; 7] = [
        Light::Anchor,
        Light::Position,
        Light::Color,
        Light::Intensity,
        Light::ShadowIntensity,
        Light::AmbientColor,
        Light::AmbientIntensity,
    ];
}

impl crate::style::root::Section for Light {
    const NAME: &'static str = "light";
    const FIELDS: &'static [crate::style::root::Field] = LIGHT;
    fn slot(self) -> usize {
        self as usize
    }
}

impl crate::style::RootKey for Light {
    fn from_name(name: &str) -> Option<Self> {
        LIGHT.iter().position(|field| field.name == name).map(|i| Self::ALL[i])
    }
}

impl<'a> crate::style::PropertyName<'a, Light> for Light {
    fn resolve(self) -> Result<Light, &'a str> {
        Ok(self)
    }
}

#[rustfmt::skip]
pub(crate) static LIGHT: &[crate::style::root::Field] = &[
    crate::style::root::Field {
        name: "anchor", spec: &SPECS[51], required: false, transition: false,
        min: None, max: None,
    },
    crate::style::root::Field {
        name: "position", spec: &SPECS[65], required: false, transition: true,
        min: None, max: None,
    },
    crate::style::root::Field {
        name: "color", spec: &SPECS[66], required: false, transition: true,
        min: None, max: None,
    },
    crate::style::root::Field {
        name: "intensity", spec: &SPECS[57], required: false, transition: true,
        min: Some(0_f64), max: Some(1_f64),
    },
    crate::style::root::Field {
        name: "shadow-intensity", spec: &SPECS[47], required: false, transition: true,
        min: Some(0_f64), max: Some(1_f64),
    },
    crate::style::root::Field {
        name: "ambient-color", spec: &SPECS[67], required: false, transition: true,
        min: None, max: None,
    },
    crate::style::root::Field {
        name: "ambient-intensity", spec: &SPECS[68], required: false, transition: true,
        min: Some(0_f64), max: Some(1_f64),
    },
];

/// Typed identifier for a bundled sky property.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sky {
    /// `sky-color`
    SkyColor,
    /// `horizon-color`
    HorizonColor,
    /// `fog-color`
    FogColor,
    /// `fog-ground-blend`
    FogGroundBlend,
    /// `horizon-fog-blend`
    HorizonFogBlend,
    /// `sky-horizon-blend`
    SkyHorizonBlend,
    /// `atmosphere-blend`
    AtmosphereBlend,
}

impl Sky {
    /// Property identifiers indexed by their enum discriminant.
    #[rustfmt::skip]
    pub const ALL: [Sky; 7] = [
        Sky::SkyColor,
        Sky::HorizonColor,
        Sky::FogColor,
        Sky::FogGroundBlend,
        Sky::HorizonFogBlend,
        Sky::SkyHorizonBlend,
        Sky::AtmosphereBlend,
    ];
}

impl crate::style::root::Section for Sky {
    const NAME: &'static str = "sky";
    const FIELDS: &'static [crate::style::root::Field] = SKY;
    fn slot(self) -> usize {
        self as usize
    }
}

impl crate::style::RootKey for Sky {
    fn from_name(name: &str) -> Option<Self> {
        SKY.iter().position(|field| field.name == name).map(|i| Self::ALL[i])
    }
}

impl<'a> crate::style::PropertyName<'a, Sky> for Sky {
    fn resolve(self) -> Result<Sky, &'a str> {
        Ok(self)
    }
}

#[rustfmt::skip]
pub(crate) static SKY: &[crate::style::root::Field] = &[
    crate::style::root::Field {
        name: "sky-color", spec: &SPECS[69], required: false, transition: true,
        min: None, max: None,
    },
    crate::style::root::Field {
        name: "horizon-color", spec: &SPECS[66], required: false, transition: true,
        min: None, max: None,
    },
    crate::style::root::Field {
        name: "fog-color", spec: &SPECS[66], required: false, transition: true,
        min: None, max: None,
    },
    crate::style::root::Field {
        name: "fog-ground-blend", spec: &SPECS[57], required: false, transition: true,
        min: Some(0_f64), max: Some(1_f64),
    },
    crate::style::root::Field {
        name: "horizon-fog-blend", spec: &SPECS[70], required: false, transition: true,
        min: Some(0_f64), max: Some(1_f64),
    },
    crate::style::root::Field {
        name: "sky-horizon-blend", spec: &SPECS[70], required: false, transition: true,
        min: Some(0_f64), max: Some(1_f64),
    },
    crate::style::root::Field {
        name: "atmosphere-blend", spec: &SPECS[70], required: false, transition: true,
        min: Some(0_f64), max: Some(1_f64),
    },
];

/// Typed identifier for a bundled terrain property.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Terrain {
    /// `source`
    Source,
    /// `exaggeration`
    Exaggeration,
}

impl Terrain {
    /// Property identifiers indexed by their enum discriminant.
    #[rustfmt::skip]
    pub const ALL: [Terrain; 2] = [
        Terrain::Source,
        Terrain::Exaggeration,
    ];
}

impl crate::style::root::Section for Terrain {
    const NAME: &'static str = "terrain";
    const FIELDS: &'static [crate::style::root::Field] = TERRAIN;
    fn slot(self) -> usize {
        self as usize
    }
}

impl crate::style::RootKey for Terrain {
    fn from_name(name: &str) -> Option<Self> {
        TERRAIN.iter().position(|field| field.name == name).map(|i| Self::ALL[i])
    }
}

impl<'a> crate::style::PropertyName<'a, Terrain> for Terrain {
    fn resolve(self) -> Result<Terrain, &'a str> {
        Ok(self)
    }
}

#[rustfmt::skip]
pub(crate) static TERRAIN: &[crate::style::root::Field] = &[
    crate::style::root::Field {
        name: "source", spec: &SPECS[71], required: true, transition: false,
        min: None, max: None,
    },
    crate::style::root::Field {
        name: "exaggeration", spec: &SPECS[72], required: false, transition: false,
        min: Some(0_f64), max: None,
    },
];

/// Typed identifier for a bundled projection property.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Projection {
    /// `type`
    Type,
}

impl Projection {
    /// Property identifiers indexed by their enum discriminant.
    #[rustfmt::skip]
    pub const ALL: [Projection; 1] = [
        Projection::Type,
    ];
}

impl crate::style::root::Section for Projection {
    const NAME: &'static str = "projection";
    const FIELDS: &'static [crate::style::root::Field] = PROJECTION;
    fn slot(self) -> usize {
        self as usize
    }
}

impl crate::style::RootKey for Projection {
    fn from_name(name: &str) -> Option<Self> {
        PROJECTION.iter().position(|field| field.name == name).map(|i| Self::ALL[i])
    }
}

impl<'a> crate::style::PropertyName<'a, Projection> for Projection {
    fn resolve(self) -> Result<Projection, &'a str> {
        Ok(self)
    }
}

#[rustfmt::skip]
pub(crate) static PROJECTION: &[crate::style::root::Field] = &[
    crate::style::root::Field {
        name: "type", spec: &SPECS[73], required: false, transition: false,
        min: None, max: None,
    },
];

#[rustfmt::skip]
pub(crate) static SPECS: [Spec<'static>; 74] = [
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(0),
        values: Values::Static(&["visible","none"]),
        data_driven: false, zoom: false, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(1),
        values: Values::Static(&["butt","round","square"]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(2),
        values: Values::Static(&["bevel","round","miter"]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(3),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(4),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(5),
        values: Values::Static(&["point","line","line-center"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(6),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "boolean", item: "", length: None, default: DefaultValue::Builtin(7),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(8),
        values: Values::Static(&["auto","viewport-y","source"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&["never","always","cooperative"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(8),
        values: Values::Static(&["map","viewport","auto"]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(9),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(10),
        values: Values::Static(&["none","width","height","both"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "array", item: "number", length: Some(4), default: DefaultValue::Builtin(11),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "resolvedImage", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(12),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "padding", item: "", length: None, default: DefaultValue::Builtin(13),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "array", item: "number", length: Some(2), default: DefaultValue::Builtin(14),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(15),
        values: Values::Static(&["center","left","right","top","bottom","top-left","top-right","bottom-left","bottom-right"]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(8),
        values: Values::Static(&["map","viewport","auto"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(8),
        values: Values::Static(&["map","viewport","viewport-glyph","auto"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "formatted", item: "", length: None, default: DefaultValue::Builtin(16),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "array", item: "string", length: None, default: DefaultValue::Builtin(17),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(18),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(19),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(20),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(15),
        values: Values::Static(&["auto","left","center","right"]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "array", item: "enum", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&["center","left","right","top","bottom","top-left","top-right","bottom-left","bottom-right"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "variableAnchorOffsetCollection", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(21),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "array", item: "enum", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&["horizontal","vertical"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(3),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "boolean", item: "", length: None, default: DefaultValue::Builtin(22),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(10),
        values: Values::Static(&["none","uppercase","lowercase"]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(23),
        values: Values::Static(&["ground","absolute"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(5),
        values: Values::Static(&["point","line","polygon"]),
        data_driven: false, zoom: false, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(12),
        values: Values::Static(&[]),
        data_driven: false, zoom: false, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(24),
        values: Values::Static(&["flat","skillion","gabled","hipped","half_hipped","pyramidal","mansard","gambrel","saltbox","round","dome"]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Builtin(25),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "resolvedImage", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(9),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(26),
        values: Values::Static(&["normal","multiply","color","luminosity","plus-lighter","screen","overlay","difference","exclusion","soft-light","hard-light","darken","lighten","color-dodge","color-burn","hue","saturation"]),
        data_driven: false, zoom: false, interpolated: false,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Builtin(25),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "array", item: "number", length: Some(2), default: DefaultValue::Builtin(14),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(27),
        values: Values::Static(&["map","viewport"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(12),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "array", item: "number", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: false,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: false, zoom: false, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(28),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(29),
        values: Values::Static(&["map","viewport"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(30),
        values: Values::Static(&["linear","nearest"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(31),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Builtin(32),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "numberArray", item: "", length: None, default: DefaultValue::Builtin(33),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "numberArray", item: "", length: None, default: DefaultValue::Builtin(21),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(34),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "colorArray", item: "", length: None, default: DefaultValue::Builtin(25),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "colorArray", item: "", length: None, default: DefaultValue::Builtin(35),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "enum", item: "", length: None, default: DefaultValue::Builtin(36),
        values: Values::Static(&["standard","basic","combined","igor","multidirectional"]),
        data_driven: false, zoom: true, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(37),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Builtin(38),
        values: Values::Static(&[]),
        data_driven: false, zoom: false, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: true, zoom: true, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(39),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "array", item: "number", length: Some(3), default: DefaultValue::Builtin(40),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Builtin(41),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "color", item: "", length: None, default: DefaultValue::Builtin(42),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(43),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
    Spec {
        ty: "string", item: "", length: None, default: DefaultValue::Json(None),
        values: Values::Static(&[]),
        data_driven: false, zoom: false, interpolated: false,
    },
    Spec {
        ty: "number", item: "", length: None, default: DefaultValue::Builtin(9),
        values: Values::Static(&[]),
        data_driven: false, zoom: false, interpolated: false,
    },
    Spec {
        ty: "projectionDefinition", item: "", length: None, default: DefaultValue::Builtin(44),
        values: Values::Static(&[]),
        data_driven: false, zoom: true, interpolated: true,
    },
];

#[rustfmt::skip]
pub(crate) static DEFAULTS: crate::sync::LazyLock<[serde_json::Value; 45]> = crate::sync::LazyLock::new(|| [
    serde_json::json!("visible"),
    serde_json::json!("butt"),
    serde_json::json!("miter"),
    serde_json::json!(2),
    serde_json::json!(1.05),
    serde_json::json!("point"),
    serde_json::json!(250),
    serde_json::json!(false),
    serde_json::json!("auto"),
    serde_json::json!(1),
    serde_json::json!("none"),
    serde_json::json!([0,0,0,0]),
    serde_json::json!(0),
    serde_json::json!([2]),
    serde_json::json!([0,0]),
    serde_json::json!("center"),
    serde_json::json!(""),
    serde_json::json!(["Open Sans Regular","Arial Unicode MS Regular"]),
    serde_json::json!(16),
    serde_json::json!(10),
    serde_json::json!(1.2),
    serde_json::json!(45),
    serde_json::json!(true),
    serde_json::json!("ground"),
    serde_json::json!("flat"),
    serde_json::json!("#000000"),
    serde_json::json!("normal"),
    serde_json::json!("map"),
    serde_json::json!(5),
    serde_json::json!("viewport"),
    serde_json::json!("linear"),
    serde_json::json!(300),
    serde_json::json!("rgba(0, 0, 0, 0)"),
    serde_json::json!(335),
    serde_json::json!(0.5),
    serde_json::json!("#FFFFFF"),
    serde_json::json!("standard"),
    serde_json::json!(30),
    serde_json::json!(["interpolate",["linear"],["heatmap-density"],0,"rgba(0, 0, 255, 0)",0.1,"royalblue",0.3,"cyan",0.5,"lime",0.7,"yellow",1,"red"]),
    serde_json::json!(3),
    serde_json::json!([1.15,210,30]),
    serde_json::json!("#ffffff"),
    serde_json::json!("#88C6FC"),
    serde_json::json!(0.8),
    serde_json::json!("mercator"),
]);
