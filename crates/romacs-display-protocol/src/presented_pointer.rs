//! Presentation-qualified semantic hit testing: which window region, text
//! position or chrome string a point of one presented frame lands on.

use crate::types::Rect;
use crate::{DisplayWindowId, PresentationId};

/// A rectangle in a frame's own nonnegative logical-pixel space.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct FrameRect(Rect);

impl FrameRect {
    /// `None` unless the origin and extent are finite and nonnegative.
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Option<Self> {
        [x, y, width, height]
            .iter()
            .all(|v| v.is_finite() && *v >= 0.0)
            .then(|| Self(Rect::new(x, y, width, height)))
    }

    pub fn x(self) -> f32 {
        self.0.x
    }

    pub fn y(self) -> f32 {
        self.0.y
    }

    pub fn width(self) -> f32 {
        self.0.width
    }

    pub fn height(self) -> f32 {
        self.0.height
    }
}

/// Semantic area resolved from the immutable geometry of one presentation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum PresentedRegionKind {
    TextBody,
    LeftMargin,
    RightMargin,
    LeftFringe,
    RightFringe,
    LeftScrollBar,
    RightScrollBar,
    HorizontalScrollBar,
    TabLine,
    HeaderLine,
    ModeLine,
    RightDivider,
    BottomDivider,
    MenuBar,
    ToolBar,
    CompactBar,
    TabBar,
}

impl PresentedRegionKind {
    /// Return the resize dimension represented by this semantic region.
    ///
    /// The exhaustive match makes adding a new presented region a compile-time
    /// prompt to decide whether it controls window resizing.
    #[must_use]
    pub const fn resize_axis(self) -> Option<PresentedResizeAxis> {
        match self {
            Self::RightDivider => Some(PresentedResizeAxis::Horizontal),
            Self::BottomDivider => Some(PresentedResizeAxis::Vertical),
            Self::TextBody
            | Self::LeftMargin
            | Self::RightMargin
            | Self::LeftFringe
            | Self::RightFringe
            | Self::LeftScrollBar
            | Self::RightScrollBar
            | Self::HorizontalScrollBar
            | Self::TabLine
            | Self::HeaderLine
            | Self::ModeLine
            | Self::MenuBar
            | Self::ToolBar
            | Self::CompactBar
            | Self::TabBar => None,
        }
    }

    /// The window edge that pressing here and dragging moves, if any.
    ///
    /// GNU binds `down-mouse-1` on exactly these regions to a command that
    /// resizes a window: `lisp/mouse.el` sends `header-line`, `tab-line` and
    /// `mode-line` to `mouse-drag-{header,tab,mode}-line`, `vertical-line` and
    /// `right-divider` to `mouse-drag-vertical-line`, and `bottom-divider` to
    /// `mouse-drag-mode-line`. Holding a button down over one of them is the
    /// user's hand placing window geometry, whatever command the keymap
    /// happens to route the press to.
    ///
    /// Wider than [`Self::resize_axis`], and answering a different question:
    /// that one describes the synthesized drag *handles* laid over a
    /// presentation, and a mode line has no handle because GNU drags the line
    /// itself. The exhaustive match makes a new presented region declare which
    /// of the two it is.
    #[must_use]
    pub const fn dragged_window_edge(self) -> Option<PresentedResizeAxis> {
        match self {
            Self::RightDivider => Some(PresentedResizeAxis::Horizontal),
            Self::TabLine | Self::HeaderLine | Self::ModeLine | Self::BottomDivider => {
                Some(PresentedResizeAxis::Vertical)
            }
            Self::TextBody
            | Self::LeftMargin
            | Self::RightMargin
            | Self::LeftFringe
            | Self::RightFringe
            | Self::LeftScrollBar
            | Self::RightScrollBar
            | Self::HorizontalScrollBar
            | Self::MenuBar
            | Self::ToolBar
            | Self::CompactBar
            | Self::TabBar => None,
        }
    }
}

/// Dimension changed by dragging a presented window resize handle.
///
/// This is deliberately distinct from [`PresentedRegionKind`]: resize handles
/// are interaction overlays and may overlap the non-overlapping regions used
/// to describe painted window geometry.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum PresentedResizeAxis {
    Horizontal,
    Vertical,
}

