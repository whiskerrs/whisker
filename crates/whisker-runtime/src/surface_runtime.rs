//! Runtime ownership of one retained semantic surface.

use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::error::Error;
use std::fmt;
use std::rc::Rc;

use crate::ElementRegistry;
use crate::ElementRegistryError;
use crate::background_resources::{
    BackgroundProjection, BackgroundResourceError, BackgroundResourceManager,
};
use crate::element::ElementTag;
use crate::module_object::{ViewStyle, ViewStyles};
use crate::transform_interpolation::interpolate_transform_style;
#[cfg(test)]
use crate::transform_interpolation::{identity_transform_function, interpolate_transform_function};
use crate::value::WhiskerValue;
use crate::view::{BindType, DynRenderer, Element, LayoutObservation, with_installed_renderer};
use whisker_engine::whisker_layout::LayoutSize;
use whisker_engine::whisker_protocol::{
    Accessibility, BoxPaint, CommandId, ElementRegistration, ElementTypeId, ElementValueKind,
    HitTestBehavior, HostPresentationUpdate, InputEvent, InputEventError, InputPoint, LayoutRect,
    MeasurementReady, NodeId, PaintColor, PaintImage, PointerInput, PropertyId, ResourceCommand,
    ResourceEvent, ResourceId, ResourceMessageError, SurfaceId,
};
#[cfg(test)]
use whisker_engine::whisker_style::ComputedTransformFunction;
use whisker_engine::whisker_style::{
    AnimationValue, ComputedFlexBasis, ComputedLayoutStyle, ComputedLengthPercentage,
    ComputedLengthPercentageAuto, ComputedSizeValue, ComputedStyle, ComputedTransformStyle,
    ComputedTransitionProperty, InheritedStyle, MotionDirection, MotionEasing, MotionFillMode,
    MotionIterationCount, MotionPlayState, ResolvedNodeStyle, SpecifiedStyle, StyleEnvironment,
    StyleNumber, StyleProperty, StyleResolutionError, resolve_style,
};
use whisker_engine::{
    DeferredMeasurementApply, FrameSink, LayoutError, LayoutOptions, LayoutProgress,
    MeasurementProvider, PlainTextInput, PreparedBackgroundLayers, PreparedStyle, PreparedText,
    SceneError, SurfaceEngine, SurfaceError, SurfacePresentError, lower_color, lower_paint,
    lower_text_style, lower_transform,
};

mod view_measurement;

#[cfg(test)]
mod failed_update_tests;
#[cfg(test)]
mod frame_applied_tests;

#[cfg(test)]
mod leaf_style_tests;
#[cfg(test)]
mod undeclared_member_tests;
#[cfg(test)]
mod view_operation_tests;

const MAX_LIST_LAYOUT_PASSES: usize = 4;

type LeafStyleUpdate = (Element, NodeId, ResolvedNodeStyle);

/// Validated changes for a set of subtrees, not yet applied to the surface.
struct SubtreePlan<'a> {
    nodes: Vec<NodeUpdate>,
    resolved: Vec<(Element, ResolvedNodeStyle)>,
    background_resources: Cow<'a, BackgroundResourceManager>,
    externally_used: Option<FxHashSet<ResourceId>>,
    resource_commands: Vec<ResourceCommand>,
}

struct NodeUpdate {
    node: NodeId,
    style: PreparedStyle,
    text_style: Option<whisker_protocol::TextStyleSnapshot>,
    view_styles: Vec<(PropertyId, WhiskerValue)>,
    background: Option<PreparedBackgroundLayers>,
    text: Option<TextUpdate>,
}

struct TextUpdate {
    selectable: Option<bool>,
    event_mask: u64,
    content: PreparedText,
}

/// A mutation emitted by `render!` that could not enter the retained surface.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeBindingError {
    /// Logical text content could not be lowered into a valid paragraph.
    InvalidParagraph {
        /// Element whose content failed validation.
        element: Element,
        /// Reason the paragraph cannot be committed.
        message: &'static str,
    },
    /// A module attempted to publish an invalid or conflicting schema.
    ElementRegistry(ElementRegistryError),
    /// The runtime named an element handle unknown to this surface.
    UnknownElement {
        /// Missing runtime handle.
        element: Element,
    },
    /// A custom element has no registered provider on this surface.
    UnsupportedCustomElement {
        /// Requested element name.
        name: String,
    },
    /// A built-in authoring tag has no negotiated element registration.
    MissingElementRegistration {
        /// Tag that could not be mapped to a compact element type.
        tag: ElementTag,
    },
    /// A leaf element was given an ordinary scene child.
    ChildrenNotAllowed {
        /// Parent element whose schema declares no child mount target.
        parent: Element,
        /// Child rejected before entering the retained scene.
        child: Element,
    },
    /// An attribute has not yet been mapped to a typed element property.
    UnsupportedAttribute {
        /// Target runtime handle.
        element: Element,
        /// Attribute name.
        name: String,
    },
    /// An element property or command received a value of the wrong shape.
    InvalidElementValue {
        /// Target runtime handle.
        element: Element,
        /// Property or command name.
        name: String,
        /// Top-level shape declared by the element contract.
        expected: ElementValueKind,
    },
    /// An element command was not declared by the negotiated contract.
    UnsupportedElementCommand {
        /// Target runtime handle.
        element: Element,
        /// Command name.
        name: String,
    },
    /// A raw-text helper was attached outside a Text element.
    InvalidRawTextParent {
        /// Raw-text runtime handle.
        element: Element,
        /// Requested parent.
        parent: Element,
    },
    /// The runtime selected a virtual raw-text node as the surface root.
    InvalidRoot {
        /// Invalid runtime handle.
        element: Element,
    },
    /// Runtime element handles exhausted their reserved `u32` range.
    ElementIdExhausted,
    /// Automatic paint resource IDs exhausted their non-zero `u64` range.
    ResourceIdExhausted,
    /// A typed background resource source was empty or otherwise malformed.
    InvalidBackgroundResourceSource,
    /// Typed style resolution failed.
    Style(StyleResolutionError),
    /// The Host supplied a non-finite motion timestamp.
    InvalidMotionTimestamp,
    /// The retained scene or layout engine rejected the mutation.
    Surface(SurfaceError),
}

impl fmt::Display for RuntimeBindingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Whisker render binding error: {self:?}")
    }
}

impl Error for RuntimeBindingError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ElementRegistry(error) => Some(error),
            Self::Style(error) => Some(error),
            Self::Surface(error) => Some(error),
            _ => None,
        }
    }
}

impl From<StyleResolutionError> for RuntimeBindingError {
    fn from(error: StyleResolutionError) -> Self {
        Self::Style(error)
    }
}

impl From<SurfaceError> for RuntimeBindingError {
    fn from(error: SurfaceError) -> Self {
        Self::Surface(error)
    }
}

impl From<ElementRegistryError> for RuntimeBindingError {
    fn from(error: ElementRegistryError) -> Self {
        Self::ElementRegistry(error)
    }
}

impl From<BackgroundResourceError> for RuntimeBindingError {
    fn from(error: BackgroundResourceError) -> Self {
        match error {
            BackgroundResourceError::InvalidSource => Self::InvalidBackgroundResourceSource,
            BackgroundResourceError::ResourceIdExhausted => Self::ResourceIdExhausted,
        }
    }
}

/// Input rejected before or during Rust event routing.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeInputError {
    /// Input targeted a different surface.
    SurfaceMismatch {
        /// Surface owned by this runtime.
        expected: SurfaceId,
        /// Surface named by the Host event.
        received: SurfaceId,
    },
    /// Host timing or pointer geometry was invalid.
    InvalidInput(InputEventError),
    /// Coalesced Host presentation state contained invalid numeric data.
    InvalidPresentation,
    /// The Host named a node that is no longer live.
    UnknownTarget {
        /// Stale or invalid target.
        node: NodeId,
    },
    /// An explicit Host target was live but not mounted under this surface root.
    TargetOutsideRoot {
        /// Unmounted target supplied by the Host.
        target: NodeId,
        /// Current mounted root.
        root: NodeId,
    },
    /// No root has been mounted.
    MissingRoot,
    /// Retained scene hit testing failed.
    Binding(RuntimeBindingError),
}

impl fmt::Display for RuntimeInputError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Whisker runtime input error: {self:?}")
    }
}

impl Error for RuntimeInputError {}

/// Summary of one routed Host event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputDispatch {
    /// Hit-tested or explicitly addressed target.
    pub target: Option<NodeId>,
    /// Whether at least one listener received the event.
    pub consumed: bool,
    /// Number of callbacks fired across capture and bubble phases.
    pub listener_count: usize,
    /// Whether a re-entrant Host callback was queued for the event boundary.
    pub queued: bool,
    /// Whether a catching listener stopped the event, which tells the Host to skip its default
    /// handling, such as scrolling the page for a wheel.
    pub caught: bool,
}

/// Resource-channel command or completion rejected before Host/runtime state
/// could change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeResourceError {
    /// The protocol message itself is malformed.
    InvalidMessage(ResourceMessageError),
    /// A load generation must increase monotonically for one resource ID.
    NonMonotonicGeneration {
        /// Resource whose current generation won the race.
        resource: ResourceId,
        /// Latest generation already accepted.
        current: u64,
        /// Older or duplicate generation that was rejected.
        received: u64,
    },
    /// A release or completion named a generation that was never loaded.
    UnknownGeneration {
        /// Named resource.
        resource: ResourceId,
        /// Named generation.
        generation: u64,
    },
    /// Public/manual resource traffic attempted to claim a runtime-owned ID.
    AutomaticResourceId {
        /// ID reserved permanently by automatic style lowering.
        resource: ResourceId,
    },
}

impl fmt::Display for RuntimeResourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Whisker runtime resource error: {self:?}")
    }
}

impl Error for RuntimeResourceError {}

/// Whether one valid Host resource completion changed the current generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceEventApply {
    /// The completion belongs to the current unreleased generation.
    Applied,
    /// A replacement or release made the completion stale before it arrived.
    Stale,
    /// A re-entrant Host callback was accepted for ordered delivery at the
    /// next safe runtime boundary.
    Queued,
}

/// Failure while driving layout for a surface populated through `render!`.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeLayoutError<MeasurementError> {
    /// A prior runtime mutation was rejected.
    Binding(RuntimeBindingError),
    /// The runtime has not called `set_root` yet.
    MissingRoot,
    /// Host measurement or retained layout failed.
    Measurement(LayoutError<MeasurementError>),
}

/// Failure while presenting a surface populated through `render!`.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimePresentError<SinkError> {
    /// A prior runtime mutation was rejected.
    Binding(RuntimeBindingError),
    /// Frame preparation, Host presentation, or acknowledgement failed.
    Present(SurfacePresentError<SinkError>),
}

impl<SinkError: fmt::Debug> fmt::Display for RuntimePresentError<SinkError> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Whisker render presentation error: {self:?}")
    }
}

impl<SinkError: Error + 'static> Error for RuntimePresentError<SinkError> {}

/// Output of one complete runtime frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeFrame {
    /// Measurement and layout progress for this frame.
    pub layout: LayoutProgress,
    /// Host acknowledgement, absent when blocking measurement withheld paint.
    pub presentation: Option<whisker_engine::whisker_protocol::ApplyResult>,
}

/// Failure while measuring, laying out, or presenting one runtime frame.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeFrameError<MeasurementError, SinkError> {
    /// Measurement or layout failed.
    Layout(RuntimeLayoutError<MeasurementError>),
    /// Frame presentation failed.
    Present(RuntimePresentError<SinkError>),
}

impl<MeasurementError: fmt::Debug, SinkError: fmt::Debug> fmt::Display
    for RuntimeFrameError<MeasurementError, SinkError>
{
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Whisker runtime frame error: {self:?}")
    }
}

impl<MeasurementError, SinkError> Error for RuntimeFrameError<MeasurementError, SinkError>
where
    MeasurementError: Error + 'static,
    SinkError: Error + 'static,
{
}

impl<MeasurementError: fmt::Debug> fmt::Display for RuntimeLayoutError<MeasurementError> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Whisker render layout error: {self:?}")
    }
}

impl<MeasurementError: Error + 'static> Error for RuntimeLayoutError<MeasurementError> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Binding(error) => Some(error),
            Self::Measurement(error) => Some(error),
            Self::MissingRoot => None,
        }
    }
}

/// First-class runtime for one retained surface populated by the authoring renderer.
///
/// Clones share one single-threaded surface. Install [`Self::renderer`] through
/// `whisker_runtime::view::with_installed_renderer`, build the declarative tree,
/// call `set_root`, and then drive Host measurement through this handle.
#[derive(Clone)]
pub struct SurfaceRuntime {
    id: SurfaceId,
    state: Rc<RefCell<BindingState>>,
}

/// Returns the built-in element contracts used by a default surface.
///
/// Hosts normally obtain the same values from
/// [`SurfaceRuntime::element_registrations`]. This helper is useful for
/// Host-only conformance tests that intentionally do not mount a runtime.
pub fn standard_element_registrations() -> Vec<ElementRegistration> {
    ElementRegistry::standard().registrations().to_vec()
}

impl SurfaceRuntime {
    /// Creates an empty renderer-backed surface for one style environment.
    pub fn new(surface: SurfaceId, environment: StyleEnvironment) -> Self {
        Self::with_element_registry(surface, environment, ElementRegistry::standard())
    }

    /// Creates a surface with a registry normalized during application bootstrap.
    ///
    /// Built-in and module-provided elements in this registry share the same
    /// compact-ID allocation and retained scene path.
    pub fn with_element_registry(
        surface: SurfaceId,
        environment: StyleEnvironment,
        registry: ElementRegistry,
    ) -> Self {
        Self::with_element_registry_and_protocol(
            surface,
            environment,
            registry,
            whisker_protocol::ProtocolVersion::CURRENT,
        )
    }

    /// Creates a registered surface using the protocol selected with its Host.
    pub fn with_element_registry_and_protocol(
        surface: SurfaceId,
        environment: StyleEnvironment,
        registry: ElementRegistry,
        protocol: whisker_protocol::ProtocolVersion,
    ) -> Self {
        let mut engine = SurfaceEngine::with_protocol(surface, protocol);
        engine.set_display_scale(environment.scale_factor());
        Self {
            id: surface,
            state: Rc::new(RefCell::new(BindingState {
                surface: engine,
                environment,
                registry,
                last_element: None,
                elements: FxHashMap::default(),
                node_elements: FxHashMap::default(),
                text_layout_observed: FxHashSet::default(),
                frame_applied_callbacks: FxHashMap::default(),
                view_measurements: FxHashMap::default(),
                #[cfg(debug_assertions)]
                text_style_diagnostics: RefCell::new(HashSet::new()),
                presented_paragraphs: FxHashMap::default(),
                text_queries: Rc::new(RefCell::new(crate::text_query::Queries::default())),
                root: None,
                error: None,
                resource_commands: VecDeque::new(),
                resource_generations: FxHashMap::default(),
                known_resource_generations: FxHashSet::default(),
                released_resource_generations: FxHashSet::default(),
                resource_events: FxHashMap::default(),
                background_resources: BackgroundResourceManager::default(),
                mutation_batch: None,
                list_layout_requested: false,
                active_pointers: Vec::new(),
                wheel_latch: None,
                base_resolutions: FxHashMap::default(),
                initial_inherited: RefCell::new(None),
                #[cfg(test)]
                subtree_commit_count: 0,
                #[cfg(test)]
                style_resolution_count: std::cell::Cell::new(0),
                #[cfg(test)]
                motion_snapshot_count: std::cell::Cell::new(0),
            })),
        }
    }

