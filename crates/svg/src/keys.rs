//! The attributes and properties read, by number.

macro_rules! keys {
    ($($key:ident $name:literal $styled:literal)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Key {
            $($key,)*
        }

        /// By name, in order; and whether a style may set it (a property), or only an attribute.
        static KEYS: &[(&str, Key, bool)] = &[$(($name, Key::$key, $styled),)*];

        /// How many there are.
        pub(crate) const COUNT: usize = [$($name),*].len();
    };
}

keys! {
    AlignmentBaseline "alignment-baseline" true
    Amplitude "amplitude" false
    Azimuth "azimuth" false
    BackgroundColor "background-color" true
    BaseFrequency "baseFrequency" false
    BaselineShift "baseline-shift" true
    Bias "bias" false
    Class "class" false
    ClipPath "clip-path" true
    ClipRule "clip-rule" true
    ClipPathUnits "clipPathUnits" false
    Color "color" true
    ColorInterpolation "color-interpolation" true
    ColorInterpolationFilters "color-interpolation-filters" true
    Cx "cx" false
    Cy "cy" false
    D "d" false
    DiffuseConstant "diffuseConstant" false
    Direction "direction" true
    Display "display" true
    Divisor "divisor" false
    DominantBaseline "dominant-baseline" true
    Dx "dx" false
    Dy "dy" false
    EdgeMode "edgeMode" false
    Elevation "elevation" false
    Exponent "exponent" false
    Fill "fill" true
    FillOpacity "fill-opacity" true
    FillRule "fill-rule" true
    Filter "filter" true
    FilterUnits "filterUnits" false
    FloodColor "flood-color" true
    FloodOpacity "flood-opacity" true
    Font "font" true
    FontFamily "font-family" true
    FontKerning "font-kerning" true
    FontSize "font-size" true
    FontStretch "font-stretch" true
    FontStyle "font-style" true
    FontVariant "font-variant" true
    FontVariationSettings "font-variation-settings" true
    FontWeight "font-weight" true
    Fr "fr" false
    Fx "fx" false
    Fy "fy" false
    GradientTransform "gradientTransform" false
    GradientUnits "gradientUnits" false
    Height "height" false
    Href "href" false
    Id "id" false
    ImageRendering "image-rendering" true
    In "in" false
    In2 "in2" false
    Intercept "intercept" false
    Isolation "isolation" true
    K1 "k1" false
    K2 "k2" false
    K3 "k3" false
    K4 "k4" false
    KernelMatrix "kernelMatrix" false
    Kerning "kerning" true
    LengthAdjust "lengthAdjust" false
    LetterSpacing "letter-spacing" true
    LightingColor "lighting-color" true
    LimitingConeAngle "limitingConeAngle" false
    Marker "marker" true
    MarkerEnd "marker-end" true
    MarkerMid "marker-mid" true
    MarkerStart "marker-start" true
    MarkerHeight "markerHeight" false
    MarkerUnits "markerUnits" false
    MarkerWidth "markerWidth" false
    Mask "mask" true
    MaskType "mask-type" true
    MaskContentUnits "maskContentUnits" false
    MaskUnits "maskUnits" false
    MixBlendMode "mix-blend-mode" true
    Mode "mode" false
    NumOctaves "numOctaves" false
    Offset "offset" false
    Opacity "opacity" true
    Operator "operator" false
    Order "order" false
    Orient "orient" false
    Overflow "overflow" true
    PaintOrder "paint-order" true
    Path "path" false
    PathLength "pathLength" false
    PatternContentUnits "patternContentUnits" false
    PatternTransform "patternTransform" false
    PatternUnits "patternUnits" false
    Points "points" false
    PointsAtX "pointsAtX" false
    PointsAtY "pointsAtY" false
    PointsAtZ "pointsAtZ" false
    PreserveAlpha "preserveAlpha" false
    PreserveAspectRatio "preserveAspectRatio" false
    PrimitiveUnits "primitiveUnits" false
    R "r" false
    Radius "radius" false
    RefX "refX" false
    RefY "refY" false
    RequiredExtensions "requiredExtensions" false
    Result "result" false
    Rotate "rotate" false
    Rx "rx" false
    Ry "ry" false
    Scale "scale" false
    Seed "seed" false
    ShapeRendering "shape-rendering" true
    Side "side" false
    Slope "slope" false
    Space "space" false
    SpecularConstant "specularConstant" false
    SpecularExponent "specularExponent" false
    SpreadMethod "spreadMethod" false
    StartOffset "startOffset" false
    StdDeviation "stdDeviation" false
    StitchTiles "stitchTiles" false
    StopColor "stop-color" true
    StopOpacity "stop-opacity" true
    Stroke "stroke" true
    StrokeDasharray "stroke-dasharray" true
    StrokeDashoffset "stroke-dashoffset" true
    StrokeLinecap "stroke-linecap" true
    StrokeLinejoin "stroke-linejoin" true
    StrokeMiterlimit "stroke-miterlimit" true
    StrokeOpacity "stroke-opacity" true
    StrokeWidth "stroke-width" true
    Style "style" false
    SurfaceScale "surfaceScale" false
    SystemLanguage "systemLanguage" false
    TableValues "tableValues" false
    TargetX "targetX" false
    TargetY "targetY" false
    TextAnchor "text-anchor" true
    TextDecoration "text-decoration" true
    TextDecorationLine "text-decoration-line" true
    TextRendering "text-rendering" true
    TextLength "textLength" false
    Transform "transform" true
    TransformOrigin "transform-origin" true
    Type "type" false
    UnicodeBidi "unicode-bidi" true
    Values "values" false
    ViewBox "viewBox" false
    Visibility "visibility" true
    Width "width" false
    WordSpacing "word-spacing" true
    WritingMode "writing-mode" true
    X "x" false
    X1 "x1" false
    X2 "x2" false
    XChannelSelector "xChannelSelector" false
    Y "y" false
    Y1 "y1" false
    Y2 "y2" false
    YChannelSelector "yChannelSelector" false
    Z "z" false
}

impl Key {
    /// Whether only a style may set it, not an attribute.
    pub(crate) fn is_style_only(self) -> bool {
        matches!(
            self,
            Self::BackgroundColor
                | Self::Font
                | Self::FontKerning
                | Self::Marker
                | Self::Isolation
                | Self::MixBlendMode
        )
    }
}

/// The key named `name`, and whether it is a property.
pub(crate) fn key(name: &str) -> Option<(Key, bool)> {
    let i = KEYS.binary_search_by(|known| known.0.cmp(name)).ok()?;
    KEYS.get(i).map(|&(_, key, styled)| (key, styled))
}

/// Something for each key.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ByKey<T>([Option<T>; COUNT]);

impl<T: Copy> ByKey<T> {
    pub(crate) fn new() -> Self {
        Self([None; COUNT])
    }

    pub(crate) fn get(&self, key: Key) -> Option<T> {
        #[expect(clippy::as_conversions, reason = "the number of a variant, which `COUNT` counts")]
        let i = key as usize;
        self.0.get(i).copied().flatten()
    }

    pub(crate) fn set(&mut self, key: Key, value: T) {
        #[expect(clippy::as_conversions, reason = "the number of a variant, which `COUNT` counts")]
        let i = key as usize;
        if let Some(slot) = self.0.get_mut(i) {
            *slot = Some(value);
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (Key, T)> {
        KEYS.iter().zip(&self.0).filter_map(|(known, value)| Some((known.1, (*value)?)))
    }
}