impl PresentedResizeAxis {
    #[must_use]
    pub const fn region_kind(self) -> PresentedRegionKind {
        match self {
            Self::Horizontal => PresentedRegionKind::RightDivider,
            Self::Vertical => PresentedRegionKind::BottomDivider,
        }
    }
}

/// Side of the window allocation that owns a resize handle.
///
/// A leading horizontal handle is used when vertical scroll bars are on the
/// left; GNU then asks Lisp to resize the window on the handle's left.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) enum PresentedResizeEdge {
    Leading,
    Trailing,
}

/// An interaction-only resize target over one presented window.
///
/// Unlike structural hit regions, a handle is allowed to overlap fringes,
/// margins, or text. Resolution gives handles precedence over those regions.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct PresentedResizeHandle {
    window: DisplayWindowId,
    axis: PresentedResizeAxis,
    edge: PresentedResizeEdge,
    bounds: FrameRect,
}

impl PresentedResizeHandle {
    #[cfg(test)]
    #[must_use]
    pub const fn new(
        window: DisplayWindowId,
        axis: PresentedResizeAxis,
        edge: PresentedResizeEdge,
        bounds: FrameRect,
    ) -> Self {
        Self {
            window,
            axis,
            edge,
            bounds,
        }
    }

    const fn as_hit_region(self) -> PresentedHitRegion {
        PresentedHitRegion::new(
            Some(self.window),
            self.axis.region_kind(),
            self.bounds,
            i32::MAX,
        )
    }
}

/// Stable semantic identity of one region of a presentation's geometry.
///
/// The identity contains meaning, not vector position, so serialization and
/// private spatial-index rebuilds cannot silently retarget an interaction.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct PresentedRegionId {
    window: Option<DisplayWindowId>,
    kind: PresentedRegionKind,
}

impl PresentedRegionId {
    #[must_use]
    pub const fn new(window: Option<DisplayWindowId>, kind: PresentedRegionKind) -> Self {
        Self { window, kind }
    }

    #[must_use]
    pub const fn window(self) -> Option<DisplayWindowId> {
        self.window
    }

    #[must_use]
    pub const fn kind(self) -> PresentedRegionKind {
        self.kind
    }
}

/// One z-ordered semantic region in frame-local logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct PresentedHitRegion {
    window: Option<DisplayWindowId>,
    kind: PresentedRegionKind,
    bounds: FrameRect,
    z_order: i32,
}

impl PresentedHitRegion {
    #[must_use]
    pub const fn new(
        window: Option<DisplayWindowId>,
        kind: PresentedRegionKind,
        bounds: FrameRect,
        z_order: i32,
    ) -> Self {
        Self {
            window,
            kind,
            bounds,
            z_order,
        }
    }

    #[must_use]
    pub const fn window(self) -> Option<DisplayWindowId> {
        self.window
    }

    #[must_use]
    pub const fn id(self) -> PresentedRegionId {
        PresentedRegionId::new(self.window, self.kind)
    }

    #[must_use]
    pub const fn kind(self) -> PresentedRegionKind {
        self.kind
    }

    #[must_use]
    pub const fn bounds(self) -> FrameRect {
        self.bounds
    }

    #[must_use]
    pub const fn z_order(self) -> i32 {
        self.z_order
    }
}

/// Exact displayed buffer position occupying one frame-local cell rectangle.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct PresentedTextPosition {
    window: DisplayWindowId,
    bounds: FrameRect,
    buffer_position: i64,
    row: i64,
    column: i64,
    #[serde(default, skip_serializing_if = "PosnPointRole::is_default")]
    point_role: PosnPointRole,
}

/// Exact position in a displayed Lisp string occupying one chrome rectangle.
///
/// GNU glyphs retain `(object, charpos)` directly.  The display protocol cannot
/// transport a VM object, so it carries the row's stable string identity and
/// character index; the evaluator pairs that identity with the rooted Lisp
/// value retained in its window snapshot.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum PresentedWindowChromeArea {
    TabLine,
    HeaderLine,
    ModeLine,
}

impl PresentedWindowChromeArea {
    #[must_use]
    pub const fn region_kind(self) -> PresentedRegionKind {
        match self {
            Self::TabLine => PresentedRegionKind::TabLine,
            Self::HeaderLine => PresentedRegionKind::HeaderLine,
            Self::ModeLine => PresentedRegionKind::ModeLine,
        }
    }
}