    /// Returns a renderer sharing this surface, ready for runtime installation.
    pub fn renderer(&self) -> Box<dyn DynRenderer> {
        Box::new(self.clone())
    }

    /// Returns the semantic surface identifier.
    pub fn surface(&self) -> SurfaceId {
        self.id
    }

    // List observers may invalidate the last layout pass. Keep driving those
    // passes while an applied-frame observer is waiting; blocked measurement
    // is excluded by the caller and wakes separately when its result arrives.
    pub(crate) fn has_pending_frame_application(&self) -> bool {
        let state = self.state.borrow();
        !state.frame_applied_callbacks.is_empty() && state.surface.needs_layout()
    }

    /// Returns the latest presentation accepted by the Host.
    pub fn accepted_revision(&self) -> u64 {
        self.state.borrow().surface.scene().accepted_revision()
    }

    /// Returns whether the scene held back a sub-pixel change it must still send exactly.
    pub fn has_deferred_presentation(&self) -> bool {
        self.state.borrow().surface.has_deferred_presentation()
    }

    /// `None` while a frame is being laid out or presented.
    pub(crate) fn settled_revision(&self) -> Option<u64> {
        let state = self.state.try_borrow().ok()?;
        Some(state.surface.scene().accepted_revision())
    }

    /// Records where native scrollers are, without an event.
    pub(crate) fn apply_presentation(
        &self,
        presentation: &[HostPresentationUpdate],
    ) -> Result<(), RuntimeInputError> {
        validate_presentation(presentation)?;
        self.state.borrow_mut().apply_presentation(presentation)
    }

    /// Returns the element contracts negotiated by this surface runtime.
    ///
    /// A Host binds this snapshot before accepting the first frame. Built-in
    /// and future module-provided elements use the same registration values;
    /// `ElementTag` discriminants are not wire element IDs.
    pub fn element_registrations(&self) -> Vec<ElementRegistration> {
        self.state.borrow().registry.registrations().to_vec()
    }

    /// Returns the root selected by the runtime, when available.
    pub fn root(&self) -> Option<NodeId> {
        self.state.borrow().root
    }

    /// Returns the first rejected runtime mutation that has not yet been
    /// reported at a runtime boundary.
    pub fn binding_error(&self) -> Option<RuntimeBindingError> {
        self.state.borrow().error.clone()
    }

    #[cfg(test)]
    pub(crate) fn reset_subtree_commit_count(&self) {
        self.state.borrow_mut().subtree_commit_count = 0;
    }

    #[cfg(test)]
    pub(crate) fn subtree_commit_count(&self) -> usize {
        self.state.borrow().subtree_commit_count
    }

    /// Returns the environment used for viewport-relative style resolution.
    pub fn environment(&self) -> StyleEnvironment {
        self.state.borrow().environment
    }

    pub(crate) fn begin_mutation_batch(&self) {
        self.state.borrow_mut().begin_mutation_batch();
    }

    /// Puts the queued operations of Views after the props of this frame.
    pub(crate) fn send_view_operations(&self) -> Result<(), RuntimeBindingError> {
        let mut state = self.state.borrow_mut();
        for (element, member, arguments) in crate::view::renderer::take_view_operations() {
            // The View may have left the screen since.
            let entry = state.elements.get(&element);
            let target = entry.and_then(|it| Some((it.node?, it.kind.view_command(member))));
            if let Some((node, command)) = target {
                state.surface.invoke_command(node, command, arguments)?;
            }
        }
        Ok(())
    }

    pub(crate) fn finish_mutation_batch(&self) -> Result<(), RuntimeBindingError> {
        self.state.borrow_mut().finish_mutation_batch()
    }

    pub(crate) fn defer_binding_error(&self, error: RuntimeBindingError) {
        self.state.borrow_mut().defer_binding_error(error);
    }

    /// Re-resolves every retained style against current Host viewport metrics.
    ///
    /// The update is prepared against a cloned surface and committed only after
    /// every node resolves successfully. This keeps a rejected Host environment
    /// from partially changing layout, paint, or text measurement state.
    pub fn update_environment(
        &self,
        environment: StyleEnvironment,
    ) -> Result<bool, RuntimeBindingError> {
        let mut state = self.state.borrow_mut();
        state.update_environment(environment)
    }

    pub(crate) fn is_selectable_paragraph(&self, node: NodeId) -> bool {
        let state = self.state.borrow();
        state
            .node_elements
            .get(&node)
            .and_then(|element| state.elements.get(element))
            .is_some_and(|entry| entry.kind.is_rich_text() && entry.text_selectable == Some(true))
    }

    /// The nodes of `node`'s element ancestors, nearest first.
    pub(crate) fn node_ancestors(&self, node: NodeId) -> Vec<NodeId> {
        let state = self.state.borrow();
        let mut ancestors = Vec::new();
        let mut current = state
            .node_elements
            .get(&node)
            .and_then(|element| state.elements.get(element))
            .and_then(|entry| entry.parent);
        while let Some(entry) = current.and_then(|element| state.elements.get(&element)) {
            ancestors.extend(entry.node);
            current = entry.parent;
        }
        ancestors
    }

