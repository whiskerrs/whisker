//! Measures the Views whose contract has `#[measure]`.

use std::hash::{DefaultHasher, Hash, Hasher};

use whisker_protocol::{
    CustomMeasurePayload, MeasurementMetrics, MeasurementPayload, MeasurementRequest,
    MeasurementResponse, MeasurementSpec, PendingMeasurePolicy, PreparedContentId,
};

use super::*;
use crate::module_object::{Measurer, ViewMeasure};

pub(super) struct Binding {
    measure: ViewMeasure,
    /// `None` until the builder has set it, or when the function takes none.
    content: Option<WhiskerValue>,
    has_new_content: bool,
    /// The scale factor and the styles of the current request.
    measured: Option<(f32, Vec<WhiskerValue>)>,
}

impl BindingState {
    pub(super) fn bind_view_measure(&mut self, element: Element, measure: ViewMeasure) {
        self.view_measurements.insert(
            element,
            Binding {
                measure,
                content: None,
                has_new_content: false,
                measured: None,
            },
        );
    }

    pub(super) fn set_view_content(&mut self, element: Element, content: WhiskerValue) {
        if let Some(binding) = self.view_measurements.get_mut(&element) {
            binding.has_new_content = binding.content.as_ref() != Some(&content);
            binding.content = Some(content);
        }
    }

    pub(super) fn flush_view_measurements(&mut self) -> Result<(), RuntimeBindingError> {
        let scale_factor = self.environment.scale_factor();
        for (element, binding) in &mut self.view_measurements {
            let measure = &binding.measure;
            if measure.measured.content.is_some() && binding.content.is_none() {
                continue;
            }
            let Some(entry) = self.elements.get(element) else {
                continue;
            };
            let (Some(node), Some(resolved)) = (entry.node, &entry.resolved) else {
                continue;
            };
            let is_cpp = matches!(measure.by, Measurer::Cpp);
            let styles = measure.measured.styles.iter();
            let styles: Vec<_> = styles
                .map(|style| style.value(resolved.computed(), is_cpp, view_color))
                .collect();
            let is_current = |(scale, sent): &(f32, _)| *scale == scale_factor && *sent == styles;
            if !binding.has_new_content && binding.measured.as_ref().is_some_and(is_current) {
                continue;
            }
            let data = measure.data(scale_factor, binding.content.as_ref(), &styles);
            let mut hash = DefaultHasher::new();
            measure.view.hash(&mut hash);
            hash_value(&data, &mut hash);
            let spec = MeasurementSpec {
                content_hash: hash.finish(),
                style_hash: 0,
                payload: MeasurementPayload::Custom(CustomMeasurePayload { version: 1, data }),
                pending_policy: PendingMeasurePolicy::Block,
            };
            self.surface.set_measurement(node, Some(spec))?;
            binding.has_new_content = false;
            binding.measured = Some((scale_factor, styles));
        }
        Ok(())
    }
}

/// Measures Views written in Rust, and fits the sizes of the others into the layout.
pub(super) struct ViewMeasurer<'a, Provider> {
    pub(super) host: &'a mut Provider,
    pub(super) elements: &'a FxHashMap<NodeId, Element>,
    pub(super) views: &'a FxHashMap<Element, Binding>,
}

impl<Provider> ViewMeasurer<'_, Provider> {
    fn view(&self, request: &MeasurementRequest) -> Option<&ViewMeasure> {
        let binding = self.views.get(self.elements.get(&request.node)?)?;
        Some(&binding.measure)
    }

    fn measure_in_rust(&self, request: &MeasurementRequest) -> Option<MeasurementResponse> {
        let view = self.view(request)?;
        let (Measurer::Rust(run), MeasurementPayload::Custom(payload)) =
            (view.by, &request.payload)
        else {
            return None;
        };
        let size = view.run(run, &payload.data, &request.constraints);
        Some(MeasurementResponse::Ready {
            key: request.key,
            environment_epoch: request.environment_epoch,
            metrics: MeasurementMetrics::from_size(view.fit(size, &request.constraints)),
        })
    }
}