/// Stable identity of a Lisp string in the producing layout session.
///
/// The display protocol cannot transport VM objects, so layout names each
/// displayed string by this identity; a presented string position carries it
/// back to the VM.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct GlyphStringId(u64);

impl GlyphStringId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct PresentedStringPosition {
    window: DisplayWindowId,
    area: PresentedWindowChromeArea,
    bounds: FrameRect,
    string: GlyphStringId,
    char_index: u64,
}

impl PresentedStringPosition {
    #[must_use]
    pub const fn new(
        window: DisplayWindowId,
        area: PresentedWindowChromeArea,
        bounds: FrameRect,
        string: GlyphStringId,
        char_index: u64,
    ) -> Self {
        Self {
            window,
            area,
            bounds,
            string,
            char_index,
        }
    }

    #[must_use]
    pub const fn window(self) -> DisplayWindowId {
        self.window
    }

    #[must_use]
    pub const fn area(self) -> PresentedWindowChromeArea {
        self.area
    }

    #[must_use]
    pub const fn region(self) -> PresentedRegionKind {
        self.area.region_kind()
    }

    #[must_use]
    pub const fn bounds(self) -> FrameRect {
        self.bounds
    }

    #[must_use]
    pub const fn string(self) -> GlyphStringId {
        self.string
    }

    #[must_use]
    pub const fn char_index(self) -> u64 {
        self.char_index
    }
}

impl PresentedTextPosition {
    #[must_use]
    pub const fn new(
        window: DisplayWindowId,
        bounds: FrameRect,
        buffer_position: i64,
        row: i64,
        column: i64,
    ) -> Self {
        Self {
            window,
            bounds,
            buffer_position,
            row,
            column,
            point_role: PosnPointRole::Glyph,
        }
    }

    #[must_use]
    pub const fn window(self) -> DisplayWindowId {
        self.window
    }

    #[must_use]
    pub const fn bounds(self) -> FrameRect {
        self.bounds
    }

    #[must_use]
    pub const fn buffer_position(self) -> i64 {
        self.buffer_position
    }

    #[must_use]
    pub const fn row(self) -> i64 {
        self.row
    }

    #[must_use]
    pub const fn column(self) -> i64 {
        self.column
    }
    pub const fn with_point_role(mut self, role: PosnPointRole) -> Self {
        self.point_role = role;
        self
    }

