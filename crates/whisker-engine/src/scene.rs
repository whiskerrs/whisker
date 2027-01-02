//! Retained scene state and coalescing frame journal.

use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use whisker_protocol::{
    Accessibility, BackgroundLayer, BoxClip, BoxPaint, CommandId, Cursor, ElementTypeId,
    FrameHeader, FrameMode, FramePacket, HitTestBehavior, LayoutGeometry, NodeId, Operation,
    PointerId, PropertyId, ProtocolVersion, SurfaceId, TextContent, TextContentError,
    TextStyleSnapshot, Transform, Visibility, VisualEffects, WhiskerValue,
};
#[cfg(test)]
use whisker_protocol::{InputPoint, OverflowClip};

mod hit_test;

/// A retained logical node owned by a [`Scene`].
#[derive(Clone, Debug, PartialEq)]
pub struct SceneNode {
    element_type: ElementTypeId,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    layout: Option<LayoutGeometry>,
    box_paint: Option<BoxPaint>,
    background_layers: Vec<BackgroundLayer>,
    visual_effects: VisualEffects,
    clip: Option<BoxClip>,
    transform: Option<Transform>,
    opacity: Option<f32>,
    visibility: Option<Visibility>,
    z_order: Option<i32>,
    text: Option<TextContent>,
    text_style: Option<TextStyleSnapshot>,
    accessibility: Option<Accessibility>,
    properties: BTreeMap<PropertyId, WhiskerValue>,
    event_mask: Option<u64>,
    hit_test: Option<HitTestBehavior>,
    cursor: Option<Cursor>,
    host_scroll_offset: [f32; 2],
}

impl SceneNode {
    fn new(element_type: ElementTypeId) -> Self {
        Self {
            element_type,
            parent: None,
            children: Vec::new(),
            layout: None,
            box_paint: None,
            background_layers: Vec::new(),
            visual_effects: VisualEffects::default(),
            clip: None,
            transform: None,
            opacity: None,
            visibility: None,
            z_order: None,
            text: None,
            text_style: None,
            accessibility: None,
            properties: BTreeMap::new(),
            event_mask: None,
            hit_test: None,
            cursor: None,
            host_scroll_offset: [0.0; 2],
        }
    }

    /// Returns the current explicitly set element properties.
    pub fn properties(&self) -> &BTreeMap<PropertyId, WhiskerValue> {
        &self.properties
    }

    /// Returns the registered element type.
    pub const fn element_type(&self) -> ElementTypeId {
        self.element_type
    }

    /// Returns the logical parent when attached.
    pub const fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// Returns children in logical presentation order.
    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    /// Returns the retained border-box and content-box geometry.
    pub const fn layout(&self) -> Option<LayoutGeometry> {
        self.layout
    }

    /// Returns retained plain-text presentation when this is a text node.
    pub const fn text(&self) -> Option<&TextContent> {
        self.text.as_ref()
    }

    /// Returns the resolved inherited text style retained for native content.
    pub const fn text_style(&self) -> Option<&TextStyleSnapshot> {
        self.text_style.as_ref()
    }

    /// Returns the retained common accessibility semantics.
    pub const fn accessibility(&self) -> Option<&Accessibility> {
        self.accessibility.as_ref()
    }

    /// Returns retained background and border paint.
    pub const fn box_paint(&self) -> Option<&BoxPaint> {
        self.box_paint.as_ref()
    }

    /// Returns retained background image layers in front-to-back order.
    pub fn background_layers(&self) -> &[BackgroundLayer] {
        &self.background_layers
    }

    /// Returns retained visual effects.
    pub const fn visual_effects(&self) -> &VisualEffects {
        &self.visual_effects
    }

    /// Returns retained descendant overflow clipping.
    pub const fn clip(&self) -> Option<BoxClip> {
        self.clip
    }

    /// Returns the retained resolved transform matrix.
    pub const fn transform(&self) -> Option<Transform> {
        self.transform
    }

    /// Returns retained group opacity.
    pub const fn opacity(&self) -> Option<f32> {
        self.opacity
    }

    /// Returns retained paint visibility.
    pub const fn visibility(&self) -> Option<Visibility> {
        self.visibility
    }

    /// Returns retained sibling stacking key.
    pub const fn z_order(&self) -> Option<i32> {
        self.z_order
    }

    /// Returns retained event subscription bits.
    pub const fn event_mask(&self) -> Option<u64> {
        self.event_mask
    }

    /// Returns retained Host hit-test behavior.
    pub const fn hit_test(&self) -> Option<HitTestBehavior> {
        self.hit_test
    }

    /// Returns the retained resolved pointing-device cursor.
    pub const fn cursor(&self) -> Option<&Cursor> {
        self.cursor.as_ref()
    }

    /// Returns the latest Host-owned native scroll position.
    pub const fn host_scroll_offset(&self) -> [f32; 2] {
        self.host_scroll_offset
    }
}

/// A rejected scene mutation or frame-lifecycle transition.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneError {
    /// A mutation or second preparation was attempted while a frame is pending.
    FramePending,
    /// Acceptance or discard was attempted without a prepared frame.
    NoPendingFrame,
    /// Renderer accepted a revision other than the prepared target.
    AcceptedRevisionMismatch {
        /// Prepared target revision.
        expected: u64,
        /// Revision reported by the receiver.
        received: u64,
    },
    /// A node reference is not live in this scene.
    UnknownNode {
        /// Missing node.
        node: NodeId,
    },
    /// An insertion tried to attach a node that already has a parent.
    ChildAlreadyAttached {
        /// Child being inserted.
        child: NodeId,
        /// Existing parent.
        parent: NodeId,
    },
    /// A remove or move operation named a node outside the parent's direct children.
    NotDirectChild {
        /// Expected parent.
        parent: NodeId,
        /// Node that is not its direct child.
        child: NodeId,
    },
    /// A child position exceeded the resulting child-list length.
    ChildIndexOutOfBounds {
        /// Parent whose list was addressed.
        parent: NodeId,
        /// Requested position.
        index: u32,
        /// Maximum accepted insertion position.
        len: usize,
    },
    /// An insertion would introduce a parent cycle.
    TreeCycle {
        /// Requested parent.
        parent: NodeId,
        /// Requested child.
        child: NodeId,
    },
    /// Opacity was non-finite or outside `0.0..=1.0`.
    InvalidOpacity {
        /// Invalid opacity.
        opacity: f32,
    },
    /// Layout or transform contained NaN or infinity.
    NonFiniteNumber,
    /// Plain-text presentation contained invalid shaping inputs.
    InvalidText {
        /// Stable invalid-input category.
        error: TextContentError,
    },
    /// Background or border paint contained an invalid value.
    InvalidBoxPaint,
    /// One or more retained background image layers were invalid.
    InvalidBackgroundLayers,
    /// One or more visual-effect values were invalid.
    InvalidVisualEffects,
    /// The scene cannot allocate another node identifier.
    NodeIdExhausted,
    /// The scene cannot advance its accepted revision.
    RevisionExhausted,
    /// The scene cannot allocate another diagnostic frame identifier.
    FrameIdExhausted,
    /// The scene cannot rotate to another recovery epoch.
    SceneEpochExhausted,
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Whisker scene error: {self:?}")
    }
}

impl Error for SceneError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DirtySlot {
    Layout(NodeId),
    BoxPaint(NodeId),
    BackgroundLayers(NodeId),
    VisualEffects(NodeId),
    Clip(NodeId),
    Transform(NodeId),
    Opacity(NodeId),
    Visibility(NodeId),
    ZOrder(NodeId),
    Text(NodeId),
    TextStyle(NodeId),
    Accessibility(NodeId),
    Property(NodeId, PropertyId),
    EventMask(NodeId),
    HitTest(NodeId),
    Cursor(NodeId),
    Pointer(NodeId, PointerId),
}

#[derive(Clone, Debug, Default)]
struct ChangeJournal {
    operations: Vec<Operation>,
    coalesced: FxHashMap<DirtySlot, usize>,
}

impl ChangeJournal {
    fn push_barrier(&mut self, operation: Operation) {
        self.coalesced.clear();
        self.operations.push(operation);
    }

    fn push_coalesced(&mut self, slot: DirtySlot, operation: Operation) {
        if let Some(index) = self.coalesced.get(&slot).copied() {
            self.operations[index] = operation;
        } else {
            let index = self.operations.len();
            self.operations.push(operation);
            self.coalesced.insert(slot, index);
        }
    }

    fn clear(&mut self) {
        self.operations.clear();
        self.coalesced.clear();
    }
}

/// Host-independent retained scene for one surface.
///
/// The scene begins in snapshot mode. After a frame is prepared, mutations are
/// rejected until the caller accepts or discards it. This makes clearing the
/// journal on acceptance lossless without requiring a second concurrent dirty
/// generation.
#[derive(Clone, Debug)]
pub struct Scene {
    surface: SurfaceId,
    protocol: ProtocolVersion,
    scene_epoch: u32,
    accepted_revision: u64,
    next_node_id: u64,
    next_frame_id: u64,
    needs_snapshot: bool,
    nodes: BTreeMap<NodeId, Arc<SceneNode>>,
    pointer_captures: BTreeMap<PointerId, NodeId>,
    journal: ChangeJournal,
    pending: Option<FramePacket>,
    deferred: BTreeMap<NodeId, DeferredPresentation>,
    display_scale: f32,
}

/// Property values held back from the Host because they would not change any pixel.
///
/// The retained node always stores the exact requested value; this records what the Host was last
/// sent. A value that stops changing is sent exactly on the following frame, so an animation's
/// final pose is never left a fraction of a pixel off.
#[derive(Clone, Copy, Debug, Default)]
struct DeferredPresentation {
    transform: Option<Transform>,
    opacity: Option<f32>,
    touched: bool,
}

/// Distance, in physical pixels, a node's corners may be from where the Host shows them while its
/// transform keeps changing.
const DEFERRED_DISTANCE: f32 = 0.25;
/// Largest change of a linear matrix entry a Host is not sent while it keeps changing.
///
/// The corners do not bound descendants that overflow the node, or any descendant of an empty one.
const DEFERRED_LINEAR: f32 = 1.0e-4;

/// True when no entry changed by an amount that grows visibly outside the node's own box.
///
/// Projective entries must be equal because their effect scales with the square of the distance.
fn transform_entries_close(sent: &Transform, next: &Transform) -> bool {
    sent.0
        .iter()
        .zip(next.0.iter())
        .enumerate()
        .all(|(index, (a, b))| match index {
            12 | 13 => true,
            3 | 7 | 15 => a == b,
            _ => (a - b).abs() < DEFERRED_LINEAR,
        })
}