impl<Provider: MeasurementProvider> MeasurementProvider for ViewMeasurer<'_, Provider> {
    type Error = Provider::Error;

    fn measure_batch(
        &mut self,
        surface: SurfaceId,
        requests: &[MeasurementRequest],
        responses: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Self::Error> {
        if self.views.is_empty() {
            return self.host.measure_batch(surface, requests, responses);
        }
        let mut in_rust: Vec<_> = requests
            .iter()
            .map(|request| self.measure_in_rust(request))
            .collect();
        if in_rust.iter().all(Option::is_none) {
            self.host.measure_batch(surface, requests, responses)?;
        } else {
            let remaining: Vec<_> = requests
                .iter()
                .zip(&in_rust)
                .filter(|(_, response)| response.is_none())
                .map(|(request, _)| request.clone())
                .collect();
            let mut from_host = Vec::with_capacity(remaining.len());
            if !remaining.is_empty() {
                self.host
                    .measure_batch(surface, &remaining, &mut from_host)?;
            }
            let mut from_host = from_host.into_iter();
            responses.extend(
                in_rust
                    .iter_mut()
                    .filter_map(|response| response.take().or_else(|| from_host.next())),
            );
            responses.extend(from_host);
        }
        for (request, response) in requests.iter().zip(responses) {
            if let (Some(view), MeasurementResponse::Ready { metrics, .. }) =
                (self.view(request), response)
            {
                metrics.size = view.fit(metrics.size, &request.constraints);
            }
        }
        Ok(())
    }

    fn measures_synchronously(&self) -> bool {
        self.host.measures_synchronously()
    }

    fn retain_prepared_content(
        &mut self,
        surface: SurfaceId,
        revision: u64,
        retained: &mut dyn Iterator<Item = PreparedContentId>,
    ) {
        self.host
            .retain_prepared_content(surface, revision, retained);
    }
}

fn hash_value(value: &WhiskerValue, hash: &mut impl Hasher) {
    std::mem::discriminant(value).hash(hash);
    match value {
        WhiskerValue::Null => {}
        WhiskerValue::Bool(value) => value.hash(hash),
        WhiskerValue::Int(value) => value.hash(hash),
        WhiskerValue::Float(value) => {
            (if *value == 0.0 { 0.0_f64 } else { *value })
                .to_bits()
                .hash(hash);
        }
        WhiskerValue::String(value) | WhiskerValue::Error(value) => value.hash(hash),
        WhiskerValue::Bytes(value) => value.hash(hash),
        WhiskerValue::Array(values) => {
            values.len().hash(hash);
            for value in values {
                hash_value(value, hash);
            }
        }
        WhiskerValue::Map(values) => {
            values.len().hash(hash);
            for (key, value) in values {
                key.hash(hash);
                hash_value(value, hash);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(value: &WhiskerValue) -> u64 {
        let mut state = DefaultHasher::new();
        hash_value(value, &mut state);
        state.finish()
    }

    #[test]
    fn measurement_hash_preserves_value_types_structure_and_float_equality() {
        let variants = [
            WhiskerValue::Null,
            WhiskerValue::Bool(false),
            WhiskerValue::Int(0),
            WhiskerValue::Float(0.0),
            WhiskerValue::String("0".into()),
            WhiskerValue::Bytes(vec![0]),
            WhiskerValue::Array(vec![WhiskerValue::Int(0)]),
            WhiskerValue::map([("n", WhiskerValue::Int(0))]),
            WhiskerValue::Error("0".into()),
        ];
        let hashes: std::collections::HashSet<_> = variants.iter().map(hash).collect();
        assert_eq!(hashes.len(), variants.len());
        assert_eq!(
            hash(&WhiskerValue::Float(0.0)),
            hash(&WhiskerValue::Float(-0.0))
        );
        let nested = |value| {
            WhiskerValue::map([(
                "values",
                WhiskerValue::Array(vec![WhiskerValue::Float(value)]),
            )])
        };
        assert_ne!(hash(&nested(1.0)), hash(&nested(2.0)));
        assert_eq!(hash(&nested(1.0)), hash(&nested(1.0).clone()));
        assert_ne!(
            hash(&WhiskerValue::Array(vec![
                WhiskerValue::Int(1),
                WhiskerValue::Int(2)
            ])),
            hash(&WhiskerValue::Array(vec![
                WhiskerValue::Int(2),
                WhiskerValue::Int(1)
            ]))
        );
    }
}