    pub const fn point_role(self) -> PosnPointRole {
        self.point_role
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentedHitQuery {
    point: crate::interaction_projection::PresentationFramePoint,
}

impl PresentedHitQuery {
    /// A query about the point `point` names.
    ///
    /// There is deliberately no constructor taking raw coordinates. A
    /// `PresentationFramePoint` can only come from mapping a surface point
    /// through a witness of the presentation it was drawn for, so a hit test
    /// always names the presentation it asks about.
    #[must_use]
    pub const fn new(point: crate::interaction_projection::PresentationFramePoint) -> Self {
        Self { point }
    }

    #[must_use]
    pub const fn point(self) -> crate::interaction_projection::PresentationFramePoint {
        self.point
    }

    #[must_use]
    pub const fn presentation(self) -> PresentationId {
        self.point.presentation()
    }

    #[must_use]
    pub fn x(self) -> f32 {
        self.point.x()
    }

    #[must_use]
    pub fn y(self) -> f32 {
        self.point.y()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentedHit {
    region: PresentedHitRegion,
    text_position: Option<PresentedTextPosition>,
    string_position: Option<PresentedStringPosition>,
}

impl PresentedHit {
    #[must_use]
    pub const fn region(self) -> PresentedHitRegion {
        self.region
    }

    #[must_use]
    pub const fn text_position(self) -> Option<PresentedTextPosition> {
        self.text_position
    }

    #[must_use]
    pub const fn string_position(self) -> Option<PresentedStringPosition> {
        self.string_position
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PresentedHitError {
    StalePresentation {
        expected: PresentationId,
        requested: PresentationId,
    },
    InvalidRegionGeometry,
    InvalidResizeHandleGeometry,
    InvalidTextPositionGeometry,
    InvalidStringPositionGeometry,
    StringPositionOutsideSemanticRegion,
}

impl std::fmt::Display for PresentedHitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StalePresentation {
                expected,
                requested,
            } => write!(
                formatter,
                "stale presentation: expected {}, requested {}",
                expected.get(),
                requested.get()
            ),
            Self::InvalidRegionGeometry => formatter.write_str("invalid hit-region geometry"),
            Self::InvalidResizeHandleGeometry => {
                formatter.write_str("invalid resize-handle geometry")
            }
            Self::InvalidTextPositionGeometry => {
                formatter.write_str("invalid text-position geometry")
            }
            Self::InvalidStringPositionGeometry => {
                formatter.write_str("invalid string-position geometry")
            }
            Self::StringPositionOutsideSemanticRegion => {
                formatter.write_str("string position is outside its window-chrome semantic region")
            }
        }
    }
}

impl std::error::Error for PresentedHitError {}

/// The text positions of a hit index and their buckets.
#[derive(Clone, PartialEq)]
struct PresentedTextIndex(PresentedTextParts);

#[derive(Clone, Debug, Default, PartialEq)]
struct PresentedTextParts {
    positions: Vec<PresentedTextPosition>,
    buckets: Vec<PresentedHitBucket>,
}

impl PresentedTextParts {
    fn new(positions: Vec<PresentedTextPosition>) -> Self {
        let buckets = build_presented_hit_buckets(
            positions
                .iter()
                .enumerate()
                .map(|(index, position)| (index, position.bounds)),
        );
        Self { positions, buckets }
    }
}

impl PresentedTextIndex {
    fn built(positions: Vec<PresentedTextPosition>) -> Self {
        Self(PresentedTextParts::new(positions))
    }

    fn is_empty(&self) -> bool {
        self.0.positions.is_empty()
    }

    fn parts(&self) -> &PresentedTextParts {
        &self.0
    }
}

impl std::fmt::Debug for PresentedTextIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresentedTextIndex")
            .field("positions", &self.0.positions.len())
            .finish()
    }
}

fn serialize_text_positions<S: serde::Serializer>(
    text: &PresentedTextIndex,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&text.parts().positions, serializer)
}

/// Immutable, presentation-qualified semantic hit index.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PresentedHitIndex {
    presentation: PresentationId,
    regions: Vec<PresentedHitRegion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    resize_handles: Vec<PresentedResizeHandle>,
    #[serde(rename = "text_positions", serialize_with = "serialize_text_positions")]
    text: PresentedTextIndex,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    string_positions: Vec<PresentedStringPosition>,
    #[serde(skip)]
    region_buckets: Vec<PresentedHitBucket>,
    #[serde(skip)]
    resize_handle_buckets: Vec<PresentedHitBucket>,
    #[serde(skip)]
    string_buckets: Vec<PresentedHitBucket>,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
struct PresentedHitBucket {
    top: f32,
    bottom: f32,
    prefix_max_bottom: f32,
    candidates: Vec<usize>,
    prefix_max_right: Vec<f32>,
}

#[derive(serde::Deserialize)]
struct RawPresentedHitIndex {
    presentation: PresentationId,
    regions: Vec<PresentedHitRegion>,
    #[serde(default)]
    resize_handles: Vec<PresentedResizeHandle>,
    text_positions: Vec<PresentedTextPosition>,
    #[serde(default)]
    string_positions: Vec<PresentedStringPosition>,
}

impl<'de> serde::Deserialize<'de> for PresentedHitIndex {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = RawPresentedHitIndex::deserialize(deserializer)?;
        Self::from_parts_with_strings(
            raw.presentation,
            raw.regions,
            raw.text_positions,
            raw.string_positions,
        )
        .and_then(|index| index.with_resize_handles(raw.resize_handles))
        .map_err(serde::de::Error::custom)
    }
}

impl Default for PresentedHitIndex {
    fn default() -> Self {
        Self::empty(PresentationId::default())
    }
}

impl PresentedHitIndex {
    #[must_use]
    pub const fn empty(presentation: PresentationId) -> Self {
        Self {
            presentation,
            regions: Vec::new(),
            resize_handles: Vec::new(),
            text: PresentedTextIndex(PresentedTextParts {
                positions: Vec::new(),
                buckets: Vec::new(),
            }),
            string_positions: Vec::new(),
            region_buckets: Vec::new(),
            resize_handle_buckets: Vec::new(),
            string_buckets: Vec::new(),
        }
    }