/// Maps a point on the local plane, or returns NaN for a point behind the viewer.
fn project(transform: &Transform, [x, y]: [f32; 2]) -> [f32; 2] {
    let matrix = &transform.0;
    let w = matrix[3] * x + matrix[7] * y + matrix[15];
    if w <= 0.0 {
        return [f32::NAN; 2];
    }
    [
        (matrix[0] * x + matrix[4] * y + matrix[12]) / w,
        (matrix[1] * x + matrix[5] * y + matrix[13]) / w,
    ]
}

/// True when both opacities composite to the same 8-bit alpha.
fn opacity_visually_equal(sent: f32, next: f32) -> bool {
    (sent * 255.0).round() == (next * 255.0).round() && (sent == 0.0) == (next == 0.0)
}

impl Scene {
    /// Creates an empty scene that will emit a snapshot on its first frame.
    pub fn new(surface: SurfaceId) -> Self {
        Self::with_protocol(surface, ProtocolVersion::CURRENT)
    }

    /// Creates an empty scene using the version selected with its Host.
    pub fn with_protocol(surface: SurfaceId, protocol: ProtocolVersion) -> Self {
        Self {
            surface,
            protocol,
            scene_epoch: 1,
            accepted_revision: 0,
            next_node_id: 1,
            next_frame_id: 1,
            needs_snapshot: true,
            nodes: BTreeMap::new(),
            pointer_captures: BTreeMap::new(),
            journal: ChangeJournal::default(),
            pending: None,
            deferred: BTreeMap::new(),
            display_scale: 1.0,
        }
    }

    /// Returns the destination surface.
    pub const fn surface(&self) -> SurfaceId {
        self.surface
    }

    /// Returns the current scene epoch.
    pub const fn scene_epoch(&self) -> u32 {
        self.scene_epoch
    }

    /// Returns the last renderer-accepted revision.
    pub const fn accepted_revision(&self) -> u64 {
        self.accepted_revision
    }

    /// Returns the number of live retained nodes.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns a retained node when it is live.
    pub fn node(&self, node: NodeId) -> Option<&SceneNode> {
        self.nodes.get(&node).map(Arc::as_ref)
    }

    /// Retains an immutable node snapshot without copying its content or geometry.
    pub fn node_snapshot(&self, node: NodeId) -> Option<Arc<SceneNode>> {
        self.nodes.get(&node).cloned()
    }

    /// Returns the node currently retaining one pointer capture.
    pub fn pointer_capture_target(&self, pointer: PointerId) -> Option<NodeId> {
        self.pointer_captures.get(&pointer).copied()
    }

    /// Returns whether any pointer capture is retained.
    pub fn has_pointer_captures(&self) -> bool {
        !self.pointer_captures.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn set_scene_epoch_for_tests(&mut self, scene_epoch: u32) {
        self.scene_epoch = scene_epoch;
    }

    /// Returns whether a snapshot, mutation, command, or retry needs a frame.
    pub fn has_pending_work(&self) -> bool {
        self.pending.is_some()
            || self.needs_snapshot
            || !self.journal.operations.is_empty()
            || !self.deferred.is_empty()
    }

    /// Returns whether a value was held back from the Host and still has to be sent exactly.
    pub fn has_deferred_presentation(&self) -> bool {
        !self.deferred.is_empty()
    }

    /// Sets how many physical pixels the display has per logical pixel.
    ///
    /// The scene uses this only to decide whether a transform change is too small to see, so
    /// changing it does not produce a frame. It is `1.0` until set.
    pub fn set_display_scale(&mut self, scale: f32) {
        self.display_scale = scale;
    }

    /// True when `next` shows every corner of `node` within [`DEFERRED_DISTANCE`] of where `sent`
    /// does, after the transforms of its ancestors.
    fn transform_visually_equal(&self, node: NodeId, sent: &Transform, next: &Transform) -> bool {
        let mut current = &self.nodes[&node];
        let Some(layout) = current.layout else {
            return false;
        };
        if !transform_entries_close(sent, next) {
            return false;
        }
        let [width, height] = [layout.border_box.width, layout.border_box.height];
        let mut corners = [[0.0, 0.0], [width, 0.0], [0.0, height], [width, height]]
            .map(|corner| [project(sent, corner), project(next, corner)]);
        while let Some(parent) = current.parent {
            let parent = &self.nodes[&parent];
            let origin = current.layout.unwrap_or_default().border_box;
            let scroll = parent.host_scroll_offset;
            let transform = parent.transform.unwrap_or(Transform::IDENTITY);
            for [x, y] in corners.as_flattened_mut() {
                [*x, *y] = project(
                    &transform,
                    [*x + origin.x - scroll[0], *y + origin.y - scroll[1]],
                );
            }
            current = parent;
        }
        // A NaN corner fails the comparison, so it is never held back.
        corners.iter().all(|[sent, next]| {
            (sent[0] - next[0]).hypot(sent[1] - next[1]) * self.display_scale < DEFERRED_DISTANCE
        })
    }

    fn clear_deferred_transform(&mut self, node: NodeId) {
        if let Some(deferred) = self.deferred.get_mut(&node) {
            deferred.transform = None;
            if deferred.opacity.is_none() {
                self.deferred.remove(&node);
            }
        }
    }

    fn clear_deferred_opacity(&mut self, node: NodeId) {
        if let Some(deferred) = self.deferred.get_mut(&node) {
            deferred.opacity = None;
            if deferred.transform.is_none() {
                self.deferred.remove(&node);
            }
        }
    }

    /// Sends the exact value of every held-back property that did not change since the previous
    /// frame, and starts a new frame of change tracking for the rest.
    fn settle_deferred(&mut self) {
        if self.deferred.is_empty() {
            return;
        }
        let deferred = std::mem::take(&mut self.deferred);
        for (node, mut entry) in deferred {
            let Some(state) = self.nodes.get(&node) else {
                continue;
            };
            if entry.touched {
                entry.touched = false;
                self.deferred.insert(node, entry);
                continue;
            }
            if let (Some(_), Some(transform)) = (entry.transform, state.transform) {
                self.journal.push_coalesced(
                    DirtySlot::Transform(node),
                    Operation::SetTransform { node, transform },
                );
            }
            if let (Some(_), Some(opacity)) = (entry.opacity, state.opacity) {
                self.journal.push_coalesced(
                    DirtySlot::Opacity(node),
                    Operation::SetOpacity { node, opacity },
                );
            }
        }
    }

    /// Returns whether a prepared frame is waiting for acceptance or discard.
    pub fn has_prepared_frame(&self) -> bool {
        self.pending.is_some()
    }

    /// Creates an unattached retained node and returns its epoch-unique ID.
    pub fn create_node(&mut self, element_type: ElementTypeId) -> Result<NodeId, SceneError> {
        self.ensure_mutable()?;
        let node = NodeId::new(self.next_node_id).ok_or(SceneError::NodeIdExhausted)?;
        self.next_node_id = self.next_node_id.checked_add(1).unwrap_or(0);
        self.nodes
            .insert(node, Arc::new(SceneNode::new(element_type)));
        self.journal
            .push_barrier(Operation::CreateNode { node, element_type });
        Ok(node)
    }

    /// Deletes a node and its complete retained subtree.
    pub fn delete_node(&mut self, node: NodeId) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        let state = self.require_node(node)?.clone();
        if let Some(parent) = state.parent {
            self.nodes
                .get_mut(&parent)
                .map(Arc::make_mut)
                .expect("attached parent remains live")
                .children
                .retain(|candidate| *candidate != node);
        }
        let mut pending = vec![node];
        while let Some(current) = pending.pop() {
            let removed = self
                .nodes
                .remove(&current)
                .expect("retained subtree is internally complete");
            pending.extend(removed.children.iter().copied());
        }
        self.pointer_captures
            .retain(|_, target| self.nodes.contains_key(target));
        self.journal.push_barrier(Operation::DeleteNode { node });
        Ok(())
    }

    /// Attaches an unattached child at an index.
    pub fn insert_child(
        &mut self,
        parent: NodeId,
        child: NodeId,
        index: u32,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        let len = self.require_node(parent)?.children.len();
        let child_state = self.require_node(child)?;
        if let Some(existing) = child_state.parent {
            return Err(SceneError::ChildAlreadyAttached {
                child,
                parent: existing,
            });
        }
        if parent == child || self.is_descendant(child, parent) {
            return Err(SceneError::TreeCycle { parent, child });
        }
        let index = index as usize;
        if index > len {
            return Err(SceneError::ChildIndexOutOfBounds {
                parent,
                index: index as u32,
                len,
            });
        }
        self.nodes
            .get_mut(&parent)
            .map(Arc::make_mut)
            .expect("parent checked above")
            .children
            .insert(index, child);
        self.nodes
            .get_mut(&child)
            .map(Arc::make_mut)
            .expect("child checked above")
            .parent = Some(parent);
        self.journal.push_barrier(Operation::InsertChild {
            parent,
            child,
            index: index as u32,
        });
        Ok(())
    }