    /// Whether `node` is still in the tree under the root.
    pub(crate) fn is_attached(&self, node: NodeId) -> bool {
        let state = self.state.borrow();
        let Some(root) = state.root.and_then(|root| state.node_elements.get(&root)) else {
            return false;
        };
        let mut current = state.node_elements.get(&node);
        while let Some(element) = current {
            if element == root {
                return true;
            }
            current = state
                .elements
                .get(element)
                .and_then(|entry| entry.parent.as_ref());
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn node_of(&self, element: Element) -> Option<NodeId> {
        self.state
            .borrow()
            .elements
            .get(&element)
            .and_then(|entry| entry.node)
    }

    pub(crate) fn has_input_listener(&self, target: NodeId, event: &str) -> bool {
        let state = self.state.borrow();
        state.root.is_some_and(|root| {
            state
                .plan_event(root, target, event)
                .is_ok_and(|firings| !firings.is_empty())
                || state
                    .node_elements
                    .get(&target)
                    .is_some_and(|element| state.paragraph_has_listener(*element, event))
        })
    }

    /// Forgets every pointer that is down. Hosts end no pointer stream when
    /// the surface stops receiving input, so the owner calls this instead.
    ///
    /// Does nothing (and does not wake the runtime) when no pointer is down or
    /// captured: background drives call this every time, and an unconditional
    /// wake would schedule the next background drive forever.
    pub(crate) fn clear_active_pointers(&self) {
        let mut state = self.state.borrow_mut();
        if state.active_pointers.is_empty() && !state.surface.has_pointer_captures() {
            return;
        }
        state.active_pointers.clear();
        let result = state
            .surface
            .release_pointer_captures()
            .map_err(RuntimeBindingError::from);
        state.record(result);
    }

    /// The node holding `pointer`'s capture, if any.
    pub(crate) fn pointer_capture_target(
        &self,
        pointer: whisker_protocol::PointerId,
    ) -> Option<NodeId> {
        self.state.borrow().surface.pointer_capture_target(pointer)
    }

    /// Fires `event` on `target`'s listeners below the element that captured its pointer.
    pub(crate) fn dispatch_below_capture(
        &self,
        event: &InputEvent,
        target: NodeId,
    ) -> Result<(), RuntimeInputError> {
        let (firings, body) = {
            let state = self.state.borrow();
            let (Some(root), Some(pointer)) = (state.root, event.pointer) else {
                return Ok(());
            };
            let Some(physical) = state.node_elements.get(&target).copied() else {
                return Ok(());
            };
            let mut above = Vec::new();
            let mut current = state
                .surface
                .pointer_capture_target(pointer.id)
                .and_then(|node| state.node_elements.get(&node).copied());
            while let Some(element) = current {
                above.push(element);
                current = state.elements.get(&element).and_then(|entry| entry.parent);
            }
            let Ok(planned) = state.plan_element_event(
                root,
                target,
                physical,
                event.kind.name(Some(pointer.kind)),
            ) else {
                return Ok(());
            };
            let firings = planned
                .into_iter()
                .filter(|(current_target, _)| !above.contains(current_target))
                .map(|(current_target, callback)| {
                    let local = state.element_local_point(current_target, pointer.position);
                    (callback, state.element_target_value(current_target), local)
                })
                .collect::<Vec<_>>();
            (
                firings,
                input_body(
                    event,
                    &state.active_pointers,
                    state.element_target_value(physical),
                ),
            )
        };
        for (callback, current_target, local) in firings {
            callback(with_current_target(&body, current_target, local));
        }
        Ok(())
    }

    /// Hit-tests and routes one Host-normalized event through Rust listeners.
    pub fn dispatch_input(&self, event: &InputEvent) -> Result<InputDispatch, RuntimeInputError> {
        self.dispatch_input_with_presentation(event, &[])
    }

    /// Applies coalesced Host presentation state, then hit-tests and routes one event.
    pub fn dispatch_input_with_presentation(
        &self,
        event: &InputEvent,
        presentation: &[HostPresentationUpdate],
    ) -> Result<InputDispatch, RuntimeInputError> {
        let (target, firings, body, caught) = {
            let mut state = self.state.borrow_mut();
            state
                .take_binding_error()
                .map_err(RuntimeInputError::Binding)?;
            if event.surface != state.surface.surface() {
                return Err(RuntimeInputError::SurfaceMismatch {
                    expected: state.surface.surface(),
                    received: event.surface,
                });
            }
            event.validate().map_err(RuntimeInputError::InvalidInput)?;
            validate_presentation(presentation)?;
            track_active_pointer(&mut state.active_pointers, event);
            state.apply_presentation(presentation)?;
            let root = state.root.ok_or(RuntimeInputError::MissingRoot)?;
            if event.kind == whisker_protocol::InputEventKind::Wheel {
                match state.plan_wheel(root, event)? {
                    Some(planned) => planned,
                    None => return Ok(InputDispatch::default()),
                }
            } else {
                let captured = event
                    .pointer
                    .and_then(|pointer| state.surface.pointer_capture_target(pointer.id));
                // A Host that ended the previous sequence without an up or a cancel must not have
                // its capture claim the next contact with the same id.
                let captured = match (&event.kind, captured, event.pointer) {
                    (whisker_protocol::InputEventKind::PointerDown, Some(stale), Some(pointer)) => {
                        state
                            .surface
                            .release_pointer_capture(stale, pointer.id)
                            .map_err(RuntimeBindingError::from)
                            .map_err(RuntimeInputError::Binding)?;
                        None
                    }
                    _ => captured,
                };
                let target = if let Some(captured) = captured {
                    if let (
                        whisker_protocol::InputEventKind::PointerUp
                        | whisker_protocol::InputEventKind::PointerCancel,
                        Some(pointer),
                    ) = (&event.kind, event.pointer)
                    {
                        state
                            .surface
                            .release_pointer_capture(captured, pointer.id)
                            .map_err(RuntimeBindingError::from)
                            .map_err(RuntimeInputError::Binding)?;
                    }
                    Some(captured)
                } else if let Some(target) = event.target {
                    if state.surface.node(target).is_none() {
                        // A Host may have queued this event while the preceding
                        // frame removed its target. Treat that normal race as an
                        // unhandled event rather than poisoning the surface.
                        return Ok(InputDispatch::default());
                    }
                    Some(target)
                } else if let Some(pointer) = event.pointer {
                    state
                        .surface
                        .hit_test(root, pointer.position)
                        .map_err(RuntimeBindingError::from)
                        .map_err(RuntimeInputError::Binding)?
                } else {
                    None
                };
                let Some(target) = target else {
                    return Ok(InputDispatch::default());
                };
                if matches!(&event.kind, whisker_protocol::InputEventKind::Named(name) if name == "textqueryresult")
                {
                    let consumed = state.text_queries.borrow_mut().complete(
                        target,
                        state.surface.node(target),
                        &event.detail,
                    );
                    return Ok(InputDispatch {
                        target: Some(target),
                        consumed,
                        ..InputDispatch::default()
                    });
                }
                if matches!(&event.kind, whisker_protocol::InputEventKind::Named(name) if name == "selectionchange")
                {
                    if let Some(text) = state
                        .surface
                        .node(target)
                        .and_then(|node| node.text())
                        .filter(|text| text.paragraph.is_some())
                    {
                        let revision_matches = match &event.detail {
                        WhiskerValue::Map(fields) => fields.get("revision").is_none_or(|revision| matches!(revision, WhiskerValue::Int(id) if u64::try_from(*id).ok() == text.prepared_content.map(|id| id.get()))),
                        _ => false,
                    };
                        if !revision_matches || !state.paragraph_input_is_current(target) {
                            return Ok(InputDispatch::default());
                        }
                    }
                }
                if event.pointer.is_some()
                    && !state.paragraph_input_is_current_at(target, event.presentation_revision)
                {
                    return Ok(InputDispatch::default());
                }
                let activation = matches!(&event.kind, whisker_protocol::InputEventKind::Named(name) if name == "textactivate");
                let action = if activation {
                    state.paragraph_action(target, &event.detail)
                } else {
                    None
                };
                if activation && action.is_none() {
                    return Ok(InputDispatch::default());
                }
                let event_name = if activation {
                    "tap"
                } else {
                    event.kind.name(event.pointer.map(|pointer| pointer.kind))
                };
                let physical = state
                    .node_elements
                    .get(&target)
                    .copied()
                    .ok_or(RuntimeInputError::UnknownTarget { node: target })?;
                let inline = event
                    .pointer
                    .and_then(|pointer| {
                        state.surface.scene().text_span_at(target, pointer.position)
                    })
                    .and_then(|span| u32::try_from(span.get() - 1).ok())
                    .map(Element::from_raw);
                let logical = action.or(inline).unwrap_or(physical);
                if !state.elements.contains_key(&logical) {
                    return Ok(InputDispatch::default());
                }
                let (planned, caught) =
                    state.plan_element_event_within(root, target, logical, event_name, None)?;
                (
                    target,
                    state.firings(planned, event.pointer.map(|pointer| pointer.position)),
                    input_body(
                        event,
                        &state.active_pointers,
                        state.element_target_value(logical),
                    ),
                    caught,
                )
            }
        };

        let listener_count = firings.len();
        for (callback, current_target, local) in firings {
            callback(with_current_target(&body, current_target, local));
        }
        Ok(InputDispatch {
            target: Some(target),
            consumed: listener_count > 0,
            listener_count,
            queued: false,
            caught,
        })
    }

    /// Applies one deferred Host measurement and invalidates its layout users.
    pub fn apply_measurement_ready(
        &self,
        ready: &MeasurementReady,
    ) -> Result<DeferredMeasurementApply, RuntimeBindingError> {
        let mut state = self.state.borrow_mut();
        state.take_binding_error()?;
        state
            .surface
            .apply_measurement_ready(ready)
            .map_err(RuntimeBindingError::from)
    }

    /// Enqueues one typed non-frame resource command for the Host. Loads for
    /// one ID must use a strictly increasing generation.
    pub fn enqueue_resource_command(
        &self,
        command: ResourceCommand,
    ) -> Result<(), RuntimeResourceError> {
        let mut state = self.state.borrow_mut();
        state.enqueue_resource_command(command, false)?;
        crate::runtime_wake::wake_window();
        Ok(())
    }

    /// Drains pending resource commands in enqueue order. Hosts call this at a
    /// short runtime boundary and copy borrowed byte payloads only once.
    pub fn take_resource_commands(&self) -> Vec<ResourceCommand> {
        self.state
            .borrow_mut()
            .resource_commands
            .drain(..)
            .collect()
    }

    /// Applies one typed Host completion with generation safety.
    pub fn apply_resource_event(
        &self,
        event: &ResourceEvent,
    ) -> Result<ResourceEventApply, RuntimeResourceError> {
        event
            .validate()
            .map_err(RuntimeResourceError::InvalidMessage)?;
        let (resource, generation) = match event {
            ResourceEvent::Ready {
                resource,
                generation,
                ..
            }
            | ResourceEvent::Failed {
                resource,
                generation,
                ..
            } => (*resource, *generation),
        };
        let mut state = self.state.borrow_mut();
        if !state
            .known_resource_generations
            .contains(&(resource, generation))
        {
            return Err(RuntimeResourceError::UnknownGeneration {
                resource,
                generation,
            });
        }
        if state.resource_generations.get(&resource).copied() != Some(generation)
            || state
                .released_resource_generations
                .contains(&(resource, generation))
        {
            return Ok(ResourceEventApply::Stale);
        }
        if state.background_resources.owns(resource) {
            // This only changes manager state. Scene mutation is intentionally
            // deferred to drive_layout/present, outside the Host callback.
            let known = state.background_resources.apply_event(event);
            debug_assert!(known);
        }
        state
            .resource_events
            .insert((resource, generation), event.clone());
        Ok(ResourceEventApply::Applied)
    }

    /// Returns the accepted completion for one current resource generation.
    pub fn resource_event(&self, resource: ResourceId, generation: u64) -> Option<ResourceEvent> {
        self.state
            .borrow()
            .resource_events
            .get(&(resource, generation))
            .cloned()
    }

    /// Runs Taffy and all synchronously available Host measurements.
    pub fn drive_layout<Provider: MeasurementProvider>(
        &self,
        viewport: LayoutSize,
        environment_epoch: u64,
        provider: &mut Provider,
        options: LayoutOptions,
    ) -> Result<LayoutProgress, RuntimeLayoutError<Provider::Error>> {
        let (layout, notifications, batch_end_notifications) = {
            let mut state = self.state.borrow_mut();
            state
                .take_binding_error()
                .map_err(RuntimeLayoutError::Binding)?;
            state
                .flush_background_projections()
                .map_err(RuntimeLayoutError::Binding)?;
            state
                .flush_view_measurements()
                .map_err(RuntimeLayoutError::Binding)?;
            let root = state.root.ok_or(RuntimeLayoutError::MissingRoot)?;
            let BindingState {
                surface,
                node_elements,
                view_measurements,
                ..
            } = &mut *state;
            let mut provider = view_measurement::ViewMeasurer {
                host: provider,
                elements: node_elements,
                views: view_measurements,
            };
            let layout = surface
                .drive_layout(root, viewport, environment_epoch, &mut provider, options)
                .map_err(RuntimeLayoutError::Measurement)?;
            let transform_updates =
                BindingState::active_transform_updates(&state.elements, &state.surface);
            BindingState::apply_transform_updates(transform_updates, &mut state.surface)
                .map_err(RuntimeLayoutError::Binding)?;
            let notifications = if layout.has_layout() {
                let mut notifications = Vec::new();
                let BindingState {
                    surface, elements, ..
                } = &mut *state;
                if let Some(last_layout) = surface.last_layout() {
                    for entry in elements.values_mut() {
                        let Some(observers) = entry.layout_observers.as_mut() else {
                            continue;
                        };
                        let Some((geometry, participation)) = entry.node.and_then(|node| {
                            last_layout
                                .get_with_participation(node)
                                .map(|(geometry, participation)| (*geometry, participation))
                        }) else {
                            continue;
                        };
                        let observation = LayoutObservation {
                            geometry,
                            margin_box_size: entry
                                .node
                                .and_then(|node| last_layout.margin_box_size(node))
                                .expect("observed layout node"),
                            participation,
                        };
                        if observers.last_notified == Some(observation) {
                            continue;
                        }
                        observers.last_notified = Some(observation);
                        notifications.extend(
                            observers
                                .callbacks
                                .iter()
                                .cloned()
                                .map(|callback| (callback, observation)),
                        );
                    }
                }
                notifications
            } else {
                Vec::new()
            };
            let batch_end_notifications = if layout.has_layout() {
                state
                    .elements
                    .values()
                    .flat_map(|entry| entry.layout_batch_end_observers.iter().cloned())
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            (layout, notifications, batch_end_notifications)
        };
        if !notifications.is_empty() || !batch_end_notifications.is_empty() {
            // List observers can mount several rows and resize their spacers.
            // Commit those mutations together, as we do for reactive updates.
            self.begin_mutation_batch();
            with_installed_renderer(self.renderer(), || {
                for (callback, observation) in notifications {
                    callback(observation);
                }
                for callback in batch_end_notifications {
                    callback();
                }
            });
            self.finish_mutation_batch()
                .map_err(RuntimeLayoutError::Binding)?;
        }
        Ok(layout)
    }

    /// Presents the next transaction and records the Host acknowledgement.
    pub fn present<Sink: FrameSink>(
        &self,
        viewport_epoch: u32,
        sink: &mut Sink,
    ) -> Result<
        Option<whisker_engine::whisker_protocol::ApplyResult>,
        RuntimePresentError<Sink::Error>,
    > {
        let mut state = self.state.borrow_mut();
        state
            .take_binding_error()
            .map_err(RuntimePresentError::Binding)?;
        state
            .flush_background_projections()
            .map_err(RuntimePresentError::Binding)?;
        // Capture eligibility before calling the sink. A detached node or an
        // unfinished List relayout must not be released by an unrelated frame.
        let applied_elements = if !state.surface.needs_layout() {
            state.frame_applied_callbacks.keys().copied().filter(|handle| {
                let Some(node) = state.elements.get(handle).and_then(|entry| entry.node) else {
                    return false;
                };
                let Some(layout) = state.surface.last_layout() else {
                    return false;
                };
                layout.get_with_participation(node).is_some_and(|(_, participation)| {
                    participation == whisker_engine::whisker_layout::LayoutParticipation::Participating
                })
            }).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let (presentation, paragraph_changes) = {
            let BindingState {
                surface,
                presented_paragraphs,
                ..
            } = &mut *state;
            let mut capture =
                paragraph_presentation::ParagraphFrameSink::new(sink, presented_paragraphs);
            let presentation = surface
                .present(viewport_epoch, &mut capture)
                .map_err(RuntimePresentError::Present)?;
            (presentation, capture.changed)
        };
        if matches!(
            presentation,
            Some(whisker_engine::whisker_protocol::ApplyResult::Accepted { .. })
        ) {
            state.commit_paragraph_presentations(&paragraph_changes);
            let commands = state.background_resources.accept_frame();
            state.enqueue_automatic_commands(commands);
        }
        let notifications = if matches!(
            presentation,
            Some(whisker_engine::whisker_protocol::ApplyResult::Accepted { .. })
        ) {
            state.text_layout_notifications()
        } else {
            Vec::new()
        };
        let applied_callbacks =
            if let Some(whisker_protocol::ApplyResult::Accepted { revision }) = presentation {
                applied_elements
                    .into_iter()
                    .flat_map(|element| {
                        state
                            .frame_applied_callbacks
                            .remove(&element)
                            .unwrap_or_default()
                    })
                    .map(|callback| (callback, revision))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
        drop(state);
        if !applied_callbacks.is_empty() || !notifications.is_empty() {
            with_installed_renderer(self.renderer(), || {
                for (callback, revision) in applied_callbacks {
                    callback(revision);
                }
                for (callback, body) in notifications {
                    callback(body);
                }
            });
        }
        Ok(presentation)
    }

    /// Runs Host measurement, final layout, and transactional presentation.
    pub fn render_frame<Provider: MeasurementProvider, Sink: FrameSink>(
        &self,
        viewport: LayoutSize,
        environment_epoch: u64,
        viewport_epoch: u32,
        provider: &mut Provider,
        sink: &mut Sink,
        options: LayoutOptions,
    ) -> Result<RuntimeFrame, RuntimeFrameError<Provider::Error, Sink::Error>> {
        self.render_frame_timed(
            viewport,
            environment_epoch,
            viewport_epoch,
            provider,
            sink,
            options,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_frame_timed<Provider: MeasurementProvider, Sink: FrameSink>(
        &self,
        viewport: LayoutSize,
        environment_epoch: u64,
        viewport_epoch: u32,
        provider: &mut Provider,
        sink: &mut Sink,
        options: LayoutOptions,
        present_time: Option<&mut std::time::Duration>,
    ) -> Result<RuntimeFrame, RuntimeFrameError<Provider::Error, Sink::Error>> {
        self.state.borrow_mut().list_layout_requested = false;
        let mut layout = self
            .drive_layout(viewport, environment_epoch, provider, options)
            .map_err(RuntimeFrameError::Layout)?;
        for _ in 1..MAX_LIST_LAYOUT_PASSES {
            let needs_list_layout = {
                let mut state = self.state.borrow_mut();
                std::mem::take(&mut state.list_layout_requested) && state.surface.needs_layout()
            };
            if !layout.has_layout() || !needs_list_layout {
                break;
            }
            layout = self
                .drive_layout(viewport, environment_epoch, provider, options)
                .map_err(RuntimeFrameError::Layout)?;
        }
        let presentation = if layout.has_layout() {
            let start = crate::frame_timing::now_if(present_time.is_some());
            let presentation = self
                .present(viewport_epoch, sink)
                .map_err(RuntimeFrameError::Present)?;
            if let (Some(present_time), Some(start)) = (present_time, start) {
                *present_time = start.elapsed();
            }
            presentation
        } else {
            None
        };
        Ok(RuntimeFrame {
            layout,
            presentation,
        })
    }
}

#[derive(Clone)]
struct BoundElement {
    kind: BoundElementKind,
    node: Option<NodeId>,
    parent: Option<Element>,
    children: Vec<Element>,
    base_specified: SpecifiedStyle,
    specified: SpecifiedStyle,
    resolved: Option<ResolvedNodeStyle>,
    resolution: RefCell<Option<CachedStyleResolution>>,
    text: Option<PlainTextInput>,
    raw_text: String,
    id: String,
    accessibility: Accessibility,
    listeners: HashMap<String, Vec<RuntimeListener>>,
    last_text_layout: Option<WhiskerValue>,
    text_selectable: Option<bool>,
    text_geometry: bool,
    inline_truncation: bool,
    layout_observers: Option<Box<LayoutObservers>>,
    layout_batch_end_observers: Vec<Rc<dyn Fn() + 'static>>,
    style_initialized: bool,
    view_styles: ViewStyles,
    opacity_transition: Option<Box<ActiveTransition<f32>>>,
    color_transitions: Option<Box<ActiveColorTransitions>>,
    text_color_transition: Option<Box<ActiveTransition<RgbaColor>>>,
    transform_transition: Option<Box<ActiveTransition<ComputedTransformStyle>>>,
    layout_transitions: Option<Box<ActivePropertyTransitions>>,
    animations: Vec<ActiveKeyframeAnimation>,
    pending_motion_events: VecDeque<PendingMotionEvent>,
}

// One result per element. The base style is immutable; parent values and
// environment are compared explicitly.
#[derive(Clone)]
struct CachedStyleResolution {
    specified: SpecifiedStyle,
    parent: Option<InheritedStyle>,
    environment: StyleEnvironment,
    resolved: ResolvedNodeStyle,
}

#[derive(Clone, Default)]
struct LayoutObservers {
    callbacks: Vec<Rc<dyn Fn(LayoutObservation) + 'static>>,
    last_notified: Option<LayoutObservation>,
}

#[derive(Clone)]
enum BoundElementKind {
    RawText,
    Registered { registration: ElementRegistration },
}

impl BoundElementKind {
    fn is_raw_text(&self) -> bool {
        matches!(self, Self::RawText)
    }

    fn accepts_plain_text(&self) -> bool {
        matches!(
            self,
            Self::Registered { registration }
                if registration.child_policy.accepts_plain_text()
        )
    }

    fn is_rich_text(&self) -> bool {
        self.registration().is_some_and(|registration| {
            registration.child_policy == whisker_engine::whisker_protocol::ChildPolicy::RichText
        })
    }

    fn accepts_elements(&self) -> bool {
        match self {
            Self::RawText => false,
            Self::Registered { registration } => registration.child_policy.accepts_elements(),
        }
    }

    fn receives_text_style(&self) -> bool {
        matches!(
            self,
            Self::Registered { registration } if registration.text_style
        )
    }

    fn registration(&self) -> Option<&ElementRegistration> {
        match self {
            Self::RawText => None,
            Self::Registered { registration } => Some(registration),
        }
    }

    /// The property that carries a member of a View, and whether the View is written in C++,
    /// where each has its own registration.
    fn view_property(&self, member: u32) -> (PropertyId, bool) {
        let registration = self.registration();
        let declared = PropertyId::new(member)
            .filter(|id| registration.is_some_and(|it| it.property(*id).is_some()));
        (
            declared.unwrap_or(PropertyId::view_member(member)),
            declared.is_some(),
        )
    }

    /// The command that carries an operation of a View.
    fn view_command(&self, member: u32) -> CommandId {
        let registration = self.registration();
        CommandId::new(member)
            .filter(|id| registration.is_some_and(|it| it.command(*id).is_some()))
            .unwrap_or(CommandId::view_member(member))
    }
}

impl BoundElement {
    fn effective_specified(&self) -> SpecifiedStyle {
        self.base_specified.clone().merge(self.specified.clone())
    }

    fn view_style_values(&self, style: &ComputedStyle) -> Vec<(PropertyId, WhiskerValue)> {
        let styles = self.view_styles.iter();
        styles
            .map(|&(view_style, member)| {
                let (property, is_cpp) = self.kind.view_property(member);
                (property, view_style.value(style, is_cpp, view_color))
            })
            .collect()
    }

    fn color_property(&self) -> Option<PropertyId> {
        let mut styles = self.view_styles.iter();
        let (_, member) = styles.find(|(style, _)| *style == ViewStyle::Color)?;
        Some(self.kind.view_property(*member).0)
    }
}

fn view_color(color: &whisker_engine::whisker_style::ColorValue) -> i64 {
    RgbaColor::from_paint(&lower_color(color)).map_or(0xff00_0000, RgbaColor::argb)
}

fn active_transform_origin(
    entry: &BoundElement,
) -> Option<(ComputedLengthPercentage, ComputedLengthPercentage)> {
    let keyframe_origin = entry.animations.iter().rev().find_map(|animation| {
        match animation.current.get(&StyleProperty::TransformOrigin) {
            Some(AnimatedPropertyValue::TransformOrigin { x, y }) => Some((*x, *y)),
            _ => None,
        }
    });
    entry
        .layout_transitions
        .as_deref()
        .and_then(|transitions| transitions.0.get(&StyleProperty::TransformOrigin))
        .and_then(|transition| match &transition.current {
            AnimatedPropertyValue::TransformOrigin { x, y } => Some((*x, *y)),
            _ => None,
        })
        .or(keyframe_origin)
}

#[derive(Clone)]
struct RuntimeListener {
    bind_type: BindType,
    callback: Rc<dyn Fn(WhiskerValue) + 'static>,
}

type PlannedListener = (Element, Rc<dyn Fn(WhiskerValue) + 'static>);
type Firing = (
    Rc<dyn Fn(WhiskerValue) + 'static>,
    WhiskerValue,
    Option<(InputPoint, LayoutRect)>,
);
type PlannedInput = (NodeId, Vec<Firing>, WhiskerValue, bool);

/// How long, in milliseconds, a pause between wheel events may last within one gesture.
const WHEEL_LATCH_MS: f64 = 150.0;

/// Where the wheel gesture going on is delivered.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Latched {
    Node(NodeId),
    /// A native scroll container took it, so the rest of the gesture reaches no listener.
    Native,
}

#[derive(Clone, Copy, Debug)]
struct WheelLatch {
    to: Latched,
    at_ms: f64,
}
type FrameAppliedCallback = Box<dyn FnOnce(u64)>;

struct BindingState {
    surface: SurfaceEngine,
    environment: StyleEnvironment,
    registry: ElementRegistry,
    last_element: Option<u32>,
    elements: FxHashMap<Element, BoundElement>,
    node_elements: FxHashMap<NodeId, Element>,
    text_queries: Rc<RefCell<crate::text_query::Queries>>,
    text_layout_observed: FxHashSet<Element>,
    frame_applied_callbacks: FxHashMap<Element, Vec<FrameAppliedCallback>>,
    view_measurements: FxHashMap<Element, view_measurement::Binding>,
    #[cfg(debug_assertions)]
    text_style_diagnostics: RefCell<
        HashSet<(
            Element,
            Option<whisker_engine::whisker_style::StyleProperty>,
        )>,
    >,
    presented_paragraphs: FxHashMap<NodeId, paragraph_presentation::PresentedParagraph>,
    root: Option<NodeId>,
    error: Option<RuntimeBindingError>,
    resource_commands: VecDeque<ResourceCommand>,
    resource_generations: FxHashMap<ResourceId, u64>,
    known_resource_generations: FxHashSet<(ResourceId, u64)>,
    released_resource_generations: FxHashSet<(ResourceId, u64)>,
    resource_events: FxHashMap<(ResourceId, u64), ResourceEvent>,
    background_resources: BackgroundResourceManager,
    mutation_batch: Option<MutationBatch>,
    list_layout_requested: bool,
    // Down order is what `touches` exposes, so a hash map would reshuffle
    // fingers between the events of one gesture.
    active_pointers: Vec<PointerInput>,
    wheel_latch: Option<WheelLatch>,
    base_resolutions: FxHashMap<ElementTypeId, (StyleEnvironment, ResolvedNodeStyle)>,
    initial_inherited: RefCell<Option<(StyleEnvironment, InheritedStyle)>>,
    #[cfg(test)]
    subtree_commit_count: usize,
    #[cfg(test)]
    style_resolution_count: std::cell::Cell<usize>,
    #[cfg(test)]
    motion_snapshot_count: std::cell::Cell<usize>,
}

struct MutationBatch {
    // Batches are nestable so future runtime boundaries can compose without
    // accidentally committing an outer event halfway through.
    depth: usize,
    // Preserve first-dirtied order for deterministic frame construction.
    dirty_elements: Vec<Element>,
    // The first snapshot wins when one handler writes the same style more
    // than once: transitions run from the pre-event value to the final value.
    style_changes: Vec<(Element, PendingStyleChange)>,
}

struct PendingStyleChange {
    previous: SpecifiedStyle,
    snapshots: Vec<MotionSnapshot>,
    captures_descendants: bool,
}

struct EnvironmentStyleUpdate {
    element: Element,
    node: Option<NodeId>,
    resolved: ResolvedNodeStyle,
    text: Option<PlainTextInput>,
}

fn validate_presentation(presentation: &[HostPresentationUpdate]) -> Result<(), RuntimeInputError> {
    if presentation.iter().all(|update| update.is_valid()) {
        Ok(())
    } else {
        Err(RuntimeInputError::InvalidPresentation)
    }
}

impl BindingState {
    fn apply_presentation(
        &mut self,
        presentation: &[HostPresentationUpdate],
    ) -> Result<(), RuntimeInputError> {
        for update in presentation {
            match *update {
                HostPresentationUpdate::ScrollOffset { node, offset } => {
                    // The Host can observe a scroll callback immediately
                    // before a committed frame removes that native node.
                    // Keep newer updates in the same coalesced batch and
                    // route the input against the current retained scene.
                    if self.surface.node(node).is_none() {
                        continue;
                    }
                    self.surface
                        .update_host_scroll_offset(node, [offset.x, offset.y])
                        .map_err(RuntimeBindingError::from)
                        .map_err(RuntimeInputError::Binding)?;
                }
            }
        }
        Ok(())
    }

    fn target_value(&self, node: NodeId) -> WhiskerValue {
        let element = self.node_elements.get(&node).copied();
        element.map_or(WhiskerValue::Null, |element| {
            self.element_target_value(element)
        })
    }

    /// Maps a surface-space pointer into one element's border-box space.
    ///
    /// Inline spans have no retained node, so they report no local geometry.
    fn element_local_point(
        &self,
        element: Element,
        point: InputPoint,
    ) -> Option<(InputPoint, LayoutRect)> {
        let node = self.elements.get(&element)?.node?;
        self.surface.local_point(node, point)
    }

    fn element_target_value(&self, element: Element) -> WhiskerValue {
        let metadata = self.elements.get(&element);
        let uid = metadata
            .and_then(|entry| entry.node)
            .map_or((1_u64 << 63) | u64::from(element.0), NodeId::get);
        WhiskerValue::map([
            (
                "id",
                WhiskerValue::String(metadata.map(|entry| entry.id.clone()).unwrap_or_default()),
            ),
            ("uid", WhiskerValue::Int(uid as i64)),
        ])
    }

    fn begin_mutation_batch(&mut self) {
        if let Some(batch) = &mut self.mutation_batch {
            batch.depth += 1;
            return;
        }
        self.mutation_batch = Some(MutationBatch {
            depth: 1,
            dirty_elements: Vec::new(),
            style_changes: Vec::new(),
        });
    }

    fn finish_mutation_batch(&mut self) -> Result<(), RuntimeBindingError> {
        let Some(batch) = &mut self.mutation_batch else {
            return Ok(());
        };
        if batch.depth > 1 {
            batch.depth -= 1;
            return Ok(());
        }
        let batch = self
            .mutation_batch
            .take()
            .expect("the outermost mutation batch remains installed");
        let recorded_error = self.error.take();
        if let Err(error) = self.apply_subtrees_now(&batch.dirty_elements) {
            Self::restore_style_changes(&mut self.elements, batch.style_changes);
            return Err(error);
        }
        let snapshots = batch
            .style_changes
            .into_iter()
            .flat_map(|(_, change)| change.snapshots)
            // An event may style an element and dispose its owning view in
            // the same reactive flush (an instant route pop is the common
            // case). The retained-scene mutation has already removed that
            // element, so its pre-event motion snapshot is stale and must not
            // be configured against the now-released handle. A parent style
            // change can capture snapshots for a whole subtree, hence this
            // filters individual snapshots rather than only top-level style
            // changes.
            .filter(|snapshot| self.elements.contains_key(&snapshot.element))
            .collect::<Vec<_>>();
        if !snapshots.is_empty()
            && let Err(error) = self.configure_style_motion(snapshots)
        {
            return Err(error);
        }
        recorded_error.map_or(Ok(()), Err)
    }

    fn restore_style_changes(
        elements: &mut FxHashMap<Element, BoundElement>,
        changes: Vec<(Element, PendingStyleChange)>,
    ) {
        for (element, change) in changes {
            if let Some(entry) = elements.get_mut(&element) {
                entry.specified = change.previous;
            }
        }
    }

    fn mark_subtree_dirty(&mut self, element: Element) {
        let Some(batch) = &mut self.mutation_batch else {
            return;
        };
        if !batch.dirty_elements.contains(&element) {
            batch.dirty_elements.push(element);
        }
    }

    fn minimal_dirty_roots(&self, dirty: Vec<Element>) -> Vec<Element> {
        let dirty = dirty
            .into_iter()
            .filter(|element| self.elements.contains_key(element))
            .collect::<Vec<_>>();
        let dirty_set = dirty.iter().copied().collect::<HashSet<_>>();
        dirty
            .into_iter()
            .filter(|element| {
                let mut parent = self.elements.get(element).and_then(|entry| entry.parent);
                while let Some(candidate) = parent {
                    if dirty_set.contains(&candidate) {
                        return false;
                    }
                    parent = self.elements.get(&candidate).and_then(|entry| entry.parent);
                }
                true
            })
            .collect()
    }

    fn take_binding_error(&mut self) -> Result<(), RuntimeBindingError> {
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn record(&mut self, result: Result<(), RuntimeBindingError>) {
        match result {
            Ok(()) => crate::runtime_wake::wake_window(),
            Err(error) if self.error.is_none() => self.error = Some(error),
            Err(_) => {}
        }
    }

    fn defer_binding_error(&mut self, error: RuntimeBindingError) {
        if self.error.is_none() {
            self.error = Some(error);
        }
    }

    fn enqueue_resource_command(
        &mut self,
        command: ResourceCommand,
        automatic: bool,
    ) -> Result<(), RuntimeResourceError> {
        command
            .validate()
            .map_err(RuntimeResourceError::InvalidMessage)?;
        let resource = match &command {
            ResourceCommand::Load(request) => request.resource,
            ResourceCommand::Release { resource, .. } => *resource,
        };
        if !automatic && self.background_resources.owns(resource) {
            return Err(RuntimeResourceError::AutomaticResourceId { resource });
        }
        match &command {
            ResourceCommand::Load(request) => {
                if let Some(current) = self.resource_generations.get(&request.resource).copied()
                    && request.generation <= current
                {
                    return Err(RuntimeResourceError::NonMonotonicGeneration {
                        resource: request.resource,
                        current,
                        received: request.generation,
                    });
                }
                self.resource_generations
                    .insert(request.resource, request.generation);
                self.known_resource_generations
                    .insert((request.resource, request.generation));
            }
            ResourceCommand::Release {
                resource,
                generation,
            } => {
                if !self
                    .known_resource_generations
                    .contains(&(*resource, *generation))
                {
                    return Err(RuntimeResourceError::UnknownGeneration {
                        resource: *resource,
                        generation: *generation,
                    });
                }
                self.released_resource_generations
                    .insert((*resource, *generation));
            }
        }
        self.resource_commands.push_back(command);
        Ok(())
    }

    fn enqueue_automatic_commands(&mut self, commands: Vec<ResourceCommand>) {
        for command in commands {
            self.enqueue_resource_command(command, true)
                .expect("automatic resource commands preserve lifecycle invariants");
        }
    }

    fn externally_used_resource_ids(&self) -> FxHashSet<ResourceId> {
        self.resource_generations.keys().copied().collect()
    }

    fn flush_background_projections(&mut self) -> Result<(), RuntimeBindingError> {
        let projections = self.background_resources.dirty_projections();
        if projections.is_empty() {
            return Ok(());
        }
        let prepared = projections
            .iter()
            // A node can be released between completion delivery and the next
            // safe boundary. `remove_nodes` normally removes its dirty bit,
            // while this guard keeps the boundary robust to duplicate release.
            .filter(|projection| self.surface.node(projection.node).is_some())
            .map(|BackgroundProjection { node, layers }| {
                self.surface
                    .prepare_background_layers(*node, layers.clone(), None)
            })
            .collect::<Result<Vec<_>, _>>()?;
        for layers in prepared {
            self.surface.apply_background_layers(layers);
        }
        self.background_resources
            .commit_dirty_projections(&projections);
        Ok(())
    }

    fn update_environment(
        &mut self,
        environment: StyleEnvironment,
    ) -> Result<bool, RuntimeBindingError> {
        self.take_binding_error()?;
        // Validate even an empty surface before accepting Host-owned metrics.
        resolve_style(&SpecifiedStyle::new(), None, environment)?;
        if environment == self.environment {
            return Ok(false);
        }

        let roots = self
            .elements
            .iter()
            .filter_map(|(element, entry)| {
                (entry.node.is_some() && entry.parent.is_none()).then_some(*element)
            })
            .collect::<Vec<_>>();
        let mut updates = Vec::with_capacity(self.node_elements.len());
        for root in roots {
            self.resolve_environment_subtree(root, None, environment, &mut updates)?;
        }

        let mut surface = self.surface.clone();
        let mut background_resources = self.background_resources.clone();
        let externally_used = self.externally_used_resource_ids();
        let mut resource_commands = Vec::new();
        for update in &updates {
            let Some(node) = update.node else { continue };
            surface.update_computed_style(node, update.resolved.computed())?;
            if self.element(update.element)?.kind.receives_text_style() {
                surface.set_text_style(node, update.resolved.computed())?;
            }
            let entry = self.element(update.element)?;
            for (property, value) in entry.view_style_values(update.resolved.computed()) {
                surface.set_property(node, property, value)?;
            }
            let background = background_resources.reconcile_node(
                node,
                &update.resolved.computed().paint().background_images,
                &update.resolved.computed().paint().background_layers,
                &externally_used,
            )?;
            surface.set_background_layers(node, background.layers)?;
            resource_commands.extend(background.commands);
            if let Some(text) = &update.text {
                let paragraph =
                    self.compile_paragraph(update.element, text, &update.resolved, environment)?;
                surface.set_rich_text(
                    node,
                    &paragraph.input,
                    update.resolved.computed(),
                    &paragraph.runs,
                    &paragraph.attachments,
                )?;
            }
        }
        Self::reapply_active_transitions(&self.elements, &mut surface)?;

        surface.set_display_scale(environment.scale_factor());
        self.surface = surface;
        self.background_resources = background_resources;
        self.enqueue_automatic_commands(resource_commands);
        self.environment = environment;
        for update in updates {
            self.element_mut(update.element)?.resolved = Some(update.resolved);
        }
        Ok(true)
    }

    fn resolve_environment_subtree(
        &self,
        element: Element,
        parent: Option<&InheritedStyle>,
        environment: StyleEnvironment,
        updates: &mut Vec<EnvironmentStyleUpdate>,
    ) -> Result<(), RuntimeBindingError> {
        let entry = self.element(element)?;
        if entry.kind.is_raw_text() {
            return Ok(());
        }
        let node = entry.node;
        let resolved = self.resolve_node_style(element, &entry.specified, parent, environment)?;
        let children = entry.children.clone();
        updates.push(EnvironmentStyleUpdate {
            element,
            node,
            resolved: resolved.clone(),
            text: entry.text.clone(),
        });
        for child in children {
            if !self.element(child)?.kind.is_raw_text() {
                self.resolve_environment_subtree(
                    child,
                    Some(resolved.inherited_for_children()),
                    environment,
                    updates,
                )?;
            }
        }
        Ok(())
    }

    fn allocate(&mut self, tag: ElementTag) -> Result<Element, RuntimeBindingError> {
        if tag == ElementTag::RawText {
            return self.allocate_registration(None);
        }
        let registration = self
            .registry
            .registration_for_builtin(tag)
            .cloned()
            .ok_or(RuntimeBindingError::MissingElementRegistration { tag })?;
        self.allocate_registration(Some(registration))
    }

    fn allocate_named(&mut self, name: &str) -> Result<Element, RuntimeBindingError> {
        let registration = self
            .registry
            .registration_for_name(name)
            .cloned()
            .ok_or_else(|| RuntimeBindingError::UnsupportedCustomElement {
                name: name.to_owned(),
            })?;
        self.allocate_registration(Some(registration))
    }

    fn base_resolution(
        &mut self,
        registration: &ElementRegistration,
        base_specified: &SpecifiedStyle,
    ) -> Result<ResolvedNodeStyle, RuntimeBindingError> {
        if let Some((environment, resolved)) = self.base_resolutions.get(&registration.element_type)
            && *environment == self.environment
        {
            return Ok(resolved.clone());
        }
        let resolved = resolve_style(base_specified, None, self.environment)?;
        self.base_resolutions.insert(
            registration.element_type,
            (self.environment, resolved.clone()),
        );
        Ok(resolved)
    }

    fn allocate_registration(
        &mut self,
        registration: Option<ElementRegistration>,
    ) -> Result<Element, RuntimeBindingError> {
        let id = crate::window::next_element_id(self.last_element)
            .ok_or(RuntimeBindingError::ElementIdExhausted)?;
        self.last_element = Some(id);
        let handle = Element::from_raw(id);
        let (kind, node, base_specified, resolved, text) = if let Some(registration) = registration
        {
            let base_specified = self.registry.base_style(&registration).clone();
            let resolved = self.base_resolution(&registration, &base_specified)?;
            let node = if registration.child_policy
                == whisker_engine::whisker_protocol::ChildPolicy::RichText
            {
                None
            } else {
                Some(self.surface.create_node(
                    registration.element_type,
                    resolved.computed().layout().clone(),
                )?)
            };
            let text = registration
                .child_policy
                .accepts_plain_text()
                .then(|| PlainTextInput::new(""));
            (
                BoundElementKind::Registered { registration },
                node,
                base_specified,
                Some(resolved),
                text,
            )
        } else {
            (
                BoundElementKind::RawText,
                None,
                SpecifiedStyle::new(),
                None,
                None,
            )
        };
        self.elements.insert(
            handle,
            BoundElement {
                kind,
                node,
                parent: None,
                children: Vec::new(),
                base_specified,
                specified: SpecifiedStyle::new(),
                resolution: RefCell::new(resolved.as_ref().map(|resolved| CachedStyleResolution {
                    specified: SpecifiedStyle::new(),
                    parent: None,
                    environment: self.environment,
                    resolved: resolved.clone(),
                })),
                resolved,
                text,
                raw_text: String::new(),
                id: String::new(),
                accessibility: Accessibility::default(),
                listeners: HashMap::new(),
                last_text_layout: None,
                text_selectable: None,
                text_geometry: false,
                inline_truncation: false,
                layout_observers: None,
                layout_batch_end_observers: Vec::new(),
                style_initialized: false,
                view_styles: &[],
                opacity_transition: None,
                color_transitions: None,
                text_color_transition: None,
                transform_transition: None,
                layout_transitions: None,
                animations: Vec::new(),
                pending_motion_events: VecDeque::new(),
            },
        );
        if let Some(node) = node {
            self.node_elements.insert(node, handle);
        }
        Ok(handle)
    }

    fn plan_event(
        &self,
        root: NodeId,
        target: NodeId,
        event_name: &str,
    ) -> Result<Vec<PlannedListener>, RuntimeInputError> {
        let element = self
            .node_elements
            .get(&target)
            .copied()
            .ok_or(RuntimeInputError::UnknownTarget { node: target })?;
        self.plan_element_event(root, target, element, event_name)
    }

    fn plan_element_event(
        &self,
        root: NodeId,
        target: NodeId,
        element: Element,
        event_name: &str,
    ) -> Result<Vec<PlannedListener>, RuntimeInputError> {
        self.plan_element_event_within(root, target, element, event_name, None)
            .map(|(firings, _)| firings)
    }

    /// Plans the capture and bubble listeners for `event_name` from `element` up to `boundary`, or
    /// to the root, and whether a catching listener stopped it.
    fn plan_element_event_within(
        &self,
        root: NodeId,
        target: NodeId,
        element: Element,
        event_name: &str,
        boundary: Option<Element>,
    ) -> Result<(Vec<PlannedListener>, bool), RuntimeInputError> {
        let mut chain = Vec::new();
        let mut current = Some(element);
        while let Some(element) = current {
            chain.push(element);
            current = self
                .elements
                .get(&element)
                .ok_or(RuntimeInputError::UnknownTarget { node: target })?
                .parent;
        }
        if chain.last() != self.node_elements.get(&root) {
            return Err(RuntimeInputError::TargetOutsideRoot { target, root });
        }
        if let Some(index) = boundary.and_then(|b| chain.iter().position(|e| *e == b)) {
            chain.truncate(index + 1);
        }
        let listeners_for = |element: Element| {
            self.elements
                .get(&element)
                .and_then(|element| element.listeners.get(event_name))
                .map(Vec::as_slice)
                .unwrap_or(&[])
        };
        let mut firings = Vec::new();
        let mut capture_caught = false;
        let mut caught = false;
        for node in chain.iter().rev().copied() {
            let mut stop = false;
            for listener in listeners_for(node) {
                match listener.bind_type {
                    BindType::CaptureCatch => {
                        firings.push((node, Rc::clone(&listener.callback)));
                        capture_caught = true;
                        stop = true;
                    }
                    BindType::CaptureBind => {
                        firings.push((node, Rc::clone(&listener.callback)));
                    }
                    BindType::Bind | BindType::Catch => {}
                }
            }
            if stop {
                break;
            }
        }
        if capture_caught {
            caught = true;
        } else {
            for node in chain {
                let mut stop = false;
                for listener in listeners_for(node) {
                    match listener.bind_type {
                        BindType::Catch => {
                            firings.push((node, Rc::clone(&listener.callback)));
                            stop = true;
                            caught = true;
                        }
                        BindType::Bind => {
                            firings.push((node, Rc::clone(&listener.callback)));
                        }
                        BindType::CaptureBind | BindType::CaptureCatch => {}
                    }
                }
                if stop {
                    break;
                }
            }
        }
        Ok((firings, caught))
    }

    fn firings(&self, planned: Vec<PlannedListener>, position: Option<InputPoint>) -> Vec<Firing> {
        planned
            .into_iter()
            .map(|(current_target, callback)| {
                let local = position.and_then(|p| self.element_local_point(current_target, p));
                (callback, self.element_target_value(current_target), local)
            })
            .collect()
    }

    /// Routes a wheel to the element it is latched to while one gesture goes on, or else to the
    /// element under the pointer, stopping below the native scroll container that takes it.
    fn plan_wheel(
        &mut self,
        root: NodeId,
        event: &InputEvent,
    ) -> Result<Option<PlannedInput>, RuntimeInputError> {
        let Some(pointer) = event.pointer else {
            return Ok(None);
        };
        let latched = self
            .wheel_latch
            .filter(|latch| (0.0..=WHEEL_LATCH_MS).contains(&(event.timestamp_ms - latch.at_ms)));
        let scroller = match &event.detail {
            WhiskerValue::Map(fields) => match fields.get("scroller") {
                Some(WhiskerValue::Int(id)) => u64::try_from(*id).ok().and_then(NodeId::new),
                _ => None,
            },
            _ => None,
        };
        let (target, boundary) = match latched.map(|latch| latch.to) {
            Some(Latched::Native) => {
                self.wheel_latch = Some(WheelLatch {
                    to: Latched::Native,
                    at_ms: event.timestamp_ms,
                });
                return Ok(None);
            }
            Some(Latched::Node(node)) if self.surface.node(node).is_some() => (node, None),
            _ => {
                let Some(target) = self
                    .surface
                    .hit_test(root, pointer.position)
                    .map_err(RuntimeBindingError::from)
                    .map_err(RuntimeInputError::Binding)?
                else {
                    self.wheel_latch = None;
                    return Ok(None);
                };
                (
                    target,
                    scroller.and_then(|node| self.node_elements.get(&node).copied()),
                )
            }
        };
        let element = self
            .node_elements
            .get(&target)
            .copied()
            .ok_or(RuntimeInputError::UnknownTarget { node: target })?;
        let (planned, caught) =
            self.plan_element_event_within(root, target, element, "wheel", boundary)?;
        let to = match latched.map(|latch| latch.to) {
            Some(to) => to,
            None if !caught && boundary.is_some() => Latched::Native,
            None => Latched::Node(target),
        };
        self.wheel_latch = Some(WheelLatch {
            to,
            at_ms: event.timestamp_ms,
        });
        let firings = self.firings(planned, Some(pointer.position));
        let body = input_body(event, &[], self.element_target_value(element));
        Ok(Some((target, firings, body, caught)))
    }

    fn element(&self, element: Element) -> Result<&BoundElement, RuntimeBindingError> {
        self.elements
            .get(&element)
            .ok_or(RuntimeBindingError::UnknownElement { element })
    }

    fn element_mut(&mut self, element: Element) -> Result<&mut BoundElement, RuntimeBindingError> {
        self.elements
            .get_mut(&element)
            .ok_or(RuntimeBindingError::UnknownElement { element })
    }

    fn apply_subtree(&mut self, element: Element) -> Result<(), RuntimeBindingError> {
        let element = self.paragraph_root(element);
        if self.mutation_batch.is_some() {
            self.element(element)?;
            self.mark_subtree_dirty(element);
            return Ok(());
        }
        self.apply_subtrees_now(&[element])
    }

    fn apply_subtrees_now(&mut self, elements: &[Element]) -> Result<(), RuntimeBindingError> {
        let roots = self.minimal_dirty_roots(elements.to_vec());
        if roots.is_empty() {
            return Ok(());
        }
        // Keep paths to explicitly changed descendants even when an ancestor
        // is also dirty but its inherited style is unchanged.
        let mut dirty_paths = FxHashSet::default();
        for element in elements {
            let mut current = Some(*element);
            while let Some(element) = current {
                if !dirty_paths.insert(element) {
                    break;
                }
                current = self.elements.get(&element).and_then(|entry| entry.parent);
            }
        }
        if let Some(updates) = self.leaf_style_updates(&roots, &dirty_paths)? {
            for (element, node, resolved) in updates {
                self.surface
                    .update_computed_style(node, resolved.computed())?;
                self.element_mut(element)?.resolved = Some(resolved);
            }
            return Ok(());
        }
        #[cfg(test)]
        {
            self.subtree_commit_count += 1;
        }
        // Everything that can fail runs before the first retained mutation, so a
        // rejected style leaves no part of the batch applied.
        let mut plan = SubtreePlan {
            nodes: Vec::new(),
            resolved: Vec::new(),
            background_resources: Cow::Borrowed(&self.background_resources),
            externally_used: None,
            resource_commands: Vec::new(),
        };
        for element in &roots {
            let parent_style = self
                .element(*element)?
                .parent
                .and_then(|parent| self.elements.get(&parent))
                .and_then(|parent| parent.resolved.as_ref())
                .map(|resolved| resolved.inherited_for_children().clone());
            self.prepare_subtree(*element, parent_style.as_ref(), &mut plan, &dirty_paths)?;
        }
        let SubtreePlan {
            nodes,
            resolved,
            background_resources,
            resource_commands,
            ..
        } = plan;
        if let Cow::Owned(background_resources) = background_resources {
            self.background_resources = background_resources;
        }
        for update in nodes {
            Self::apply_node_update(&mut self.surface, update)?;
        }
        // The styles are committed by now, so an animation that cannot be drawn
        // must not undo them; `step_motion` reports it on the next frame.
        let _ = Self::reapply_active_transitions(&self.elements, &mut self.surface);
        for (element, resolved) in resolved {
            self.element_mut(element)?.resolved = Some(resolved);
        }
        self.enqueue_automatic_commands(resource_commands);
        Ok(())
    }

    /// Resolves `roots` whose new style only changes their own retained
    /// node's paint, or returns `None` when any root needs a subtree plan.
    ///
    /// The checks rule out every error `SurfaceEngine::update_computed_style`
    /// can return, so the caller applies the batch in place without losing
    /// all-or-nothing semantics.
    fn leaf_style_updates(
        &self,
        roots: &[Element],
        dirty_paths: &FxHashSet<Element>,
    ) -> Result<Option<Vec<LeafStyleUpdate>>, RuntimeBindingError> {
        if self.surface.scene().has_prepared_frame() {
            return Ok(None);
        }
        let mut updates = Vec::with_capacity(roots.len());
        for &element in roots {
            let entry = self.element(element)?;
            let (Some(node), Some(previous)) = (entry.node, entry.resolved.as_ref()) else {
                return Ok(None);
            };
            let Some(retained) = self.surface.node(node) else {
                return Ok(None);
            };
            if entry.kind.is_raw_text()
                || entry.kind.is_rich_text()
                || entry.kind.receives_text_style()
                // The first values must go out even when no style changes.
                || !entry.view_styles.is_empty()
                || entry.text.is_some()
                || has_active_transition(entry)
                || !entry.animations.is_empty()
                || entry.layout_transitions.is_some()
                || entry.children.iter().any(|child| dirty_paths.contains(child))
                // Radial layers are canonicalized against the box paint.
                || retained
                    .background_layers()
                    .iter()
                    .any(|layer| matches!(layer.image, PaintImage::RadialGradient { .. }))
            {
                return Ok(None);
            }
            let parent_style = entry
                .parent
                .and_then(|parent| self.elements.get(&parent))
                .and_then(|parent| parent.resolved.as_ref())
                .map(ResolvedNodeStyle::inherited_for_children);
            let resolved =
                self.resolve_node_style(element, &entry.specified, parent_style, self.environment)?;
            let (before, after) = (previous.computed(), resolved.computed());
            if previous.inherited_for_children() != resolved.inherited_for_children()
                || before.paint().background_images != after.paint().background_images
                || before.paint().background_layers != after.paint().background_layers
                || self.surface.layout_tree().style(node) != Some(after.layout())
            {
                return Ok(None);
            }
            if let Some(geometry) = self
                .surface
                .last_layout()
                .and_then(|layout| layout.get(node))
                && lower_transform(
                    &lower_paint(after.paint(), after.layout()).transform,
                    geometry.border_box.width,
                    geometry.border_box.height,
                )
                .is_none()
            {
                return Ok(None);
            }
            updates.push((element, node, resolved));
        }
        Ok(Some(updates))
    }

    fn prepare_subtree(
        &self,
        element: Element,
        parent_style: Option<&InheritedStyle>,
        plan: &mut SubtreePlan<'_>,
        dirty_paths: &FxHashSet<Element>,
    ) -> Result<(), RuntimeBindingError> {
        let entry = self.element(element)?;
        if entry.kind.is_raw_text() {
            return Ok(());
        }
        let resolved =
            self.resolve_node_style(element, &entry.specified, parent_style, self.environment)?;
        if let Some(node) = entry.node {
            let computed = resolved.computed();
            let style = self.surface.prepare_computed_style(node, computed)?;
            let text_style = entry
                .kind
                .receives_text_style()
                .then(|| {
                    let style = lower_text_style(computed);
                    style
                        .validate()
                        .map_err(|error| SurfaceError::Scene(SceneError::InvalidText { error }))
                        .map(|()| style)
                })
                .transpose()?;
            let images = &computed.paint().background_images;
            let background = if images.is_empty() && !plan.background_resources.tracks(node) {
                None
            } else {
                let background = plan.background_resources.to_mut().reconcile_node(
                    node,
                    images,
                    &computed.paint().background_layers,
                    plan.externally_used
                        .get_or_insert_with(|| self.externally_used_resource_ids()),
                )?;
                plan.resource_commands.extend(background.commands);
                Some(self.surface.prepare_background_layers(
                    node,
                    background.layers,
                    Some(&style),
                )?)
            };
            let text = match &entry.text {
                Some(text) => {
                    let paragraph =
                        self.compile_paragraph(element, text, &resolved, self.environment)?;
                    plan.resolved.extend(paragraph.resolved);
                    Some(TextUpdate {
                        selectable: entry.text_selectable,
                        event_mask: self.paragraph_event_mask(element),
                        content: self.surface.prepare_rich_text(
                            node,
                            &paragraph.input,
                            computed,
                            &paragraph.runs,
                            paragraph.attachments,
                        )?,
                    })
                }
                None => None,
            };
            plan.nodes.push(NodeUpdate {
                node,
                style,
                text_style,
                view_styles: entry.view_style_values(computed),
                background,
                text,
            });
        }
        let inherited_changed = entry.resolved.as_ref().is_none_or(|previous| {
            previous.inherited_for_children() != resolved.inherited_for_children()
        });
        plan.resolved.push((element, resolved.clone()));
        for child in &entry.children {
            if (entry.kind.is_rich_text() || inherited_changed || dirty_paths.contains(child))
                && !self.element(*child)?.kind.is_raw_text()
            {
                self.prepare_subtree(
                    *child,
                    Some(resolved.inherited_for_children()),
                    plan,
                    dirty_paths,
                )?;
            }
        }
        Ok(())
    }

    fn apply_node_update(
        surface: &mut SurfaceEngine,
        update: NodeUpdate,
    ) -> Result<(), RuntimeBindingError> {
        let node = update.node;
        surface.apply_computed_style(update.style);
        if let Some(style) = update.text_style {
            surface.set_text_style_snapshot(node, style)?;
        }
        for (property, value) in update.view_styles {
            surface.set_property(node, property, value)?;
        }
        if let Some(background) = update.background {
            surface.apply_background_layers(background);
        }
        if let Some(text) = update.text {
            if let Some(selectable) = text.selectable {
                surface.set_property(
                    node,
                    whisker_protocol::PropertyId::new(1).unwrap(),
                    WhiskerValue::Bool(selectable),
                )?;
            }
            surface.set_event_mask(node, text.event_mask)?;
            surface.apply_rich_text(text.content);
        }
        Ok(())
    }

    fn surface_subtree(&self, root: NodeId) -> Vec<NodeId> {
        let mut nodes = Vec::new();
        let mut pending = vec![root];
        while let Some(node) = pending.pop() {
            let Some(entry) = self.surface.node(node) else {
                continue;
            };
            nodes.push(node);
            pending.extend(entry.children().iter().copied());
        }
        nodes
    }

    fn element_subtree(&self, root: Element) -> Result<Vec<Element>, RuntimeBindingError> {
        let mut elements = Vec::new();
        let mut pending = vec![root];
        while let Some(element) = pending.pop() {
            let entry = self.element(element)?;
            if entry.kind.is_raw_text() {
                continue;
            }
            elements.push(element);
            pending.extend(entry.children.iter().rev().copied());
        }
        Ok(elements)
    }

    fn resolve_node_style(
        &self,
        element: Element,
        specified: &SpecifiedStyle,
        parent: Option<&InheritedStyle>,
        environment: StyleEnvironment,
    ) -> Result<ResolvedNodeStyle, RuntimeBindingError> {
        let entry = self.element(element)?;
        // `resolve_style` reads a missing parent as the initial inherited style, so both share one cache entry.
        let parent = match parent {
            Some(parent) if self.is_initial_inherited(parent, environment)? => None,
            parent => parent,
        };
        if let Some(cached) = entry.resolution.borrow().as_ref()
            && cached.specified == *specified
            && cached.parent.as_ref() == parent
            && cached.environment == environment
        {
            return Ok(cached.resolved.clone());
        }
        #[cfg(test)]
        self.style_resolution_count
            .set(self.style_resolution_count.get() + 1);
        let resolved = resolve_style(
            &entry.base_specified.clone().merge(specified.clone()),
            parent,
            environment,
        )?;
        *entry.resolution.borrow_mut() = Some(CachedStyleResolution {
            specified: specified.clone(),
            parent: parent.cloned(),
            environment,
            resolved: resolved.clone(),
        });
        Ok(resolved)
    }

    fn is_initial_inherited(
        &self,
        inherited: &InheritedStyle,
        environment: StyleEnvironment,
    ) -> Result<bool, RuntimeBindingError> {
        let mut initial = self.initial_inherited.borrow_mut();
        if !matches!(&*initial, Some((cached, _)) if *cached == environment) {
            let resolved = resolve_style(&SpecifiedStyle::new(), None, environment)?;
            *initial = Some((environment, resolved.inherited_for_children().clone()));
        }
        Ok(initial
            .as_ref()
            .is_some_and(|(_, initial)| initial == inherited))
    }

    fn style_changes_inheritance(
        &self,
        root: Element,
        style: &SpecifiedStyle,
    ) -> Result<bool, RuntimeBindingError> {
        let entry = self.element(root)?;
        let parent_style = entry
            .parent
            .and_then(|parent| self.elements.get(&parent))
            .and_then(|parent| parent.resolved.as_ref())
            .map(ResolvedNodeStyle::inherited_for_children);
        let next = self.resolve_node_style(root, style, parent_style, self.environment);
        let inherited_unchanged =
            next.as_ref()
                .ok()
                .zip(entry.resolved.as_ref())
                .is_some_and(|(next, previous)| {
                    next.inherited_for_children() == previous.inherited_for_children()
                });
        Ok(!inherited_unchanged)
    }

    fn motion_snapshots(
        &self,
        root: Element,
        include_descendants: bool,
    ) -> Result<Vec<MotionSnapshot>, RuntimeBindingError> {
        let elements = if include_descendants {
            self.element_subtree(root)?
        } else {
            vec![root]
        };
        elements
            .into_iter()
            .map(|element| {
                #[cfg(test)]
                self.motion_snapshot_count
                    .set(self.motion_snapshot_count.get() + 1);
                let entry = self.element(element)?;
                let resolved = entry
                    .resolved
                    .as_ref()
                    .ok_or(RuntimeBindingError::UnknownElement { element })?;
                let computed = resolved.computed();
                if !entry.style_initialized {
                    // Nothing transitions from an element that was never styled, so only `resolved` is read.
                    return Ok(MotionSnapshot {
                        element,
                        resolved: resolved.clone(),
                        initialized: false,
                        layout_targets: FxHashMap::default(),
                        layout_current: FxHashMap::default(),
                        opacity_target: 0.0,
                        opacity_current: 0.0,
                        box_paint: BoxPaint::default(),
                        current_colors: FxHashMap::default(),
                        transform_target: computed.paint().transform.clone(),
                        transform_current: computed.paint().transform.clone(),
                        text_color_target: None,
                        text_color_current: None,
                    });
                }
                let opacity_target = computed.paint().opacity.get();
                let opacity_current = entry
                    .opacity_transition
                    .as_deref()
                    .map_or(opacity_target, |transition| transition.current);
                let box_paint = lower_paint(computed.paint(), computed.layout()).box_paint;
                let current_colors = entry
                    .color_transitions
                    .as_deref()
                    .into_iter()
                    .flat_map(|transitions| transitions.0.iter())
                    .map(|(property, transition)| (*property, transition.current))
                    .collect();
                let transform_target = computed.paint().transform.clone();
                let transform_current = entry.transform_transition.as_deref().map_or_else(
                    || transform_target.clone(),
                    |transition| {
                        entry
                            .node
                            .and_then(|node| self.surface.node(node))
                            .and_then(|node| node.layout())
                            .and_then(|layout| {
                                interpolate_transform_style(
                                    &transition.from,
                                    &transition.to,
                                    transition.current_progress,
                                    layout.border_box.width,
                                    layout.border_box.height,
                                )
                            })
                            .unwrap_or_else(|| transition.current.clone())
                    },
                );
                let layout_targets = layout_animation_values(resolved);
                let layout_current = entry
                    .layout_transitions
                    .as_deref()
                    .into_iter()
                    .flat_map(|transitions| transitions.0.iter())
                    .map(|(property, transition)| (*property, transition.current.clone()))
                    .collect();
                let text_color_target =
                    RgbaColor::from_paint(&lower_color(computed.inherited_text().color()));
                let text_color_current = text_color_target.map(|target| {
                    entry
                        .text_color_transition
                        .as_deref()
                        .map_or(target, |transition| transition.current)
                });
                Ok(MotionSnapshot {
                    element,
                    resolved: resolved.clone(),
                    initialized: entry.style_initialized,
                    layout_targets,
                    layout_current,
                    opacity_target,
                    opacity_current,
                    box_paint,
                    current_colors,
                    transform_target,
                    transform_current,
                    text_color_target,
                    text_color_current,
                })
            })
            .collect()
    }

    fn refresh_text(&mut self, text_element: Element) -> Result<(), RuntimeBindingError> {
        self.apply_subtree(text_element)
    }

    fn insert(
        &mut self,
        parent: Element,
        child: Element,
        before: Option<Element>,
    ) -> Result<(), RuntimeBindingError> {
        if self.element(child)?.parent == Some(parent) {
            return self.move_before(parent, child, before);
        }
        let parent_entry = self.element(parent)?;
        let child_entry = self.element(child)?;
        if child_entry.inline_truncation && !parent_entry.kind.is_rich_text() {
            return Err(RuntimeBindingError::InvalidParagraph {
                element: child,
                message: "InlineTruncation requires an outer Text parent",
            });
        }
        if (parent_entry.node.is_none() && !parent_entry.kind.is_rich_text())
            || child_entry.parent.is_some()
        {
            return Err(RuntimeBindingError::InvalidRawTextParent {
                element: child,
                parent,
            });
        }
        if child_entry.kind.is_raw_text() && !parent_entry.kind.accepts_plain_text() {
            return Err(RuntimeBindingError::InvalidRawTextParent {
                element: child,
                parent,
            });
        }
        if !child_entry.kind.is_raw_text() && !parent_entry.kind.accepts_elements() {
            return Err(RuntimeBindingError::ChildrenNotAllowed { parent, child });
        }
        let paragraph_parent = parent_entry.kind.is_rich_text();
        let position = match before {
            Some(reference) => self
                .element(parent)?
                .children
                .iter()
                .position(|candidate| *candidate == reference)
                .ok_or(RuntimeBindingError::UnknownElement { element: reference })?,
            None => self.element(parent)?.children.len(),
        };
        let scene_index = self.element(parent)?.children[..position]
            .iter()
            .filter(|candidate| {
                self.elements
                    .get(candidate)
                    .is_some_and(|entry| entry.node.is_some())
            })
            .count() as u32;
        self.element_mut(parent)?.children.insert(position, child);
        self.element_mut(child)?.parent = Some(parent);
        if paragraph_parent {
            self.dematerialize_inline_text(child)?;
            self.sync_paragraph_children(parent)?;
            return self.refresh_text(parent);
        }
        self.materialize_text(child)?;
        if let Some(child_node) = self.element(child)?.node {
            let parent_node = self
                .element(parent)?
                .node
                .expect("validated scene parent has a node");
            self.surface
                .insert_child(parent_node, child_node, scene_index)?;
            self.apply_subtree(child)?;
        } else {
            self.refresh_text(parent)?;
        }
        Ok(())
    }

    fn move_before(
        &mut self,
        parent: Element,
        child: Element,
        before: Option<Element>,
    ) -> Result<(), RuntimeBindingError> {
        let entry = self.element(parent)?;
        let old = entry
            .children
            .iter()
            .position(|value| *value == child)
            .ok_or(RuntimeBindingError::UnknownElement { element: child })?;
        let target = match before {
            Some(reference) => entry
                .children
                .iter()
                .position(|value| *value == reference)
                .ok_or(RuntimeBindingError::UnknownElement { element: reference })?,
            None => entry.children.len(),
        };
        let target = target - usize::from(old < target);
        if old == target {
            return Ok(());
        }
        let children = &mut self.element_mut(parent)?.children;
        children.remove(old);
        children.insert(target, child);
        if self.element(parent)?.kind.is_rich_text() {
            self.sync_paragraph_children(parent)?;
            return self.refresh_text(parent);
        }
        if let Some(child_node) = self.element(child)?.node {
            let entry = self.element(parent)?;
            let scene_index = entry.children[..target]
                .iter()
                .filter(|child| {
                    self.elements
                        .get(child)
                        .is_some_and(|entry| entry.node.is_some())
                })
                .count() as u32;
            self.surface
                .move_child(entry.node.expect("scene parent"), child_node, scene_index)?;
        } else {
            self.refresh_text(parent)?;
        }
        Ok(())
    }

    fn detach(&mut self, parent: Element, child: Element) -> Result<(), RuntimeBindingError> {
        let position = self
            .element(parent)?
            .children
            .iter()
            .position(|candidate| *candidate == child)
            .ok_or(RuntimeBindingError::UnknownElement { element: child })?;
        self.element_mut(parent)?.children.remove(position);
        self.element_mut(child)?.parent = None;
        if self.element(parent)?.kind.is_rich_text() {
            self.sync_paragraph_children(parent)?;
            self.refresh_text(parent)?;
            return Ok(());
        }
        if let Some(child_node) = self.element(child)?.node {
            let parent_node = self
                .element(parent)?
                .node
                .expect("validated scene parent has a node");
            self.surface.remove_child(parent_node, child_node)?;
            self.apply_subtree(child)?;
        } else {
            self.refresh_text(parent)?;
        }
        Ok(())
    }

    fn set_attribute(
        &mut self,
        element: Element,
        name: &str,
        value: &str,
    ) -> Result<(), RuntimeBindingError> {
        let kind = self.element(element)?.kind.clone();
        if kind.is_raw_text() && name == "text" {
            self.element_mut(element)?.raw_text = value.to_owned();
            if let Some(parent) = self.element(element)?.parent {
                self.refresh_text(parent)?;
            }
            return Ok(());
        }
        if kind.accepts_plain_text() && name == "text-maxline" {
            let max_lines = value.parse::<i32>().ok().and_then(|value| {
                if value > 0 {
                    u32::try_from(value).ok()
                } else {
                    None
                }
            });
            self.element_mut(element)?
                .text
                .as_mut()
                .expect("Text elements always retain plain-text input")
                .max_lines = max_lines;
            self.apply_subtree(element)?;
            return Ok(());
        }
        self.set_property_value(element, name, WhiskerValue::String(value.to_owned()))
    }

    fn set_property_value(
        &mut self,
        element: Element,
        name: &str,
        value: WhiskerValue,
    ) -> Result<(), RuntimeBindingError> {
        let (node, property, expected) = {
            let entry = self.element(element)?;
            let registration = entry.kind.registration().ok_or_else(|| {
                RuntimeBindingError::UnsupportedAttribute {
                    element,
                    name: name.to_owned(),
                }
            })?;
            let property = registration.property_named(name).ok_or_else(|| {
                RuntimeBindingError::UnsupportedAttribute {
                    element,
                    name: name.to_owned(),
                }
            })?;
            (
                entry
                    .node
                    .ok_or_else(|| RuntimeBindingError::UnsupportedAttribute {
                        element,
                        name: name.to_owned(),
                    })?,
                property.property,
                property.value,
            )
        };
        if !expected.accepts(&value) {
            return Err(RuntimeBindingError::InvalidElementValue {
                element,
                name: name.to_owned(),
                expected,
            });
        }
        self.surface.set_property(node, property, value)?;
        Ok(())
    }

    fn invoke_command(
        &mut self,
        element: Element,
        name: &str,
        params: &WhiskerValue,
    ) -> Result<(), RuntimeBindingError> {
        let (node, command, expected) = {
            let entry = self.element(element)?;
            let registration = entry.kind.registration().ok_or_else(|| {
                RuntimeBindingError::UnsupportedElementCommand {
                    element,
                    name: name.to_owned(),
                }
            })?;
            let command = registration.command_named(name).ok_or_else(|| {
                RuntimeBindingError::UnsupportedElementCommand {
                    element,
                    name: name.to_owned(),
                }
            })?;
            (
                entry
                    .node
                    .ok_or_else(|| RuntimeBindingError::UnsupportedElementCommand {
                        element,
                        name: name.to_owned(),
                    })?,
                command.command,
                command.arguments,
            )
        };
        let arguments = command_arguments(params, expected).ok_or_else(|| {
            RuntimeBindingError::InvalidElementValue {
                element,
                name: name.to_owned(),
                expected,
            }
        })?;
        self.surface.invoke_command(node, command, arguments)?;
        Ok(())
    }
}

const EVENT_POINTER: u64 = 1 << 0;
const EVENT_ACTIVATION: u64 = 1 << 1;
const EVENT_NAMED: u64 = 1 << 2;

#[cfg(test)]
mod motion_tests;

#[cfg(test)]
mod input_tests {
    use super::*;
    use crate::element::ElementTag;
    use crate::view::create_element;
    use whisker_protocol::{InputEventKind, InputPoint, SurfaceId, WhiskerValue};

    #[test]
    fn stale_scroll_updates_do_not_discard_current_updates_or_input() {
        crate::reactive::__reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(91).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let runtime =
            crate::RuntimeInstance::new(surface.clone(), crate::RuntimeWakeHandle::new(|| {}));
        runtime.mount(|| create_element(ElementTag::View)).unwrap();
        let root = surface.root().unwrap();
        let stale = NodeId::new(u64::MAX).unwrap();

        let dispatch = runtime
            .dispatch_input_with_presentation(
                &InputEvent {
                    presentation_revision: None,
                    surface: surface.surface(),
                    timestamp_ms: 1.0,
                    kind: InputEventKind::Click,
                    pointer: None,
                    target: Some(root),
                    detail: WhiskerValue::Null,
                },
                &[
                    HostPresentationUpdate::ScrollOffset {
                        node: stale,
                        offset: InputPoint { x: 1.0, y: 2.0 },
                    },
                    HostPresentationUpdate::ScrollOffset {
                        node: root,
                        offset: InputPoint { x: 3.0, y: 4.0 },
                    },
                ],
            )
            .unwrap();

        assert!(!dispatch.queued);
        assert_eq!(
            surface
                .state
                .borrow()
                .surface
                .node(root)
                .unwrap()
                .host_scroll_offset(),
            [3.0, 4.0]
        );
    }
}

#[cfg(test)]
mod layout_observer_tests {
    use std::cell::{Cell, RefCell};
    use std::convert::Infallible;
    use std::rc::Rc;

    use super::*;
    use crate::element::ElementTag;
    use crate::view::{
        append_child, create_element, observe_layout, observe_layout_batch_end,
        set_specified_style, with_installed_renderer,
    };
    use whisker_engine::whisker_layout::LayoutParticipation;
    use whisker_engine::whisker_protocol::{MeasurementRequest, MeasurementResponse};
    use whisker_engine::whisker_style::{
        DisplayValue, LengthPercentageValue, LengthUnit, LengthValue, PositionValue, SizeValue,
        StyleNumber, StyleProperty, StyleValue,
    };

    struct NoMeasurements;

    impl MeasurementProvider for NoMeasurements {
        type Error = Infallible;

        fn measure_batch(
            &mut self,
            _surface: SurfaceId,
            requests: &[MeasurementRequest],
            _responses: &mut Vec<MeasurementResponse>,
        ) -> Result<(), Self::Error> {
            assert!(requests.is_empty());
            Ok(())
        }
    }

    fn absolute_box(width: f32, height: f32) -> SpecifiedStyle {
        let px = |value| {
            StyleValue::Size(SizeValue::LengthPercentage(LengthPercentageValue::Length(
                LengthValue::Dimension {
                    value: StyleNumber::new(value),
                    unit: LengthUnit::Px,
                },
            )))
        };
        SpecifiedStyle::new()
            .push(
                StyleProperty::Position,
                StyleValue::Position(PositionValue::Absolute),
            )
            .push(StyleProperty::Width, px(width))
            .push(StyleProperty::Height, px(height))
    }

    #[test]
    fn layout_batch_skips_observer_after_its_element_is_disposed() {
        let context = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        context.enter(|| {
            let surface = SurfaceRuntime::new(
                SurfaceId::new(94).unwrap(),
                StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
            );
            with_installed_renderer(surface.renderer(), || {
                let owner = crate::reactive::Owner::new(None);
                let hits = Rc::new(Cell::new(0));
                let captured_hits = hits.clone();
                let root = owner.with(|| {
                    let root = create_element(ElementTag::View);
                    set_specified_style(root, &absolute_box(100.0, 100.0));
                    let value = crate::reactive::RwSignal::new(1);
                    observe_layout(root, Box::new(move |_| owner.dispose()));
                    observe_layout(root, Box::new(move |_| captured_hits.set(value.get())));
                    root
                });
                crate::view::set_root(root);
                let _ = surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut NoMeasurements,
                    LayoutOptions::default(),
                );
                assert_eq!(hits.get(), 0);
            });
        });
    }

    #[test]
    fn layout_notifications_commit_row_and_spacer_updates_together() {
        crate::reactive::__reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(94).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let runtime =
            crate::RuntimeInstance::new(surface.clone(), crate::RuntimeWakeHandle::new(|| {}));
        let rows = Rc::new(RefCell::new(Vec::new()));
        runtime
            .mount({
                let rows = Rc::clone(&rows);
                move || {
                    let root = create_element(ElementTag::View);
                    let spacer = create_element(ElementTag::View);
                    append_child(root, spacer);
                    let resized = Rc::new(Cell::new(false));
                    observe_layout(
                        root,
                        Box::new(move |_| {
                            set_specified_style(spacer, &absolute_box(320.0, 48_000.0));
                        }),
                    );
                    observe_layout_batch_end(
                        root,
                        Box::new(move || {
                            if resized.replace(true) {
                                return;
                            }
                            for _ in 0..24 {
                                let row = create_element(ElementTag::View);
                                set_specified_style(row, &absolute_box(320.0, 60.0));
                                append_child(root, row);
                                rows.borrow_mut().push(row);
                            }
                            set_specified_style(spacer, &absolute_box(320.0, 46_560.0));
                        }),
                    );
                    root
                }
            })
            .unwrap();

        surface.reset_subtree_commit_count();
        runtime
            .run(|| {
                surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut NoMeasurements,
                    LayoutOptions::default(),
                )
            })
            .unwrap();
        assert_eq!(rows.borrow().len(), 24);
        assert_eq!(surface.subtree_commit_count(), 1);
        runtime
            .run(|| {
                surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut NoMeasurements,
                    LayoutOptions::default(),
                )
            })
            .unwrap();
        let state = surface.state.borrow();
        for row in rows.borrow().iter() {
            let node = state.element(*row).unwrap().node.unwrap();
            assert_eq!(
                state
                    .surface
                    .last_layout()
                    .unwrap()
                    .get(node)
                    .unwrap()
                    .border_box
                    .height,
                60.0
            );
        }
    }

    #[test]
    fn failed_layout_notification_commit_restores_styles_and_closes_batch() {
        crate::reactive::__reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(96).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let runtime =
            crate::RuntimeInstance::new(surface.clone(), crate::RuntimeWakeHandle::new(|| {}));
        let handle = Rc::new(Cell::new(None));
        runtime
            .mount({
                let handle = Rc::clone(&handle);
                move || {
                    let root = create_element(ElementTag::View);
                    set_specified_style(root, &absolute_box(20.0, 20.0));
                    handle.set(Some(root));
                    let first = Cell::new(true);
                    observe_layout(
                        root,
                        Box::new(move |_| {
                            if first.replace(false) {
                                set_specified_style(
                                    root,
                                    &absolute_box(30.0, 30.0).push(
                                        StyleProperty::Opacity,
                                        StyleValue::Number(StyleNumber::new(f32::NAN)),
                                    ),
                                );
                            }
                        }),
                    );
                    root
                }
            })
            .unwrap();
        let result = runtime.run(|| {
            surface.drive_layout(
                LayoutSize::new(320.0, 480.0),
                1,
                &mut NoMeasurements,
                LayoutOptions::default(),
            )
        });
        assert!(matches!(result, Err(RuntimeLayoutError::Binding(_))));
        {
            let state = surface.state.borrow();
            assert!(state.mutation_batch.is_none());
            assert_eq!(
                state.element(handle.get().unwrap()).unwrap().specified,
                absolute_box(20.0, 20.0)
            );
        }
        with_installed_renderer(surface.renderer(), || {
            assert!(set_specified_style(
                handle.get().unwrap(),
                &absolute_box(40.0, 40.0)
            ));
        });
        runtime
            .run(|| {
                surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut NoMeasurements,
                    LayoutOptions::default(),
                )
            })
            .unwrap();
    }

    #[test]
    fn moving_phantom_children_preserves_retained_nodes_and_style_context() {
        use crate::view::{children_of, create_phantom_element, insert_child_at};
        let surface = SurfaceRuntime::new(
            SurfaceId::new(93).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        with_installed_renderer(surface.renderer(), || {
            let root = create_element(ElementTag::View);
            let slot = create_phantom_element();
            let a = create_element(ElementTag::View);
            let b = create_element(ElementTag::View);
            let c = create_element(ElementTag::View);
            append_child(slot, a);
            append_child(slot, b);
            append_child(root, slot);
            append_child(root, c);
            surface.state.borrow().style_resolution_count.set(0);
            for (index, expected) in [(1, vec![c, a, b]), (0, vec![a, b, c]), (1, vec![c, a, b])] {
                insert_child_at(root, slot, index);
                let state = surface.state.borrow();
                let node = state.element(root).unwrap().node.unwrap();
                let expected = expected
                    .iter()
                    .map(|el| state.element(*el).unwrap().node.unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(state.surface.node(node).unwrap().children(), expected);
                assert_eq!(state.style_resolution_count.get(), 0);
            }
            assert_eq!(children_of(root), vec![c, slot]);
            assert_eq!(children_of(slot), vec![a, b]);
        });
    }

    #[test]
    fn sub_pixel_changes_are_measured_at_the_scale_of_the_display() {
        let surface = SurfaceRuntime::new(
            SurfaceId::new(95).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 3.0, 14.0),
        );
        let root = with_installed_renderer(surface.renderer(), || {
            let root = create_element(ElementTag::View);
            set_specified_style(root, &absolute_box(40.0, 60.0));
            crate::view::set_root(root);
            root
        });
        let mut renderer = whisker_engine::RecordingRenderer::new(surface.surface());
        let mut is_held_back = |from: f32, to: f32| {
            let translate = |x: f32| {
                let mut transform = whisker_protocol::Transform::IDENTITY;
                transform.0[12] = x;
                transform
            };
            let node = {
                let mut state = surface.state.borrow_mut();
                let node = state.element(root).unwrap().node.unwrap();
                state.surface.set_transform(node, translate(from)).unwrap();
                node
            };
            surface
                .render_frame(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    1,
                    &mut NoMeasurements,
                    &mut renderer,
                    LayoutOptions::default(),
                )
                .unwrap();
            let mut state = surface.state.borrow_mut();
            state.surface.set_transform(node, translate(to)).unwrap();
            state.surface.has_deferred_presentation()
        };
        // The first layout replaces the transform, so nothing is compared yet.
        is_held_back(0.0, 5.0);
        // 0.1 logical pixels is 0.3 physical pixels at 3x and 0.1 at 1x.
        assert!(!is_held_back(10.0, 10.1));
        surface
            .update_environment(StyleEnvironment::new(320.0, 480.0, 1.0, 14.0))
            .unwrap();
        assert!(is_held_back(20.0, 20.1));
    }

    #[test]
    fn cached_style_tracks_final_parent_and_environment_after_batched_changes() {
        let surface = SurfaceRuntime::new(
            SurfaceId::new(94).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let (parent, child) = with_installed_renderer(surface.renderer(), || {
            let parent = create_element(ElementTag::View);
            let child = create_element(ElementTag::View);
            append_child(parent, child);
            (parent, child)
        });
        let color = |name: &str| {
            SpecifiedStyle::new().push(
                StyleProperty::Color,
                StyleValue::Color(whisker_style::ColorValue::Named(name.into())),
            )
        };
        surface.begin_mutation_batch();
        with_installed_renderer(surface.renderer(), || {
            // Cache the child with the old inherited context first.
            set_specified_style(child, &absolute_box(40.0, 60.0));
            set_specified_style(parent, &color("red"));
        });
        surface.finish_mutation_batch().unwrap();
        let verify = || {
            let state = surface.state.borrow();
            let parent = state.element(parent).unwrap().resolved.as_ref().unwrap();
            let child = state.element(child).unwrap();
            let expected = resolve_style(
                &child.effective_specified(),
                Some(parent.inherited_for_children()),
                state.environment,
            )
            .unwrap();
            assert_eq!(child.resolved.as_ref(), Some(&expected));
        };
        verify();
        surface
            .state
            .borrow_mut()
            .update_environment(StyleEnvironment::new(640.0, 960.0, 2.0, 20.0))
            .unwrap();
        verify();
        with_installed_renderer(surface.renderer(), || {
            set_specified_style(parent, &color("blue"));
        });
        verify();
    }

    #[test]
    fn a_missing_parent_resolves_like_the_initial_inherited_style() {
        let environment = StyleEnvironment::new(320.0, 480.0, 1.0, 14.0);
        let initial = resolve_style(&SpecifiedStyle::new(), None, environment)
            .unwrap()
            .inherited_for_children()
            .clone();
        let em = |value| {
            StyleValue::Size(SizeValue::LengthPercentage(LengthPercentageValue::Length(
                LengthValue::Dimension {
                    value: StyleNumber::new(value),
                    unit: LengthUnit::Em,
                },
            )))
        };
        for style in [
            SpecifiedStyle::new(),
            absolute_box(40.0, 60.0),
            SpecifiedStyle::new().push(StyleProperty::Width, em(2.0)),
            SpecifiedStyle::new().push(
                StyleProperty::Color,
                StyleValue::Color(whisker_style::ColorValue::Named("red".into())),
            ),
        ] {
            assert_eq!(
                resolve_style(&style, None, environment).unwrap(),
                resolve_style(&style, Some(&initial), environment).unwrap()
            );
        }
    }

    #[test]
    fn a_fresh_subtree_resolves_each_style_once() {
        let surface = SurfaceRuntime::new(
            SurfaceId::new(96).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let runtime =
            crate::RuntimeInstance::new(surface.clone(), crate::RuntimeWakeHandle::new(|| {}));
        let handles = Rc::new(RefCell::new(Vec::new()));
        runtime
            .mount({
                let handles = Rc::clone(&handles);
                move || {
                    let root = create_element(ElementTag::View);
                    for _ in 0..8 {
                        let plain = create_element(ElementTag::View);
                        let styled = create_element(ElementTag::View);
                        set_specified_style(styled, &absolute_box(40.0, 60.0));
                        append_child(plain, styled);
                        append_child(root, plain);
                        handles.borrow_mut().push(styled);
                    }
                    root
                }
            })
            .unwrap();
        let state = surface.state.borrow();
        assert_eq!(state.style_resolution_count.get(), 8);
        assert_eq!(state.motion_snapshot_count.get(), 8);
        for styled in handles.borrow().iter() {
            let entry = state.element(*styled).unwrap();
            assert!(entry.style_initialized);
            let expected =
                resolve_style(&entry.effective_specified(), None, state.environment).unwrap();
            assert_eq!(entry.resolved.as_ref(), Some(&expected));
        }
    }

    #[test]
    fn a_fresh_child_of_a_styled_text_context_resolves_against_it() {
        let surface = SurfaceRuntime::new(
            SurfaceId::new(97).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let runtime =
            crate::RuntimeInstance::new(surface.clone(), crate::RuntimeWakeHandle::new(|| {}));
        let handles = Rc::new(RefCell::new(Vec::new()));
        runtime
            .mount({
                let handles = Rc::clone(&handles);
                move || {
                    let root = create_element(ElementTag::View);
                    set_specified_style(
                        root,
                        &SpecifiedStyle::new().push(
                            StyleProperty::Color,
                            StyleValue::Color(whisker_style::ColorValue::Named("red".into())),
                        ),
                    );
                    let child = create_element(ElementTag::View);
                    set_specified_style(child, &absolute_box(40.0, 60.0));
                    append_child(root, child);
                    handles.borrow_mut().extend([root, child]);
                    root
                }
            })
            .unwrap();
        let state = surface.state.borrow();
        let root = state.element(handles.borrow()[0]).unwrap();
        let child = state.element(handles.borrow()[1]).unwrap();
        let expected = resolve_style(
            &child.effective_specified(),
            Some(root.resolved.as_ref().unwrap().inherited_for_children()),
            state.environment,
        )
        .unwrap();
        assert_eq!(child.resolved.as_ref(), Some(&expected));
        assert_ne!(
            Some(&expected),
            resolve_style(&child.effective_specified(), None, state.environment)
                .ok()
                .as_ref()
        );
    }

    #[test]
    fn unchanged_style_inputs_reuse_resolution_during_lowering() {
        let surface = SurfaceRuntime::new(
            SurfaceId::new(95).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let root = with_installed_renderer(surface.renderer(), || {
            let root = create_element(ElementTag::View);
            set_specified_style(root, &absolute_box(40.0, 60.0));
            root
        });
        surface.state.borrow().style_resolution_count.set(0);
        surface.state.borrow_mut().apply_subtree(root).unwrap();
        surface.state.borrow_mut().apply_subtree(root).unwrap();
        assert_eq!(surface.state.borrow().style_resolution_count.get(), 0);
    }

    #[test]
    fn non_inherited_styles_skip_clean_descendants_but_keep_nested_changes() {
        crate::reactive::__reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(95).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let runtime =
            crate::RuntimeInstance::new(surface.clone(), crate::RuntimeWakeHandle::new(|| {}));
        let handles = Rc::new(RefCell::new(Vec::new()));
        runtime
            .mount({
                let handles = Rc::clone(&handles);
                move || {
                    let root = create_element(ElementTag::View);
                    handles.borrow_mut().push(root);
                    for _ in 0..24 {
                        let child = create_element(ElementTag::View);
                        set_specified_style(child, &absolute_box(40.0, 60.0));
                        append_child(root, child);
                        handles.borrow_mut().push(child);
                    }
                    root
                }
            })
            .unwrap();
        let root = handles.borrow()[0];
        let child = handles.borrow()[1];
        let opacity = |value| {
            SpecifiedStyle::new().push(
                StyleProperty::Opacity,
                StyleValue::Number(StyleNumber::new(value)),
            )
        };
        surface.state.borrow().style_resolution_count.set(0);
        surface.state.borrow().motion_snapshot_count.set(0);
        with_installed_renderer(surface.renderer(), || {
            set_specified_style(root, &opacity(0.5));
        });
        assert_eq!(surface.state.borrow().style_resolution_count.get(), 1);
        assert_eq!(surface.state.borrow().motion_snapshot_count.get(), 1);

        surface.state.borrow().style_resolution_count.set(0);
        surface.begin_mutation_batch();
        with_installed_renderer(surface.renderer(), || {
            set_specified_style(root, &opacity(0.75));
            set_specified_style(child, &absolute_box(80.0, 60.0));
        });
        surface.finish_mutation_batch().unwrap();
        assert_eq!(surface.state.borrow().style_resolution_count.get(), 2);
        surface
            .drive_layout(
                LayoutSize::new(320.0, 480.0),
                1,
                &mut NoMeasurements,
                LayoutOptions::default(),
            )
            .unwrap();
        {
            let state = surface.state.borrow();
            let node = state.element(child).unwrap().node.unwrap();
            assert_eq!(
                state
                    .surface
                    .last_layout()
                    .unwrap()
                    .get(node)
                    .unwrap()
                    .border_box
                    .width,
                80.0
            );
        }

        surface.state.borrow().style_resolution_count.set(0);
        with_installed_renderer(surface.renderer(), || {
            set_specified_style(
                root,
                &opacity(0.75).push(
                    StyleProperty::Color,
                    StyleValue::Color(whisker_style::ColorValue::Named("red".into())),
                ),
            );
        });
        let state = surface.state.borrow();
        assert_eq!(state.style_resolution_count.get(), 25);
        let inherited = state
            .element(root)
            .unwrap()
            .resolved
            .as_ref()
            .unwrap()
            .inherited_for_children();
        for child in handles.borrow().iter().skip(1) {
            assert_eq!(
                state
                    .element(*child)
                    .unwrap()
                    .resolved
                    .as_ref()
                    .unwrap()
                    .inherited_for_children(),
                inherited
            );
        }
        drop(state);

        surface.begin_mutation_batch();
        with_installed_renderer(surface.renderer(), || {
            for (value, color) in [(0.9, "red"), (0.8, "blue")] {
                set_specified_style(
                    root,
                    &opacity(value).push(
                        StyleProperty::Color,
                        StyleValue::Color(whisker_style::ColorValue::Named(color.into())),
                    ),
                );
            }
        });
        {
            let state = surface.state.borrow();
            let changes = &state.mutation_batch.as_ref().unwrap().style_changes;
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0].1.snapshots.len(), 25);
            assert_eq!(changes[0].1.snapshots[0].opacity_target, 0.75);
        }
        surface.finish_mutation_batch().unwrap();
    }

    #[test]
    fn layout_observers_skip_unchanged_geometry_after_another_node_relayouts() {
        crate::reactive::__reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(92).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let runtime =
            crate::RuntimeInstance::new(surface.clone(), crate::RuntimeWakeHandle::new(|| {}));
        let observed = Rc::new(Cell::new(0));
        let completed_batches = Rc::new(Cell::new(0));
        let sibling = Rc::new(Cell::new(None));

        runtime
            .mount({
                let observed = Rc::clone(&observed);
                let completed_batches = Rc::clone(&completed_batches);
                let sibling = Rc::clone(&sibling);
                move || {
                    let root = create_element(ElementTag::View);
                    let child = create_element(ElementTag::View);
                    let other = create_element(ElementTag::View);
                    set_specified_style(child, &absolute_box(20.0, 20.0));
                    set_specified_style(other, &absolute_box(10.0, 10.0));
                    append_child(root, child);
                    append_child(root, other);
                    observe_layout(child, Box::new(move |_| observed.set(observed.get() + 1)));
                    observe_layout_batch_end(
                        root,
                        Box::new(move || completed_batches.set(completed_batches.get() + 1)),
                    );
                    sibling.set(Some(other));
                    root
                }
            })
            .unwrap();

        let mut provider = NoMeasurements;
        runtime
            .run(|| {
                surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut provider,
                    LayoutOptions::default(),
                )
            })
            .unwrap();
        assert_eq!(observed.get(), 1);
        assert_eq!(completed_batches.get(), 1);

        with_installed_renderer(surface.renderer(), || {
            set_specified_style(sibling.get().unwrap(), &absolute_box(30.0, 10.0));
        });
        runtime
            .run(|| {
                surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut provider,
                    LayoutOptions::default(),
                )
            })
            .unwrap();

        assert_eq!(
            observed.get(),
            1,
            "an unrelated layout pass must not re-notify unchanged geometry"
        );
        assert_eq!(
            completed_batches.get(),
            2,
            "batch-end observers run once after each completed layout notification batch"
        );
    }

    #[test]
    fn layout_observers_report_display_none_separately_from_zero_geometry() {
        crate::reactive::__reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(93).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        let runtime =
            crate::RuntimeInstance::new(surface.clone(), crate::RuntimeWakeHandle::new(|| {}));
        let observations = Rc::new(RefCell::new(Vec::new()));
        let root_handle = Rc::new(Cell::new(None));

        runtime
            .mount({
                let observations = Rc::clone(&observations);
                let root_handle = Rc::clone(&root_handle);
                move || {
                    let root = create_element(ElementTag::View);
                    let child = create_element(ElementTag::View);
                    set_specified_style(root, &absolute_box(100.0, 100.0));
                    set_specified_style(child, &absolute_box(0.0, 0.0));
                    append_child(root, child);
                    observe_layout(
                        child,
                        Box::new(move |observation| observations.borrow_mut().push(observation)),
                    );
                    root_handle.set(Some(root));
                    root
                }
            })
            .unwrap();

        let mut provider = NoMeasurements;
        runtime
            .run(|| {
                surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut provider,
                    LayoutOptions::default(),
                )
            })
            .unwrap();
        assert_eq!(observations.borrow().len(), 1);
        assert_eq!(
            observations.borrow()[0].participation,
            LayoutParticipation::Participating
        );
        assert_eq!(observations.borrow()[0].geometry.border_box.width, 0.0);
        assert_eq!(observations.borrow()[0].geometry.border_box.height, 0.0);

        with_installed_renderer(surface.renderer(), || {
            let hidden = absolute_box(100.0, 100.0).push(
                StyleProperty::Display,
                StyleValue::Display(DisplayValue::None),
            );
            set_specified_style(root_handle.get().unwrap(), &hidden);
        });
        runtime
            .run(|| {
                surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut provider,
                    LayoutOptions::default(),
                )
            })
            .unwrap();
        assert_eq!(observations.borrow().len(), 2);
        assert_eq!(
            observations.borrow()[1].participation,
            LayoutParticipation::SuppressedByDisplayNone
        );

        with_installed_renderer(surface.renderer(), || {
            set_specified_style(root_handle.get().unwrap(), &absolute_box(100.0, 100.0));
        });
        runtime
            .run(|| {
                surface.drive_layout(
                    LayoutSize::new(320.0, 480.0),
                    1,
                    &mut provider,
                    LayoutOptions::default(),
                )
            })
            .unwrap();
        assert_eq!(observations.borrow().len(), 3);
        assert_eq!(
            observations.borrow()[2].participation,
            LayoutParticipation::Participating
        );
    }
}

mod event;
mod paragraph;
mod paragraph_presentation;
mod paragraph_queries;
mod renderer;

use event::*;

mod motion;

use motion::*;