    pub fn from_parts(
        presentation: PresentationId,
        regions: Vec<PresentedHitRegion>,
        text_positions: Vec<PresentedTextPosition>,
    ) -> Result<Self, PresentedHitError> {
        Self::from_parts_with_strings(presentation, regions, text_positions, Vec::new())
    }

    pub(crate) fn from_parts_with_strings(
        presentation: PresentationId,
        regions: Vec<PresentedHitRegion>,
        text_positions: Vec<PresentedTextPosition>,
        string_positions: Vec<PresentedStringPosition>,
    ) -> Result<Self, PresentedHitError> {
        if regions
            .iter()
            .any(|region| !rect_has_valid_geometry(region.bounds))
        {
            return Err(PresentedHitError::InvalidRegionGeometry);
        }
        if text_positions
            .iter()
            .any(|position| !rect_has_valid_geometry(position.bounds))
        {
            return Err(PresentedHitError::InvalidTextPositionGeometry);
        }
        if string_positions
            .iter()
            .any(|position| !rect_has_valid_geometry(position.bounds))
        {
            return Err(PresentedHitError::InvalidStringPositionGeometry);
        }
        for position in &string_positions {
            let owner = regions.iter().find(|region| {
                region.window() == Some(position.window()) && region.kind() == position.region()
            });
            if !owner.is_some_and(|region| rect_contains_rect(region.bounds(), position.bounds())) {
                return Err(PresentedHitError::StringPositionOutsideSemanticRegion);
            }
        }
        let region_buckets = build_presented_hit_buckets(
            regions
                .iter()
                .enumerate()
                .map(|(index, region)| (index, region.bounds)),
        );
        let string_buckets = build_presented_hit_buckets(
            string_positions
                .iter()
                .enumerate()
                .map(|(index, position)| (index, position.bounds)),
        );
        Ok(Self {
            presentation,
            regions,
            resize_handles: Vec::new(),
            text: PresentedTextIndex::built(text_positions),
            string_positions,
            region_buckets,
            resize_handle_buckets: Vec::new(),
            string_buckets,
        })
    }

    /// Attach typed interaction overlays without weakening the structural
    /// window-region partition.
    pub(crate) fn with_resize_handles(
        mut self,
        resize_handles: Vec<PresentedResizeHandle>,
    ) -> Result<Self, PresentedHitError> {
        if resize_handles
            .iter()
            .any(|handle| !rect_has_valid_geometry(handle.bounds))
        {
            return Err(PresentedHitError::InvalidResizeHandleGeometry);
        }
        self.resize_handle_buckets = build_presented_hit_buckets(
            resize_handles
                .iter()
                .enumerate()
                .map(|(index, handle)| (index, handle.bounds)),
        );
        self.resize_handles = resize_handles;
        Ok(self)
    }

    fn resolve_text_position(
        &self,
        region: PresentedHitRegion,
        x: f32,
        y: f32,
    ) -> Option<PresentedTextPosition> {
        if region.kind != PresentedRegionKind::TextBody {
            return None;
        }
        let text = self.text.parts();
        let mut selected = None;
        for_each_presented_hit_candidate(
            &text.buckets,
            x,
            y,
            |index| text.positions[index].bounds,
            |index| {
                if Some(text.positions[index].window) == region.window {
                    selected = Some(selected.map_or(index, |current: usize| current.min(index)));
                }
            },
        );
        selected.map(|index| text.positions[index])
    }

    fn resolve_string_position(
        &self,
        region: PresentedHitRegion,
        x: f32,
        y: f32,
    ) -> Option<PresentedStringPosition> {
        let window = region.window()?;
        let mut selected = None;
        for_each_presented_hit_candidate(
            &self.string_buckets,
            x,
            y,
            |index| self.string_positions[index].bounds,
            |index| {
                let candidate = self.string_positions[index];
                if candidate.window == window && candidate.region() == region.kind {
                    selected = Some(selected.map_or(index, |current: usize| current.min(index)));
                }
            },
        );
        selected.map(|index| self.string_positions[index])
    }

    #[must_use]
    pub const fn presentation(&self) -> PresentationId {
        self.presentation
    }