    /// Detaches a direct child without deleting it.
    pub fn remove_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        self.require_direct_child(parent, child)?;
        let children = &mut self
            .nodes
            .get_mut(&parent)
            .map(Arc::make_mut)
            .expect("parent checked above")
            .children;
        let position = children
            .iter()
            .position(|candidate| *candidate == child)
            .expect("parent link and child list agree");
        children.remove(position);
        self.nodes
            .get_mut(&child)
            .map(Arc::make_mut)
            .expect("child checked above")
            .parent = None;
        self.journal
            .push_barrier(Operation::RemoveChild { parent, child });
        Ok(())
    }

    /// Moves a direct child within its current parent.
    pub fn move_child(
        &mut self,
        parent: NodeId,
        child: NodeId,
        index: u32,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        self.require_direct_child(parent, child)?;
        let children = &mut self
            .nodes
            .get_mut(&parent)
            .map(Arc::make_mut)
            .expect("parent checked above")
            .children;
        let old_index = children
            .iter()
            .position(|candidate| *candidate == child)
            .expect("parent link and child list agree");
        children.remove(old_index);
        let index = index as usize;
        if index > children.len() {
            children.insert(old_index, child);
            return Err(SceneError::ChildIndexOutOfBounds {
                parent,
                index: index as u32,
                len: children.len() - 1,
            });
        }
        children.insert(index, child);
        self.journal.push_barrier(Operation::MoveChild {
            parent,
            child,
            index: index as u32,
        });
        Ok(())
    }

    /// Sets resolved layout when it differs from retained state.
    pub fn set_layout(
        &mut self,
        node: NodeId,
        geometry: impl Into<LayoutGeometry>,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        let geometry = geometry.into();
        if !geometry.is_valid() {
            return Err(SceneError::NonFiniteNumber);
        }
        if self.require_node(node)?.layout == Some(geometry) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .layout = Some(geometry);
        self.journal.push_coalesced(
            DirtySlot::Layout(node),
            Operation::SetLayout { node, geometry },
        );
        Ok(())
    }

    /// Sets background and border paint when it differs from retained state.
    pub fn set_box_paint(&mut self, node: NodeId, paint: BoxPaint) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if !paint.validate() {
            return Err(SceneError::InvalidBoxPaint);
        }
        if self.require_node(node)?.box_paint.as_ref() == Some(&paint) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .box_paint = Some(paint.clone());
        self.journal.push_coalesced(
            DirtySlot::BoxPaint(node),
            Operation::SetBoxPaint { node, paint },
        );
        Ok(())
    }

    /// Sets the ordered background image layers when they differ from retained
    /// state. An empty list clears every image while preserving box color.
    pub fn set_background_layers(
        &mut self,
        node: NodeId,
        layers: Vec<BackgroundLayer>,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if !layers.iter().all(BackgroundLayer::validate) {
            return Err(SceneError::InvalidBackgroundLayers);
        }
        if self.require_node(node)?.background_layers == layers {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .background_layers = layers.clone();
        self.journal.push_coalesced(
            DirtySlot::BackgroundLayers(node),
            Operation::SetBackgroundLayers { node, layers },
        );
        Ok(())
    }

    /// Sets resolved visual effects when they differ from retained state.
    pub fn set_visual_effects(
        &mut self,
        node: NodeId,
        effects: VisualEffects,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if !effects.validate() {
            return Err(SceneError::InvalidVisualEffects);
        }
        if self.require_node(node)?.visual_effects == effects {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .visual_effects = effects.clone();
        self.journal.push_coalesced(
            DirtySlot::VisualEffects(node),
            Operation::SetVisualEffects { node, effects },
        );
        Ok(())
    }

    /// Sets descendant overflow clipping when it differs from retained state.
    pub fn set_clip(&mut self, node: NodeId, clip: BoxClip) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self.require_node(node)?.clip == Some(clip) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .clip = Some(clip);
        self.journal
            .push_coalesced(DirtySlot::Clip(node), Operation::SetClip { node, clip });
        Ok(())
    }

    /// Sets a resolved transform when it differs from retained state.
    pub fn set_transform(&mut self, node: NodeId, transform: Transform) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if !transform.0.into_iter().all(f32::is_finite) {
            return Err(SceneError::NonFiniteNumber);
        }
        let retained = self.require_node(node)?.transform;
        if retained == Some(transform) {
            return Ok(());
        }
        let sent = self
            .deferred
            .get(&node)
            .and_then(|deferred| deferred.transform)
            .or(retained);
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .transform = Some(transform);
        if let Some(sent) = sent.filter(|sent| {
            !self.needs_snapshot && self.transform_visually_equal(node, sent, &transform)
        }) {
            let deferred = self.deferred.entry(node).or_default();
            deferred.transform = Some(sent);
            deferred.touched = true;
            return Ok(());
        }
        self.clear_deferred_transform(node);
        self.journal.push_coalesced(
            DirtySlot::Transform(node),
            Operation::SetTransform { node, transform },
        );
        Ok(())
    }

    /// Sets resolved opacity when it differs from retained state.
    pub fn set_opacity(&mut self, node: NodeId, opacity: f32) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err(SceneError::InvalidOpacity { opacity });
        }
        let retained = self.require_node(node)?.opacity;
        if retained == Some(opacity) {
            return Ok(());
        }
        let sent = self
            .deferred
            .get(&node)
            .and_then(|deferred| deferred.opacity)
            .or(retained);
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .opacity = Some(opacity);
        if let Some(sent) =
            sent.filter(|sent| !self.needs_snapshot && opacity_visually_equal(*sent, opacity))
        {
            let deferred = self.deferred.entry(node).or_default();
            deferred.opacity = Some(sent);
            deferred.touched = true;
            return Ok(());
        }
        self.clear_deferred_opacity(node);
        self.journal.push_coalesced(
            DirtySlot::Opacity(node),
            Operation::SetOpacity { node, opacity },
        );
        Ok(())
    }

    /// Sets resolved visibility when it differs from retained state.
    pub fn set_visibility(
        &mut self,
        node: NodeId,
        visibility: Visibility,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self.require_node(node)?.visibility == Some(visibility) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .visibility = Some(visibility);
        self.journal.push_coalesced(
            DirtySlot::Visibility(node),
            Operation::SetVisibility { node, visibility },
        );
        Ok(())
    }

    /// Sets resolved stacking order when it differs from retained state.
    pub fn set_z_order(&mut self, node: NodeId, z_order: i32) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self.require_node(node)?.z_order == Some(z_order) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .z_order = Some(z_order);
        self.journal.push_coalesced(
            DirtySlot::ZOrder(node),
            Operation::SetZOrder { node, z_order },
        );
        Ok(())
    }

    /// Sets plain-text presentation when it differs from retained state.
    pub fn set_text(&mut self, node: NodeId, content: TextContent) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        content
            .validate()
            .map_err(|error| SceneError::InvalidText { error })?;
        if self.require_node(node)?.text.as_ref() == Some(&content) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .text = Some(content.clone());
        self.journal
            .push_coalesced(DirtySlot::Text(node), Operation::SetText { node, content });
        Ok(())
    }

    /// Sets a resolved inherited text-style snapshot when it differs from
    /// retained state.
    pub fn set_text_style(
        &mut self,
        node: NodeId,
        style: TextStyleSnapshot,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        style
            .validate()
            .map_err(|error| SceneError::InvalidText { error })?;
        if self.require_node(node)?.text_style.as_ref() == Some(&style) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .text_style = Some(style.clone());
        self.journal.push_coalesced(
            DirtySlot::TextStyle(node),
            Operation::SetTextStyle { node, style },
        );
        Ok(())
    }

    /// Sets a typed property when it differs from retained state.
    pub fn set_property(
        &mut self,
        node: NodeId,
        property: PropertyId,
        value: WhiskerValue,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self.require_node(node)?.properties.get(&property) == Some(&value) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .properties
            .insert(property, value.clone());
        self.journal.push_coalesced(
            DirtySlot::Property(node, property),
            Operation::SetProperty {
                node,
                property,
                value,
            },
        );
        Ok(())
    }

    /// Clears a typed property when it is present.
    pub fn clear_property(&mut self, node: NodeId, property: PropertyId) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self
            .nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .ok_or(SceneError::UnknownNode { node })?
            .properties
            .remove(&property)
            .is_none()
        {
            return Ok(());
        }
        self.journal.push_coalesced(
            DirtySlot::Property(node, property),
            Operation::ClearProperty { node, property },
        );
        Ok(())
    }

    /// Sets a node's event subscription mask.
    pub fn set_event_mask(&mut self, node: NodeId, event_mask: u64) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self.require_node(node)?.event_mask == Some(event_mask) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .event_mask = Some(event_mask);
        self.journal.push_coalesced(
            DirtySlot::EventMask(node),
            Operation::SetEventMask { node, event_mask },
        );
        Ok(())
    }

    /// Replaces a node's common accessibility semantics.
    pub fn set_accessibility(
        &mut self,
        node: NodeId,
        accessibility: Accessibility,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self.require_node(node)?.accessibility.as_ref() == Some(&accessibility) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .accessibility = Some(accessibility.clone());
        self.journal.push_coalesced(
            DirtySlot::Accessibility(node),
            Operation::SetAccessibility {
                node,
                accessibility,
            },
        );
        Ok(())
    }

    /// Sets a node's Host hit-test participation.
    pub fn set_hit_test(
        &mut self,
        node: NodeId,
        behavior: HitTestBehavior,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self.require_node(node)?.hit_test == Some(behavior) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .hit_test = Some(behavior);
        self.journal.push_coalesced(
            DirtySlot::HitTest(node),
            Operation::SetHitTest { node, behavior },
        );
        Ok(())
    }

    /// Updates transient Host-owned scroll state without producing a frame operation.
    ///
    /// Native scrolling advances independently of frame delivery. Retaining its
    /// latest logical offset keeps Rust input routing aligned with the pixels the
    /// Host currently presents while leaving Rust-authored layout unchanged.
    pub fn update_host_scroll_offset(
        &mut self,
        node: NodeId,
        offset: [f32; 2],
    ) -> Result<(), SceneError> {
        if !offset.into_iter().all(f32::is_finite) {
            return Err(SceneError::NonFiniteNumber);
        }
        self.require_node(node)?;
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .host_scroll_offset = offset;
        Ok(())
    }

    /// Sets a node's resolved pointing-device cursor.
    pub fn set_cursor(&mut self, node: NodeId, cursor: Cursor) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        if self.require_node(node)?.cursor.as_ref() == Some(&cursor) {
            return Ok(());
        }
        self.nodes
            .get_mut(&node)
            .map(Arc::make_mut)
            .expect("node checked above")
            .cursor = Some(cursor.clone());
        self.journal.push_coalesced(
            DirtySlot::Cursor(node),
            Operation::SetCursor { node, cursor },
        );
        Ok(())
    }

    /// Captures a pointer when it is not already captured by this node.
    pub fn set_pointer_capture(
        &mut self,
        node: NodeId,
        pointer: PointerId,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        self.require_node(node)?;
        if self.pointer_captures.get(&pointer) == Some(&node) {
            return Ok(());
        }
        self.pointer_captures.insert(pointer, node);
        self.journal.push_coalesced(
            DirtySlot::Pointer(node, pointer),
            Operation::SetPointerCapture { node, pointer },
        );
        Ok(())
    }

    /// Releases a pointer when it is currently captured by this node.
    pub fn release_pointer_capture(
        &mut self,
        node: NodeId,
        pointer: PointerId,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        self.require_node(node)?;
        if self.pointer_captures.get(&pointer) != Some(&node) {
            return Ok(());
        }
        self.pointer_captures.remove(&pointer);
        self.journal.push_coalesced(
            DirtySlot::Pointer(node, pointer),
            Operation::ReleasePointerCapture { node, pointer },
        );
        Ok(())
    }

    /// Releases every captured pointer.
    pub fn release_pointer_captures(&mut self) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        for (pointer, node) in std::mem::take(&mut self.pointer_captures) {
            self.journal.push_coalesced(
                DirtySlot::Pointer(node, pointer),
                Operation::ReleasePointerCapture { node, pointer },
            );
        }
        Ok(())
    }

    /// Queues an element command after preceding visual mutations.
    pub fn invoke_command(
        &mut self,
        node: NodeId,
        command: CommandId,
        arguments: WhiskerValue,
    ) -> Result<(), SceneError> {
        self.ensure_mutable()?;
        self.require_node(node)?;
        self.journal.push_barrier(Operation::InvokeCommand {
            node,
            command,
            arguments,
        });
        Ok(())
    }

    /// Prepares the next snapshot or delta and keeps it pending.
    ///
    /// Returns `Ok(None)` when the accepted scene is idle. Repeated calls while
    /// a packet is pending return [`SceneError::FramePending`]; the caller must
    /// first accept or discard that packet.
    pub fn prepare_frame(
        &mut self,
        viewport_epoch: u32,
    ) -> Result<Option<&FramePacket>, SceneError> {
        if self.pending.is_some() {
            return Err(SceneError::FramePending);
        }
        if self.needs_snapshot {
            // A snapshot carries every retained value exactly.
            self.deferred.clear();
        } else {
            self.settle_deferred();
        }
        if !self.needs_snapshot && self.journal.operations.is_empty() {
            return Ok(None);
        }
        let target_revision = self
            .accepted_revision
            .checked_add(1)
            .ok_or(SceneError::RevisionExhausted)?;
        let frame_id = self.next_frame_id;
        self.next_frame_id = self
            .next_frame_id
            .checked_add(1)
            .ok_or(SceneError::FrameIdExhausted)?;
        let mode = if self.needs_snapshot {
            FrameMode::Snapshot
        } else {
            FrameMode::Delta
        };
        let operations = if mode == FrameMode::Snapshot {
            self.snapshot_operations()
        } else {
            self.delta_operations()
        };
        self.pending = Some(FramePacket {
            header: FrameHeader {
                version: self.protocol,
                surface: self.surface,
                scene_epoch: self.scene_epoch,
                frame_id,
                base_revision: if mode == FrameMode::Snapshot {
                    0
                } else {
                    self.accepted_revision
                },
                target_revision,
                viewport_epoch,
                mode,
            },
            operations,
        });
        Ok(self.pending.as_ref())
    }

    /// Commits the pending packet after renderer acceptance.
    pub fn accept_pending(&mut self, revision: u64) -> Result<(), SceneError> {
        let expected = self
            .pending
            .as_ref()
            .ok_or(SceneError::NoPendingFrame)?
            .header
            .target_revision;
        if revision != expected {
            return Err(SceneError::AcceptedRevisionMismatch {
                expected,
                received: revision,
            });
        }
        self.accepted_revision = revision;
        self.pending = None;
        self.needs_snapshot = false;
        self.journal.clear();
        Ok(())
    }

    /// Discards a prepared packet after a transport or renderer failure.
    ///
    /// Retained mutations remain dirty, so the next preparation retries the
    /// same semantic work with a new diagnostic frame ID.
    pub fn discard_pending(&mut self) -> Result<(), SceneError> {
        self.pending.take().ok_or(SceneError::NoPendingFrame)?;
        Ok(())
    }

    /// Switches the next frame to a full snapshot with a new scene epoch.
    ///
    /// This is called after a renderer returns `NeedSnapshot`. Any pending
    /// delta is discarded, while retained state and queued commands remain.
    pub fn require_snapshot(&mut self) -> Result<(), SceneError> {
        self.pending = None;
        // A snapshot rebuilds the Host presentation from protocol state. Scroll
        // offsets are Host-owned transient state and are deliberately absent
        // from snapshot operations, so the rebuilt native views start at zero.
        // Reset the Rust mirror at the same recovery boundary to keep hit
        // testing aligned with the pixels the Host presents.
        for node in self.nodes.values_mut() {
            Arc::make_mut(node).host_scroll_offset = [0.0; 2];
        }
        if !self.needs_snapshot {
            self.scene_epoch = self
                .scene_epoch
                .checked_add(1)
                .ok_or(SceneError::SceneEpochExhausted)?;
            self.needs_snapshot = true;
        }
        Ok(())
    }

    fn ensure_mutable(&self) -> Result<(), SceneError> {
        if self.pending.is_some() {
            Err(SceneError::FramePending)
        } else {
            Ok(())
        }
    }

    fn require_node(&self, node: NodeId) -> Result<&SceneNode, SceneError> {
        self.nodes
            .get(&node)
            .map(Arc::as_ref)
            .ok_or(SceneError::UnknownNode { node })
    }

    fn require_direct_child(&self, parent: NodeId, child: NodeId) -> Result<(), SceneError> {
        self.require_node(parent)?;
        let child_state = self.require_node(child)?;
        if child_state.parent != Some(parent) {
            return Err(SceneError::NotDirectChild { parent, child });
        }
        Ok(())
    }

    fn is_descendant(&self, ancestor: NodeId, candidate: NodeId) -> bool {
        let mut cursor = Some(candidate);
        while let Some(node) = cursor {
            if node == ancestor {
                return true;
            }
            cursor = self.nodes.get(&node).and_then(|entry| entry.parent);
        }
        false
    }

    /// Omits the members of deleted Views, because Hosts apply members after the other operations.
    fn delta_operations(&self) -> Vec<Operation> {
        let journal = &self.journal.operations;
        let mut operations = Vec::with_capacity(journal.len());
        operations.extend(
            journal
                .iter()
                .filter(|operation| match operation {
                    Operation::SetProperty { node, property, .. } => {
                        property.as_view_member().is_none() || self.nodes.contains_key(node)
                    }
                    Operation::InvokeCommand { node, command, .. } => {
                        command.as_view_member().is_none() || self.nodes.contains_key(node)
                    }
                    _ => true,
                })
                .cloned(),
        );
        operations
    }

    fn snapshot_operations(&self) -> Vec<Operation> {
        let mut operations = Vec::new();
        let mut nodes: Vec<_> = self.nodes.iter().collect();
        nodes.sort_unstable_by_key(|(node, _)| node.get());
        for (node, state) in nodes.iter().copied() {
            operations.push(Operation::CreateNode {
                node: *node,
                element_type: state.element_type,
            });
        }
        for (parent, state) in nodes.iter().copied() {
            for (index, child) in state.children.iter().enumerate() {
                operations.push(Operation::InsertChild {
                    parent: *parent,
                    child: *child,
                    index: index as u32,
                });
            }
        }
        for (node, state) in nodes {
            if let Some(geometry) = state.layout {
                operations.push(Operation::SetLayout {
                    node: *node,
                    geometry,
                });
            }
            if let Some(paint) = &state.box_paint {
                operations.push(Operation::SetBoxPaint {
                    node: *node,
                    paint: paint.clone(),
                });
            }
            if !state.background_layers.is_empty() {
                operations.push(Operation::SetBackgroundLayers {
                    node: *node,
                    layers: state.background_layers.clone(),
                });
            }
            if state.visual_effects != VisualEffects::default() {
                operations.push(Operation::SetVisualEffects {
                    node: *node,
                    effects: state.visual_effects.clone(),
                });
            }
            if let Some(clip) = state.clip {
                operations.push(Operation::SetClip { node: *node, clip });
            }
            if let Some(transform) = state.transform {
                operations.push(Operation::SetTransform {
                    node: *node,
                    transform,
                });
            }
            if let Some(opacity) = state.opacity {
                operations.push(Operation::SetOpacity {
                    node: *node,
                    opacity,
                });
            }
            if let Some(visibility) = state.visibility {
                operations.push(Operation::SetVisibility {
                    node: *node,
                    visibility,
                });
            }
            if let Some(z_order) = state.z_order {
                operations.push(Operation::SetZOrder {
                    node: *node,
                    z_order,
                });
            }
            if let Some(content) = &state.text {
                operations.push(Operation::SetText {
                    node: *node,
                    content: content.clone(),
                });
            }
            if let Some(style) = &state.text_style {
                operations.push(Operation::SetTextStyle {
                    node: *node,
                    style: style.clone(),
                });
            }
            if let Some(accessibility) = &state.accessibility {
                operations.push(Operation::SetAccessibility {
                    node: *node,
                    accessibility: accessibility.clone(),
                });
            }
            for (property, value) in &state.properties {
                operations.push(Operation::SetProperty {
                    node: *node,
                    property: *property,
                    value: value.clone(),
                });
            }
            if let Some(event_mask) = state.event_mask {
                operations.push(Operation::SetEventMask {
                    node: *node,
                    event_mask,
                });
            }
            if let Some(behavior) = state.hit_test {
                operations.push(Operation::SetHitTest {
                    node: *node,
                    behavior,
                });
            }
            if let Some(cursor) = &state.cursor {
                operations.push(Operation::SetCursor {
                    node: *node,
                    cursor: cursor.clone(),
                });
            }
        }
        for (pointer, node) in &self.pointer_captures {
            operations.push(Operation::SetPointerCapture {
                node: *node,
                pointer: *pointer,
            });
        }
        operations.extend(self.journal.operations.iter().filter_map(|operation| {
            let Operation::InvokeCommand { node, .. } = operation else {
                return None;
            };
            self.nodes.contains_key(node).then(|| operation.clone())
        }));
        operations
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FrameSink, RecordingRenderer};
    use whisker_protocol::{
        ApplyResult, BackgroundAttachment, BackgroundSize, BlendMode, BorderLineStyle, ImageRepeat,
        LayoutRect, MeasureFontFamily, MeasureFontStyle, MeasureLineHeight, MeasureTextDirection,
        MeasureTextOverflow, MeasureTextWrap, PaintBox, PaintColor, PaintCorners, PaintEdges,
        PaintImage, PaintLengthPercentage, PaintPosition, ResourceId, TextContentError,
        TextMeasurePayload, TextMeasureStyle, TextStyleSnapshot, ValidationError,
    };

    fn surface() -> SurfaceId {
        SurfaceId::new(1).expect("test surface")
    }

    fn node(value: u64) -> NodeId {
        NodeId::new(value).expect("test node")
    }

    fn element_type(value: u32) -> ElementTypeId {
        ElementTypeId::new(value).expect("test element type")
    }

    fn property(value: u32) -> PropertyId {
        PropertyId::new(value).expect("test property")
    }

    fn pointer(value: u64) -> PointerId {
        PointerId::new(value).expect("test pointer")
    }

    fn command(value: u32) -> CommandId {
        CommandId::new(value).expect("test command")
    }

    fn text_content(text: &str) -> TextContent {
        TextContent {
            paragraph: None,
            runs: Vec::new(),
            payload: TextMeasurePayload {
                runs: Vec::new(),
                attachments: Vec::new(),
                text: text.into(),
                style: TextMeasureStyle {
                    font_families: vec![MeasureFontFamily::System],
                    font_size: 14.0,
                    font_weight: 400,
                    font_style: MeasureFontStyle::Normal,
                    line_height: MeasureLineHeight::Normal,
                    letter_spacing: 0.0,
                    ..TextMeasureStyle::default()
                },
                locale: None,
                direction: MeasureTextDirection::Auto,
                alignment: whisker_protocol::MeasureTextAlignment::Start,
                indent: Default::default(),
                wrap: MeasureTextWrap::Wrap,
                word_break: Default::default(),
                max_lines: None,
                overflow: MeasureTextOverflow::Clip,
            },
            paint: whisker_protocol::TextPaint::default(),
            prepared_content: None,
        }
    }

    fn box_paint(color: &str) -> BoxPaint {
        let zero = PaintLengthPercentage::default();
        BoxPaint {
            background_color: PaintColor::Named(color.into()),
            border_widths: PaintEdges {
                top: zero,
                right: zero,
                bottom: zero,
                left: zero,
            },
            border_colors: PaintEdges {
                top: PaintColor::default(),
                right: PaintColor::default(),
                bottom: PaintColor::default(),
                left: PaintColor::default(),
            },
            border_styles: PaintEdges {
                top: BorderLineStyle::None,
                right: BorderLineStyle::None,
                bottom: BorderLineStyle::None,
                left: BorderLineStyle::None,
            },
            border_radii: PaintCorners {
                top_left: whisker_protocol::PaintCornerRadius::circular(zero),
                top_right: whisker_protocol::PaintCornerRadius::circular(zero),
                bottom_right: whisker_protocol::PaintCornerRadius::circular(zero),
                bottom_left: whisker_protocol::PaintCornerRadius::circular(zero),
            },
        }
    }

    fn resource_background(resource: u64) -> BackgroundLayer {
        BackgroundLayer {
            image: PaintImage::Resource(ResourceId::new(resource).unwrap()),
            position: PaintPosition::default(),
            size: BackgroundSize::Auto,
            repeat_x: ImageRepeat::Repeat,
            repeat_y: ImageRepeat::Repeat,
            origin: PaintBox::Padding,
            clip: PaintBox::Border,
            attachment: BackgroundAttachment::Scroll,
            blend_mode: BlendMode::Normal,
        }
    }

    fn prepared(scene: &mut Scene) -> FramePacket {
        scene
            .prepare_frame(7)
            .expect("prepare frame")
            .expect("scene has work")
            .clone()
    }

    fn present_and_accept(scene: &mut Scene, renderer: &mut RecordingRenderer) -> FramePacket {
        let packet = prepared(scene);
        let outcome = renderer.present(&packet).expect("valid engine packet");
        let revision = packet.header.target_revision;
        assert_eq!(outcome, ApplyResult::Accepted { revision });
        scene.accept_pending(revision).expect("matching acceptance");
        packet
    }

    fn initialized_scene() -> (Scene, RecordingRenderer, NodeId, NodeId) {
        let mut scene = Scene::new(surface());
        let root = scene.create_node(element_type(1)).expect("create root");
        let child = scene.create_node(element_type(2)).expect("create child");
        scene.insert_child(root, child, 0).expect("attach child");
        let mut renderer = RecordingRenderer::new(surface());
        present_and_accept(&mut scene, &mut renderer);
        (scene, renderer, root, child)
    }

    #[test]
    fn initial_snapshot_rebuilds_complete_retained_state() {
        let mut scene = Scene::new(surface());
        assert_eq!(scene.surface(), surface());
        assert_eq!(scene.scene_epoch(), 1);
        assert_eq!(scene.accepted_revision(), 0);
        assert!(scene.has_pending_work());

        let root = scene.create_node(element_type(1)).expect("create root");
        let child = scene.create_node(element_type(2)).expect("create child");
        scene.insert_child(root, child, 0).expect("attach child");
        let rect = LayoutRect {
            x: 1.0,
            y: 2.0,
            width: 300.0,
            height: 200.0,
        };
        scene.set_layout(root, rect).expect("layout");
        let paint = box_paint("navy");
        scene.set_box_paint(root, paint.clone()).expect("box paint");
        let background = resource_background(9);
        scene
            .set_background_layers(root, vec![background.clone()])
            .expect("background layers");
        let effects = VisualEffects {
            backdrop_blur: Some(12.0),
            ..VisualEffects::default()
        };
        scene
            .set_visual_effects(root, effects.clone())
            .expect("visual effects");
        let clip = BoxClip {
            horizontal: OverflowClip::Hidden,
            vertical: OverflowClip::Visible,
        };
        scene.set_clip(root, clip).expect("clip");
        scene
            .set_transform(root, Transform::IDENTITY)
            .expect("transform");
        scene.set_opacity(root, 0.75).expect("opacity");
        scene
            .set_visibility(root, Visibility::Visible)
            .expect("visibility");
        scene.set_z_order(root, -1).expect("z order");
        let text = text_content("hello");
        scene.set_text(root, text.clone()).expect("text");
        let text_style = TextStyleSnapshot::from(&text);
        scene
            .set_text_style(root, text_style.clone())
            .expect("text style");
        let accessibility = Accessibility::new()
            .label("Greeting")
            .role(whisker_protocol::AccessibilityRole::Header);
        scene
            .set_accessibility(root, accessibility.clone())
            .expect("accessibility");
        scene
            .set_property(root, property(1), WhiskerValue::String("red".into()))
            .expect("property");
        scene.set_event_mask(root, 3).expect("event mask");
        scene
            .set_hit_test(root, HitTestBehavior::BoxOnly)
            .expect("hit test");
        let cursor = whisker_protocol::Cursor {
            resources: Vec::new(),
            fallback: whisker_protocol::CursorKeyword::Grab,
        };
        scene.set_cursor(root, cursor.clone()).expect("cursor");
        scene
            .set_pointer_capture(root, pointer(1))
            .expect("pointer capture");
        scene
            .invoke_command(root, command(1), WhiskerValue::Array(Vec::new()))
            .expect("command");

        let root_state = scene.node(root).expect("root state");
        assert_eq!(root_state.element_type(), element_type(1));
        assert_eq!(root_state.parent(), None);
        assert_eq!(root_state.children(), &[child]);
        assert_eq!(root_state.layout(), Some(rect.into()));
        assert_eq!(root_state.text(), Some(&text));
        assert_eq!(root_state.text_style(), Some(&text_style));
        assert_eq!(root_state.accessibility(), Some(&accessibility));
        assert_eq!(root_state.box_paint(), Some(&paint));
        assert_eq!(root_state.visual_effects(), &effects);
        assert_eq!(root_state.clip(), Some(clip));
        assert_eq!(root_state.transform(), Some(Transform::IDENTITY));
        assert_eq!(root_state.opacity(), Some(0.75));
        assert_eq!(root_state.visibility(), Some(Visibility::Visible));
        assert_eq!(root_state.z_order(), Some(-1));
        assert_eq!(root_state.event_mask(), Some(3));
        assert_eq!(root_state.hit_test(), Some(HitTestBehavior::BoxOnly));
        assert_eq!(root_state.cursor(), Some(&cursor));
        assert_eq!(scene.node(child).expect("child state").parent(), Some(root));
        assert_eq!(scene.node_count(), 2);

        let mut renderer = RecordingRenderer::new(surface());
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(packet.header.mode, FrameMode::Snapshot);
        assert_eq!(packet.header.base_revision, 0);
        assert_eq!(packet.header.target_revision, 1);
        assert_eq!(packet.header.viewport_epoch, 7);
        assert_eq!(renderer.projection().node_count(), 2);
        assert_eq!(scene.accepted_revision(), 1);
        assert!(packet.operations.iter().any(|operation| {
            matches!(
                operation,
                Operation::SetBackgroundLayers { node, layers }
                    if *node == root && layers == std::slice::from_ref(&background)
            )
        }));
        assert!(packet.operations.iter().any(|operation| {
            matches!(
                operation,
                Operation::SetCursor { node, cursor: actual }
                    if *node == root && actual == &cursor
            )
        }));
        assert!(packet.operations.iter().any(|operation| {
            matches!(
                operation,
                Operation::SetVisualEffects { node, effects: actual }
                    if *node == root && actual == &effects
            )
        }));
        assert!(packet.operations.iter().any(|operation| {
            matches!(
                operation,
                Operation::SetTextStyle { node, style }
                    if *node == root && style == &text_style
            )
        }));
        assert!(packet.operations.iter().any(|operation| {
            matches!(
                operation,
                Operation::SetAccessibility { node, accessibility: actual }
                    if *node == root && actual == &accessibility
            )
        }));
        assert!(!scene.has_pending_work());
        assert_eq!(scene.prepare_frame(8).expect("idle frame"), None);
    }

    #[test]
    fn equal_values_are_idle_and_delta_values_coalesce_between_barriers() {
        let (mut scene, mut renderer, root, _) = initialized_scene();
        let first = LayoutRect {
            width: 10.0,
            height: 20.0,
            ..LayoutRect::default()
        };
        let second = LayoutRect {
            width: 30.0,
            height: 40.0,
            ..LayoutRect::default()
        };
        scene.set_layout(root, first).expect("first layout");
        scene.set_layout(root, second).expect("second layout");
        scene.set_layout(root, second).expect("equal layout");
        let first_paint = box_paint("red");
        let second_paint = box_paint("blue");
        scene
            .set_box_paint(root, first_paint)
            .expect("first box paint");
        scene
            .set_box_paint(root, second_paint.clone())
            .expect("coalesced box paint");
        scene
            .set_box_paint(root, second_paint)
            .expect("equal box paint");
        scene
            .set_background_layers(root, vec![resource_background(1)])
            .expect("first background");
        scene
            .set_background_layers(root, vec![resource_background(2)])
            .expect("coalesced background");
        scene
            .set_background_layers(root, vec![resource_background(2)])
            .expect("equal background");
        let effects = VisualEffects {
            backdrop_blur: Some(8.0),
            ..VisualEffects::default()
        };
        scene
            .set_visual_effects(root, effects.clone())
            .expect("visual effects");
        scene
            .set_visual_effects(root, effects)
            .expect("equal visual effects");
        let clip = BoxClip {
            horizontal: OverflowClip::Visible,
            vertical: OverflowClip::Hidden,
        };
        scene.set_clip(root, clip).expect("clip");
        scene.set_clip(root, clip).expect("equal clip");
        scene
            .set_transform(root, Transform::IDENTITY)
            .expect("transform");
        scene
            .set_transform(root, Transform::IDENTITY)
            .expect("equal transform");
        scene.set_opacity(root, 0.2).expect("first opacity");
        scene.set_opacity(root, 0.4).expect("coalesced opacity");
        scene.set_opacity(root, 0.4).expect("equal opacity");
        scene
            .set_visibility(root, Visibility::Hidden)
            .expect("visibility");
        scene
            .set_visibility(root, Visibility::Hidden)
            .expect("equal visibility");
        scene.set_z_order(root, 4).expect("z order");
        scene.set_z_order(root, 4).expect("equal z order");
        let text = text_content("updated");
        scene.set_text(root, text.clone()).expect("text");
        scene.set_text(root, text).expect("equal text");
        let mut first_text_style = TextStyleSnapshot::from(&text_content("first style"));
        let mut second_text_style = first_text_style.clone();
        first_text_style.paint.foreground = PaintColor::Named("red".into());
        second_text_style.paint.foreground = PaintColor::Named("blue".into());
        scene
            .set_text_style(root, first_text_style)
            .expect("first text style");
        scene
            .set_text_style(root, second_text_style.clone())
            .expect("coalesced text style");
        scene
            .set_text_style(root, second_text_style)
            .expect("equal text style");
        let accessibility = Accessibility::new().label("Updated");
        scene
            .set_accessibility(root, accessibility.clone())
            .expect("accessibility");
        scene
            .set_accessibility(root, accessibility)
            .expect("equal accessibility");
        scene
            .set_property(root, property(1), WhiskerValue::Int(1))
            .expect("first property");
        scene
            .set_property(root, property(1), WhiskerValue::Int(2))
            .expect("coalesced property");
        scene
            .set_property(root, property(1), WhiskerValue::Int(2))
            .expect("equal property");
        scene.set_event_mask(root, 7).expect("event mask");
        scene.set_event_mask(root, 7).expect("equal event mask");
        scene
            .set_hit_test(root, HitTestBehavior::DescendantsOnly)
            .expect("hit test");
        scene
            .set_hit_test(root, HitTestBehavior::DescendantsOnly)
            .expect("equal hit test");
        scene
            .set_pointer_capture(root, pointer(1))
            .expect("capture");
        scene
            .set_pointer_capture(root, pointer(1))
            .expect("equal capture");

        scene
            .invoke_command(root, command(1), WhiskerValue::Null)
            .expect("barrier command");
        scene.set_opacity(root, 0.8).expect("post-barrier opacity");

        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(packet.header.mode, FrameMode::Delta);
        assert_eq!(packet.header.base_revision, 1);
        assert_eq!(packet.header.target_revision, 2);
        assert_eq!(
            packet
                .operations
                .iter()
                .filter(|operation| matches!(operation, Operation::SetLayout { .. }))
                .count(),
            1
        );
        assert_eq!(
            packet
                .operations
                .iter()
                .filter(|operation| matches!(operation, Operation::SetOpacity { .. }))
                .count(),
            2
        );
        assert!(!scene.has_pending_work());
    }

    #[test]
    fn clear_and_pointer_release_coalesce_and_skip_absent_values() {
        let (mut scene, mut renderer, root, _) = initialized_scene();
        let property = property(1);
        let pointer = pointer(1);
        scene.clear_property(root, property).expect("absent clear");
        scene
            .release_pointer_capture(root, pointer)
            .expect("absent release");
        assert!(!scene.has_pending_work());

        scene
            .set_property(root, property, WhiskerValue::Bool(true))
            .expect("set property");
        assert_eq!(
            scene.node(root).unwrap().properties().get(&property),
            Some(&WhiskerValue::Bool(true))
        );
        scene
            .clear_property(root, property)
            .expect("clear property");
        assert!(
            !scene
                .node(root)
                .unwrap()
                .properties()
                .contains_key(&property)
        );
        scene
            .set_pointer_capture(root, pointer)
            .expect("capture pointer");
        scene
            .release_pointer_capture(root, pointer)
            .expect("release pointer");
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(
            packet.operations,
            vec![
                Operation::ClearProperty {
                    node: root,
                    property,
                },
                Operation::ReleasePointerCapture {
                    node: root,
                    pointer,
                },
            ]
        );
    }

    fn translate(x: f32, y: f32) -> Transform {
        let mut transform = Transform::IDENTITY;
        transform.0[12] = x;
        transform.0[13] = y;
        transform
    }

    fn laid_out_scene() -> (Scene, RecordingRenderer, NodeId, NodeId) {
        let (mut scene, mut renderer, root, child) = initialized_scene();
        let rect = |x, y, width, height| LayoutRect {
            x,
            y,
            width,
            height,
        };
        scene
            .set_layout(root, rect(0.0, 0.0, 400.0, 800.0))
            .expect("root layout");
        scene
            .set_layout(child, rect(50.0, 100.0, 300.0, 200.0))
            .expect("child layout");
        present_and_accept(&mut scene, &mut renderer);
        (scene, renderer, root, child)
    }

    /// Shows `from`, then changes to `to` and returns whether the change was held back.
    fn is_held_back(
        scene: &mut Scene,
        renderer: &mut RecordingRenderer,
        node: NodeId,
        from: Transform,
        to: Transform,
    ) -> bool {
        // A snapshot sends `from` exactly whatever was shown before.
        scene.require_snapshot().expect("snapshot");
        scene.set_transform(node, from).expect("from");
        present_and_accept(scene, renderer);
        scene.set_transform(node, to).expect("to");
        scene.has_deferred_presentation()
    }

    #[test]
    fn sub_pixel_motion_is_held_back_and_sent_exactly_once_it_stops() {
        let (mut scene, mut renderer, _, child) = laid_out_scene();
        scene
            .set_transform(child, translate(0.0, 10.0))
            .expect("start");
        scene.set_opacity(child, 0.5).expect("start opacity");
        present_and_accept(&mut scene, &mut renderer);

        // A slow drift: each frame moves less than a quarter pixel from what the Host shows.
        scene
            .set_transform(child, translate(0.0, 10.1))
            .expect("drift");
        scene.set_opacity(child, 0.5005).expect("fade");
        assert!(scene.prepare_frame(1).expect("prepare").is_none());
        assert!(scene.has_deferred_presentation());
        assert_eq!(
            scene.node(child).expect("child").transform(),
            Some(translate(0.0, 10.1))
        );

        scene
            .set_transform(child, translate(0.0, 10.2))
            .expect("drift");
        assert!(scene.prepare_frame(1).expect("prepare").is_none());

        // Crossing the threshold against the last sent value sends the exact value, and the
        // opacity that stopped changing is now sent exactly as well.
        scene
            .set_transform(child, translate(0.0, 10.3))
            .expect("drift");
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(
            packet.operations,
            vec![
                Operation::SetTransform {
                    node: child,
                    transform: translate(0.0, 10.3)
                },
                Operation::SetOpacity {
                    node: child,
                    opacity: 0.5005
                },
            ]
        );

        // The motion ends just off the sent pose: the next frame sends the exact value.
        scene
            .set_transform(child, translate(0.0, 10.4))
            .expect("final pose");
        assert!(scene.prepare_frame(1).expect("prepare").is_none());
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(
            packet.operations,
            vec![Operation::SetTransform {
                node: child,
                transform: translate(0.0, 10.4)
            }]
        );
        assert!(!scene.has_deferred_presentation());
        assert!(scene.prepare_frame(1).expect("prepare").is_none());
    }

    #[test]
    fn visible_changes_and_snapshots_are_never_held_back() {
        let (mut scene, mut renderer, _, child) = laid_out_scene();
        scene
            .set_transform(child, translate(0.0, 0.0))
            .expect("start");
        present_and_accept(&mut scene, &mut renderer);

        let mut scaled = translate(0.0, 0.0);
        scaled.0[0] = 1.01;
        scene.set_transform(child, scaled).expect("scale");
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(
            packet.operations,
            vec![Operation::SetTransform {
                node: child,
                transform: scaled
            }]
        );

        scene.set_opacity(child, 1.0).expect("opaque");
        present_and_accept(&mut scene, &mut renderer);
        scene.set_opacity(child, 0.0001).expect("start fading");
        // 0.0001 still rounds to full transparency in 8 bits, but becoming visible is not held back.
        scene.set_opacity(child, 0.0).expect("hidden");
        present_and_accept(&mut scene, &mut renderer);
        scene.set_opacity(child, 0.001).expect("barely visible");
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(
            packet.operations,
            vec![Operation::SetOpacity {
                node: child,
                opacity: 0.001
            }]
        );

        scene
            .set_transform(child, translate(0.0, 0.1))
            .expect("drift");
        scene.require_snapshot().expect("recover");
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert!(packet.operations.contains(&Operation::SetTransform {
            node: child,
            transform: translate(0.0, 0.1)
        }));
        assert!(!scene.has_deferred_presentation());
    }

    #[test]
    fn visible_changes_and_deleted_nodes_drop_held_back_values() {
        let (mut scene, mut renderer, root, child) = laid_out_scene();
        scene
            .set_transform(child, translate(0.0, 0.0))
            .expect("start");
        scene.set_opacity(child, 0.5).expect("start opacity");
        present_and_accept(&mut scene, &mut renderer);

        scene
            .set_transform(child, translate(0.0, 0.1))
            .expect("drift");
        scene
            .set_transform(child, translate(0.0, 5.0))
            .expect("jump");
        assert!(!scene.has_deferred_presentation());
        scene.set_opacity(child, 0.5005).expect("fade");
        scene.set_opacity(child, 0.9).expect("visible fade");
        assert!(!scene.has_deferred_presentation());
        present_and_accept(&mut scene, &mut renderer);

        scene
            .set_transform(child, translate(0.0, 5.1))
            .expect("drift");
        scene.set_opacity(child, 0.2).expect("visible fade");
        assert!(scene.has_deferred_presentation());
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(
            packet.operations,
            vec![Operation::SetOpacity {
                node: child,
                opacity: 0.2
            }]
        );
        scene.delete_node(child).expect("delete");
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(
            packet.operations,
            vec![Operation::DeleteNode { node: child }]
        );
        assert!(!scene.has_deferred_presentation());
        assert!(scene.node(root).expect("root").children().is_empty());
    }

    #[test]
    fn holding_back_measures_physical_pixels_through_every_ancestor() {
        let (mut scene, mut renderer, root, child) = laid_out_scene();
        let (from, to) = (translate(0.0, 10.0), translate(0.0, 10.1));
        assert!(is_held_back(&mut scene, &mut renderer, child, from, to));

        // 0.1 logical pixels is 0.3 physical pixels on a 3x display.
        scene.set_display_scale(3.0);
        assert!(!is_held_back(&mut scene, &mut renderer, child, from, to));

        // A container zoomed 4x moves the child 0.4 pixels on a 1x display.
        scene.set_display_scale(1.0);
        let mut zoomed = Transform::IDENTITY;
        zoomed.0[0] = 4.0;
        zoomed.0[5] = 4.0;
        scene.set_transform(root, zoomed).expect("zoom");
        assert!(!is_held_back(&mut scene, &mut renderer, child, from, to));
        assert!(is_held_back(
            &mut scene,
            &mut renderer,
            child,
            from,
            translate(0.0, 10.05)
        ));
    }

    #[test]
    fn perspective_and_unmeasurable_changes_are_never_held_back() {
        let (mut scene, mut renderer, root, child) = laid_out_scene();
        let projective = |entry| {
            let mut transform = Transform::IDENTITY;
            transform.0[3] = entry;
            transform
        };
        // At x = 300 this moves the edge of the node by about 8 pixels.
        assert!(!is_held_back(
            &mut scene,
            &mut renderer,
            child,
            projective(0.0),
            projective(0.9e-4)
        ));

        // A constant perspective still allows holding, unless a corner is behind the viewer.
        let moved = |entry| {
            let mut transform = projective(entry);
            transform.0[12] = 0.1;
            transform
        };
        for (entry, held) in [(1.0e-3, true), (-1.0e-2, false)] {
            assert_eq!(
                is_held_back(
                    &mut scene,
                    &mut renderer,
                    child,
                    projective(entry),
                    moved(entry)
                ),
                held
            );
        }

        // Small linear changes add up over the size of the node.
        let mut scaled = Transform::IDENTITY;
        scaled.0[0] += 0.9e-4;
        assert!(is_held_back(
            &mut scene,
            &mut renderer,
            child,
            Transform::IDENTITY,
            scaled
        ));
        scene
            .set_layout(
                child,
                LayoutRect {
                    x: 0.0,
                    y: 0.0,
                    width: 4000.0,
                    height: 200.0,
                },
            )
            .expect("wide");
        assert!(!is_held_back(
            &mut scene,
            &mut renderer,
            child,
            Transform::IDENTITY,
            scaled
        ));

        // Without layout there is nothing to measure.
        let bare = scene.create_node(element_type(2)).expect("create");
        scene.insert_child(root, bare, 1).expect("attach");
        assert!(!is_held_back(
            &mut scene,
            &mut renderer,
            bare,
            translate(0.0, 0.0),
            translate(0.0, 0.1)
        ));
    }

    #[test]
    fn releasing_every_capture_reports_each_released_pointer() {
        let (mut scene, mut renderer, root, child) = initialized_scene();
        scene
            .set_pointer_capture(root, pointer(1))
            .expect("capture first");
        scene
            .set_pointer_capture(child, pointer(2))
            .expect("capture second");
        present_and_accept(&mut scene, &mut renderer);
        assert!(scene.has_pointer_captures());

        scene.release_pointer_captures().expect("release all");
        assert_eq!(scene.pointer_capture_target(pointer(1)), None);
        assert_eq!(scene.pointer_capture_target(pointer(2)), None);
        assert!(!scene.has_pointer_captures());
        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(
            packet.operations,
            vec![
                Operation::ReleasePointerCapture {
                    node: root,
                    pointer: pointer(1),
                },
                Operation::ReleasePointerCapture {
                    node: child,
                    pointer: pointer(2),
                },
            ]
        );
    }

    #[test]
    fn structural_delta_supports_move_remove_reinsert_and_subtree_delete() {
        let (mut scene, mut renderer, root, child) = initialized_scene();
        let sibling = scene.create_node(element_type(3)).expect("sibling");
        let grandchild = scene.create_node(element_type(4)).expect("grandchild");
        scene
            .insert_child(root, sibling, 1)
            .expect("insert sibling");
        scene.move_child(root, sibling, 0).expect("move sibling");
        scene.remove_child(root, child).expect("remove child");
        scene.insert_child(root, child, 1).expect("reinsert child");
        scene
            .insert_child(child, grandchild, 0)
            .expect("insert grandchild");
        let removed_pointer = pointer(41);
        let retained_pointer = pointer(42);
        scene
            .set_pointer_capture(grandchild, removed_pointer)
            .expect("capture removed descendant");
        scene
            .set_pointer_capture(sibling, retained_pointer)
            .expect("capture retained sibling");
        scene.delete_node(child).expect("delete attached subtree");
        assert_eq!(scene.node_count(), 2);
        assert_eq!(scene.node(root).expect("root").children(), &[sibling]);
        assert!(scene.node(child).is_none());
        assert!(scene.node(grandchild).is_none());
        assert_eq!(scene.pointer_capture_target(removed_pointer), None);
        assert_eq!(
            scene.pointer_capture_target(retained_pointer),
            Some(sibling)
        );
        present_and_accept(&mut scene, &mut renderer);

        scene.delete_node(root).expect("delete unattached root");
        present_and_accept(&mut scene, &mut renderer);
        assert_eq!(scene.node_count(), 0);
        assert_eq!(renderer.projection().node_count(), 0);
    }

    #[test]
    fn pending_frame_requires_explicit_accept_or_discard() {
        let (mut scene, _, root, _) = initialized_scene();
        scene.set_opacity(root, 0.5).expect("dirty scene");
        let first = prepared(&mut scene);
        assert!(scene.has_pending_work());
        assert_eq!(scene.prepare_frame(7), Err(SceneError::FramePending));
        assert_eq!(scene.set_opacity(root, 0.7), Err(SceneError::FramePending));
        assert_eq!(
            scene.set_text(root, text_content("pending")),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.set_text_style(
                root,
                TextStyleSnapshot::from(&text_content("pending style"))
            ),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.set_accessibility(root, Accessibility::new()),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.create_node(element_type(3)),
            Err(SceneError::FramePending)
        );
        assert_eq!(scene.delete_node(root), Err(SceneError::FramePending));
        assert_eq!(
            scene.release_pointer_captures(),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.insert_child(root, root, 0),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.remove_child(root, root),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.move_child(root, root, 0),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.set_layout(root, LayoutRect::default()),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.set_visual_effects(root, VisualEffects::default()),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.set_transform(root, Transform::IDENTITY),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.set_visibility(root, Visibility::Visible),
            Err(SceneError::FramePending)
        );
        assert_eq!(scene.set_z_order(root, 0), Err(SceneError::FramePending));
        assert_eq!(
            scene.set_property(root, property(1), WhiskerValue::Null),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.clear_property(root, property(1)),
            Err(SceneError::FramePending)
        );
        assert_eq!(scene.set_event_mask(root, 0), Err(SceneError::FramePending));
        assert_eq!(
            scene.set_hit_test(root, HitTestBehavior::Auto),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.set_pointer_capture(root, pointer(1)),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.release_pointer_capture(root, pointer(1)),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.invoke_command(root, command(1), WhiskerValue::Null),
            Err(SceneError::FramePending)
        );
        assert_eq!(
            scene.accept_pending(first.header.target_revision + 1),
            Err(SceneError::AcceptedRevisionMismatch {
                expected: first.header.target_revision,
                received: first.header.target_revision + 1,
            })
        );
        scene.discard_pending().expect("discard retry");
        assert_eq!(scene.discard_pending(), Err(SceneError::NoPendingFrame));
        let retry = prepared(&mut scene);
        assert_ne!(first.header.frame_id, retry.header.frame_id);
        assert_eq!(first.operations, retry.operations);
        scene
            .accept_pending(retry.header.target_revision)
            .expect("accept retry");
        assert_eq!(scene.accept_pending(3), Err(SceneError::NoPendingFrame));
    }

    #[test]
    fn configured_protocol_version_is_written_to_every_frame() {
        let protocol = ProtocolVersion { major: 1, minor: 2 };
        let mut scene = Scene::with_protocol(surface(), protocol);

        let packet = scene.prepare_frame(1).unwrap().unwrap();

        assert_eq!(packet.header.version, protocol);
    }

    #[test]
    fn snapshots_create_nodes_in_allocation_order() {
        let mut scene = Scene::new(surface());
        let expected: Vec<_> = (0..64)
            .map(|_| scene.create_node(element_type(1)).expect("node"))
            .collect();
        scene.set_opacity(expected[0], 0.5).expect("opacity");

        let snapshot = prepared(&mut scene);
        let actual: Vec<_> = snapshot
            .operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::CreateNode { node, .. } => Some(*node),
                _ => None,
            })
            .collect();

        assert_eq!(actual, expected);
    }

    #[test]
    fn need_snapshot_rotates_epoch_and_rebuilds_current_state() {
        let (mut scene, _, root, child) = initialized_scene();
        scene
            .update_host_scroll_offset(root, [0.0, 42.0])
            .expect("Host scroll state");
        scene.set_opacity(root, 0.5).expect("delta");
        let delta = prepared(&mut scene);
        let mut empty_renderer = RecordingRenderer::new(surface());
        assert_eq!(
            empty_renderer.present(&delta),
            Ok(ApplyResult::NeedSnapshot {
                receiver_revision: 0
            })
        );

        scene.require_snapshot().expect("recovery snapshot");
        assert_eq!(scene.node(root).unwrap().host_scroll_offset(), [0.0; 2]);
        assert_eq!(scene.scene_epoch(), 2);
        scene.require_snapshot().expect("already snapshot mode");
        assert_eq!(scene.scene_epoch(), 2);
        let snapshot = prepared(&mut scene);
        assert_eq!(snapshot.header.mode, FrameMode::Snapshot);
        assert_eq!(snapshot.header.scene_epoch, 2);
        assert!(snapshot.operations.iter().any(
            |operation| matches!(operation, Operation::InsertChild { parent, child: value, .. } if *parent == root && *value == child)
        ));
        let outcome = empty_renderer
            .present(&snapshot)
            .expect("recovery snapshot accepted");
        let revision = snapshot.header.target_revision;
        assert_eq!(outcome, ApplyResult::Accepted { revision });
        scene.accept_pending(revision).expect("accept snapshot");
        assert_eq!(empty_renderer.projection().node_count(), 2);
    }

    #[test]
    fn deleted_command_target_is_omitted_from_initial_snapshot() {
        let mut scene = Scene::new(surface());
        let doomed = scene.create_node(element_type(1)).expect("doomed node");
        scene
            .invoke_command(doomed, command(1), WhiskerValue::Null)
            .expect("queued command");
        scene.delete_node(doomed).expect("delete command target");
        let snapshot = prepared(&mut scene);
        assert!(snapshot.operations.is_empty());
    }

    #[test]
    fn a_delta_omits_the_members_of_deleted_views() {
        let (mut scene, mut renderer, root, _) = initialized_scene();
        let [parent, deleted, live] =
            [1, 2, 2].map(|kind| scene.create_node(element_type(kind)).expect("create node"));
        scene.insert_child(root, parent, 0).expect("attach parent");
        scene.insert_child(parent, deleted, 0).expect("attach view");
        scene.insert_child(root, live, 1).expect("attach view");
        for view in [deleted, live] {
            for property in [PropertyId::view_member(0), property(1)] {
                scene
                    .set_property(view, property, WhiskerValue::Null)
                    .expect("property");
            }
            for command in [CommandId::view_member(3), command(1)] {
                scene
                    .invoke_command(view, command, WhiskerValue::Null)
                    .expect("command");
            }
        }
        scene.delete_node(parent).expect("delete subtree");

        let packet = present_and_accept(&mut scene, &mut renderer);
        assert_eq!(packet.header.mode, FrameMode::Delta);
        let sent: Vec<_> = packet
            .operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::SetProperty { node, property, .. } => Some((*node, property.get())),
                Operation::InvokeCommand { node, command, .. } => Some((*node, command.get())),
                _ => None,
            })
            .collect();
        assert_eq!(
            sent,
            [
                (deleted, 1),
                (deleted, 1),
                (live, PropertyId::view_member(0).get()),
                (live, 1),
                (live, CommandId::view_member(3).get()),
                (live, 1),
            ]
        );
    }

    #[test]
    fn mutation_validation_preserves_the_retained_tree() {
        let (mut scene, _, root, child) = initialized_scene();
        let missing = node(99);
        let unattached = scene.create_node(element_type(3)).expect("unattached");

        assert_eq!(
            scene.insert_child(missing, unattached, 0),
            Err(SceneError::UnknownNode { node: missing })
        );
        assert_eq!(
            scene.insert_child(root, missing, 0),
            Err(SceneError::UnknownNode { node: missing })
        );
        assert_eq!(
            scene.insert_child(root, child, 0),
            Err(SceneError::ChildAlreadyAttached {
                child,
                parent: root,
            })
        );
        assert_eq!(
            scene.insert_child(root, unattached, 2),
            Err(SceneError::ChildIndexOutOfBounds {
                parent: root,
                index: 2,
                len: 1,
            })
        );
        assert_eq!(
            scene.insert_child(unattached, unattached, 0),
            Err(SceneError::TreeCycle {
                parent: unattached,
                child: unattached,
            })
        );
        assert_eq!(
            scene.insert_child(child, root, 0),
            Err(SceneError::TreeCycle {
                parent: child,
                child: root,
            })
        );
        assert_eq!(
            scene.remove_child(root, unattached),
            Err(SceneError::NotDirectChild {
                parent: root,
                child: unattached,
            })
        );
        assert_eq!(
            scene.move_child(root, unattached, 0),
            Err(SceneError::NotDirectChild {
                parent: root,
                child: unattached,
            })
        );
        assert_eq!(
            scene.move_child(root, child, 1),
            Err(SceneError::ChildIndexOutOfBounds {
                parent: root,
                index: 1,
                len: 0,
            })
        );
        assert_eq!(scene.node(root).expect("root").children(), &[child]);
    }

    #[test]
    fn unknown_nodes_are_rejected_by_every_mutation_family() {
        let (mut scene, _, _, _) = initialized_scene();
        let missing = node(99);
        let operations = [
            scene.delete_node(missing),
            scene.set_layout(missing, LayoutRect::default()),
            scene.set_box_paint(missing, box_paint("missing")),
            scene.set_background_layers(missing, vec![resource_background(1)]),
            scene.set_visual_effects(missing, VisualEffects::default()),
            scene.set_clip(
                missing,
                BoxClip {
                    horizontal: OverflowClip::Visible,
                    vertical: OverflowClip::Visible,
                },
            ),
            scene.set_transform(missing, Transform::IDENTITY),
            scene.set_opacity(missing, 1.0),
            scene.set_visibility(missing, Visibility::Visible),
            scene.set_z_order(missing, 0),
            scene.set_text(missing, text_content("missing")),
            scene.set_text_style(
                missing,
                TextStyleSnapshot::from(&text_content("missing style")),
            ),
            scene.set_accessibility(missing, Accessibility::new()),
            scene.set_property(missing, property(1), WhiskerValue::Null),
            scene.clear_property(missing, property(1)),
            scene.set_event_mask(missing, 0),
            scene.set_hit_test(missing, HitTestBehavior::Auto),
            scene.set_pointer_capture(missing, pointer(1)),
            scene.release_pointer_capture(missing, pointer(1)),
            scene.invoke_command(missing, command(1), WhiskerValue::Null),
            scene.remove_child(missing, node(1)),
            scene.remove_child(node(1), missing),
        ];
        for outcome in operations {
            assert_eq!(outcome, Err(SceneError::UnknownNode { node: missing }));
        }
    }

    #[test]
    fn numeric_and_result_validation_reject_invalid_values() {
        let (mut scene, _, root, _) = initialized_scene();
        let invalid_layout = LayoutRect {
            width: f32::NAN,
            ..LayoutRect::default()
        };
        assert_eq!(
            scene.set_layout(root, invalid_layout),
            Err(SceneError::NonFiniteNumber)
        );
        let mut invalid_paint = box_paint("invalid");
        invalid_paint.border_widths.top.length = -1.0;
        assert_eq!(
            scene.set_box_paint(root, invalid_paint),
            Err(SceneError::InvalidBoxPaint)
        );
        let mut invalid_background = resource_background(1);
        invalid_background.position.x.length = f32::NAN;
        assert_eq!(
            scene.set_background_layers(root, vec![invalid_background]),
            Err(SceneError::InvalidBackgroundLayers)
        );
        let invalid_effects = VisualEffects {
            backdrop_blur: Some(-1.0),
            ..VisualEffects::default()
        };
        assert_eq!(
            scene.set_visual_effects(root, invalid_effects),
            Err(SceneError::InvalidVisualEffects)
        );
        let mut invalid_text = text_content("invalid");
        invalid_text.payload.style.font_families.clear();
        assert_eq!(
            scene.set_text(root, invalid_text),
            Err(SceneError::InvalidText {
                error: TextContentError::InvalidMeasurement(
                    whisker_protocol::MeasurementPayloadError::InvalidFontFamily,
                ),
            })
        );
        let mut invalid_text_style = TextStyleSnapshot::from(&text_content("invalid style"));
        invalid_text_style.style.font_families.clear();
        assert_eq!(
            scene.set_text_style(root, invalid_text_style),
            Err(SceneError::InvalidText {
                error: TextContentError::InvalidMeasurement(
                    whisker_protocol::MeasurementPayloadError::InvalidFontFamily,
                ),
            })
        );
        let mut invalid_transform = Transform::IDENTITY;
        invalid_transform.0[0] = f32::INFINITY;
        assert_eq!(
            scene.set_transform(root, invalid_transform),
            Err(SceneError::NonFiniteNumber)
        );
        assert_eq!(
            scene.set_opacity(root, -0.1),
            Err(SceneError::InvalidOpacity { opacity: -0.1 })
        );
        let nan_error = scene.set_opacity(root, f32::NAN).expect_err("NaN opacity");
        assert_eq!(format!("{nan_error:?}"), "InvalidOpacity { opacity: NaN }");

        assert!(
            SceneError::NonFiniteNumber
                .to_string()
                .starts_with("Whisker scene error:")
        );
        let as_error: &dyn Error = &SceneError::NonFiniteNumber;
        assert!(as_error.source().is_none());
    }

    #[test]
    fn allocation_and_frame_counters_report_exhaustion() {
        let mut scene = Scene::new(surface());
        scene.next_node_id = 0;
        assert_eq!(
            scene.create_node(element_type(1)),
            Err(SceneError::NodeIdExhausted)
        );

        let mut scene = Scene::new(surface());
        scene.accepted_revision = u64::MAX;
        assert_eq!(scene.prepare_frame(1), Err(SceneError::RevisionExhausted));

        let mut scene = Scene::new(surface());
        scene.next_frame_id = u64::MAX;
        assert_eq!(scene.prepare_frame(1), Err(SceneError::FrameIdExhausted));

        let (mut scene, _, _, _) = initialized_scene();
        scene.scene_epoch = u32::MAX;
        assert_eq!(
            scene.require_snapshot(),
            Err(SceneError::SceneEpochExhausted)
        );
    }

    #[test]
    fn recording_renderer_surfaces_protocol_validation_failures() {
        let mut scene = Scene::new(surface());
        let packet = prepared(&mut scene);
        let mut wrong_renderer =
            RecordingRenderer::new(SurfaceId::new(2).expect("different recording surface"));
        assert_eq!(
            wrong_renderer.present(&packet),
            Err(ValidationError::SurfaceMismatch {
                expected: SurfaceId::new(2).expect("different recording surface"),
                received: surface(),
            })
        );
    }

    #[test]
    fn hit_testing_respects_z_order_visibility_clip_and_pointer_capture() {
        let mut scene = Scene::new(surface());
        let root = scene.create_node(element_type(1)).unwrap();
        let back = scene.create_node(element_type(1)).unwrap();
        let front = scene.create_node(element_type(1)).unwrap();
        scene.insert_child(root, back, 0).unwrap();
        scene.insert_child(root, front, 1).unwrap();
        assert_eq!(
            scene.hit_test(root, InputPoint { x: 0.0, y: 0.0 }),
            Ok(None)
        );
        scene
            .set_layout(
                root,
                LayoutRect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
            )
            .unwrap();
        for child in [back, front] {
            scene
                .set_layout(
                    child,
                    LayoutRect {
                        x: 0.0,
                        y: 0.0,
                        width: 50.0,
                        height: 50.0,
                    },
                )
                .unwrap();
        }
        scene.set_z_order(back, 1).unwrap();
        scene.set_z_order(front, 2).unwrap();
        let point = InputPoint { x: 10.0, y: 10.0 };
        assert_eq!(scene.hit_test(root, point), Ok(Some(front)));
        scene.set_z_order(back, 3).unwrap();
        assert_eq!(scene.hit_test(root, point), Ok(Some(back)));
        scene.set_z_order(back, 1).unwrap();

        scene.set_hit_test(root, HitTestBehavior::BoxOnly).unwrap();
        assert_eq!(scene.hit_test(root, point), Ok(Some(root)));
        scene.set_hit_test(root, HitTestBehavior::Auto).unwrap();

        scene.set_visibility(front, Visibility::Hidden).unwrap();
        assert_eq!(scene.hit_test(root, point), Ok(Some(back)));
        scene.set_hit_test(front, HitTestBehavior::None).unwrap();
        scene.set_visibility(front, Visibility::Visible).unwrap();
        assert_eq!(scene.hit_test(root, point), Ok(Some(back)));
        scene
            .set_hit_test(back, HitTestBehavior::DescendantsOnly)
            .unwrap();
        assert_eq!(scene.hit_test(root, point), Ok(Some(root)));

        scene
            .set_layout(
                back,
                LayoutRect {
                    x: 120.0,
                    y: 0.0,
                    width: 50.0,
                    height: 50.0,
                },
            )
            .unwrap();
        scene.set_hit_test(back, HitTestBehavior::Auto).unwrap();
        scene
            .set_clip(
                root,
                BoxClip {
                    horizontal: OverflowClip::Hidden,
                    vertical: OverflowClip::Visible,
                },
            )
            .unwrap();
        let outside = InputPoint { x: 130.0, y: 10.0 };
        assert_eq!(scene.hit_test(root, outside), Ok(None));
        scene
            .set_clip(
                root,
                BoxClip {
                    horizontal: OverflowClip::Visible,
                    vertical: OverflowClip::Visible,
                },
            )
            .unwrap();
        assert_eq!(scene.hit_test(root, outside), Ok(Some(back)));

        scene
            .set_layout(
                back,
                LayoutRect {
                    x: 0.0,
                    y: 120.0,
                    width: 50.0,
                    height: 50.0,
                },
            )
            .unwrap();
        scene
            .set_clip(
                root,
                BoxClip {
                    horizontal: OverflowClip::Visible,
                    vertical: OverflowClip::Hidden,
                },
            )
            .unwrap();
        assert_eq!(
            scene.hit_test(root, InputPoint { x: 10.0, y: 130.0 }),
            Ok(None)
        );

        let pointer = pointer(9);
        scene.set_pointer_capture(back, pointer).unwrap();
        assert_eq!(scene.pointer_capture_target(pointer), Some(back));
        scene.release_pointer_capture(back, pointer).unwrap();
        assert_eq!(scene.pointer_capture_target(pointer), None);
        assert_eq!(
            scene.hit_test(node(999), point),
            Err(SceneError::UnknownNode { node: node(999) })
        );
    }
}