    /// A query against regions of another presentation is stale. An index
    /// with no regions answers no hit for any presentation (its callers
    /// return before asking): a frame whose producer builds none, as
    /// layout2's, is not stale.
    fn check_presentation(&self, query: PresentedHitQuery) -> Result<(), PresentedHitError> {
        if query.presentation() == self.presentation {
            return Ok(());
        }
        Err(PresentedHitError::StalePresentation {
            expected: self.presentation,
            requested: query.presentation(),
        })
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
            && self.resize_handles.is_empty()
            && self.text.is_empty()
            && self.string_positions.is_empty()
    }

    pub fn resolve(
        &self,
        query: PresentedHitQuery,
    ) -> Result<Option<PresentedHit>, PresentedHitError> {
        if self.is_empty() {
            return Ok(None);
        }
        self.check_presentation(query)?;
        // No non-finite guard: the query's point is a `LogicalPixels` pair, and
        // `LogicalPixels::new` rejects anything but a finite value, so an
        // infinite or NaN coordinate cannot reach here to be checked for.
        let resize_handle = best_presented_hit_candidate(
            &self.resize_handle_buckets,
            query.x(),
            query.y(),
            |index| self.resize_handles[index].bounds,
            std::cmp::Reverse,
        );
        if let Some(index) = resize_handle {
            return Ok(Some(PresentedHit {
                region: self.resize_handles[index].as_hit_region(),
                text_position: None,
                string_position: None,
            }));
        }
        let best = best_presented_hit_candidate(
            &self.region_buckets,
            query.x(),
            query.y(),
            |index| self.regions[index].bounds,
            |index| (self.regions[index].z_order, std::cmp::Reverse(index)),
        );
        let Some(region_index) = best else {
            return Ok(None);
        };
        let region = &self.regions[region_index];
        let text_position = self.resolve_text_position(*region, query.x(), query.y());
        Ok(Some(PresentedHit {
            region: *region,
            text_position,
            string_position: self.resolve_string_position(*region, query.x(), query.y()),
        }))
    }

    #[must_use]
    pub fn regions(&self) -> &[PresentedHitRegion] {
        &self.regions
    }

    #[must_use]
    pub fn text_positions(&self) -> &[PresentedTextPosition] {
        &self.text.parts().positions
    }

    #[cfg(test)]
    pub(crate) fn candidate_count(&self, x: f32, y: f32) -> usize {
        let mut count = 0;
        for_each_presented_hit_candidate(
            &self.region_buckets,
            x,
            y,
            |index| self.regions[index].bounds,
            |_| count += 1,
        );
        for_each_presented_hit_candidate(
            &self.resize_handle_buckets,
            x,
            y,
            |index| self.resize_handles[index].bounds,
            |_| count += 1,
        );
        let text = self.text.parts();
        for_each_presented_hit_candidate(
            &text.buckets,
            x,
            y,
            |index| text.positions[index].bounds,
            |_| count += 1,
        );
        for_each_presented_hit_candidate(
            &self.string_buckets,
            x,
            y,
            |index| self.string_positions[index].bounds,
            |_| count += 1,
        );
        count
    }
}

fn build_presented_hit_buckets(
    entries: impl Iterator<Item = (usize, FrameRect)>,
) -> Vec<PresentedHitBucket> {
    let mut entries = entries
        .map(|(index, bounds)| (bounds.y(), bounds.y() + bounds.height(), index, bounds))
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| {
        left.0
            .total_cmp(&right.0)
            .then(left.1.total_cmp(&right.1))
            .then(left.2.cmp(&right.2))
    });
    // Each (top, bottom) run of the sorted entries becomes one bucket. The run
    // is re-sorted by `x` in place, so every candidate's bounds travel with the
    // entry: the previous shape kept a side `HashMap<usize, FrameRect>` and the
    // comparator hashed both indices on every comparison, which made bucket
    // construction O(n log n) SipHash lookups on a per-frame path.
    let mut runs: Vec<(f32, f32, usize, usize)> = Vec::new();
    for (position, (top, bottom, _, _)) in entries.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if run.0.total_cmp(top).is_eq() && run.1.total_cmp(bottom).is_eq() => {
                run.3 = position + 1;
            }
            _ => runs.push((*top, *bottom, position, position + 1)),
        }
    }

    let mut buckets: Vec<PresentedHitBucket> = Vec::with_capacity(runs.len());
    let mut prefix_max_bottom = 0.0_f32;
    for (top, bottom, start, end) in runs {
        let run = &mut entries[start..end];
        run.sort_by(|left, right| {
            left.3
                .x()
                .total_cmp(&right.3.x())
                .then(left.2.cmp(&right.2))
        });
        prefix_max_bottom = prefix_max_bottom.max(bottom);
        let mut running_right = 0.0_f32;
        let prefix_max_right = run
            .iter()
            .map(|(_, _, _, bounds)| {
                running_right = running_right.max(bounds.x() + bounds.width());
                running_right
            })
            .collect();
        buckets.push(PresentedHitBucket {
            top,
            bottom,
            prefix_max_bottom,
            candidates: run.iter().map(|(_, _, index, _)| *index).collect(),
            prefix_max_right,
        });
    }
    buckets
}

fn for_each_presented_hit_candidate(
    buckets: &[PresentedHitBucket],
    x: f32,
    y: f32,
    bounds: impl Fn(usize) -> FrameRect,
    mut visit: impl FnMut(usize),
) {
    let mut bucket_end = buckets.partition_point(|bucket| bucket.top <= y);
    while bucket_end > 0 {
        let bucket = &buckets[bucket_end - 1];
        if bucket.prefix_max_bottom <= y {
            break;
        }
        if y < bucket.bottom {
            let mut candidate_end = bucket
                .candidates
                .partition_point(|&index| bounds(index).x() <= x);
            while candidate_end > 0 {
                let position = candidate_end - 1;
                if bucket.prefix_max_right[position] <= x {
                    break;
                }
                let index = bucket.candidates[position];
                if contains(bounds(index), x, y) {
                    visit(index);
                }
                candidate_end -= 1;
            }
        }
        bucket_end -= 1;
    }
}

fn best_presented_hit_candidate<Key: Ord>(
    buckets: &[PresentedHitBucket],
    x: f32,
    y: f32,
    bounds: impl Fn(usize) -> FrameRect,
    key: impl Fn(usize) -> Key,
) -> Option<usize> {
    let mut best: Option<(usize, Key)> = None;
    for_each_presented_hit_candidate(buckets, x, y, bounds, |index| {
        let candidate_key = key(index);
        if best
            .as_ref()
            .is_none_or(|(_, best_key)| &candidate_key > best_key)
        {
            best = Some((index, candidate_key));
        }
    });
    best.map(|(index, _)| index)
}

fn contains(bounds: FrameRect, x: f32, y: f32) -> bool {
    x >= bounds.x()
        && x < bounds.x() + bounds.width()
        && y >= bounds.y()
        && y < bounds.y() + bounds.height()
}

fn rect_contains_rect(outer: FrameRect, inner: FrameRect) -> bool {
    inner.x() >= outer.x()
        && inner.y() >= outer.y()
        && inner.x() + inner.width() <= outer.x() + outer.width()
        && inner.y() + inner.height() <= outer.y() + outer.height()
}

fn rect_has_valid_geometry(rect: FrameRect) -> bool {
    rect.x().is_finite()
        && rect.y().is_finite()
        && rect.width().is_finite()
        && rect.height().is_finite()
        && rect.x() >= 0.0
        && rect.y() >= 0.0
        && rect.width() >= 0.0
        && rect.height() >= 0.0
        && (rect.x() + rect.width()).is_finite()
        && (rect.y() + rect.height()).is_finite()
}

/// Source role of one point rectangle. This byte-sized numeric role survives
/// compact row storage and transport; it carries no Lisp identity or cache.
/// Copied roles are immutable numeric data and may be read by independent mutators.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PosnPointRole {
    #[default]
    Glyph,
    OverlaidMarker,
    InsertionBoundary,
    SyntheticBoundary,
}

impl PosnPointRole {
    pub const fn is_position(self) -> bool {
        !matches!(self, Self::OverlaidMarker)
    }

    pub const fn is_default(&self) -> bool {
        matches!(self, Self::Glyph)
    }
}

#[cfg(test)]
#[path = "presented_pointer/tests/presented_pointer_test.rs"]
mod tests;
