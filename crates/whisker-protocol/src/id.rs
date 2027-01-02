//! Stable identifiers carried by the semantic frame protocol.

macro_rules! define_id {
    ($name:ident, $repr:ty, $summary:literal) => {
        #[doc = $summary]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name($repr);

        impl $name {
            /// Creates an identifier, returning `None` for the reserved zero value.
            pub const fn new(value: $repr) -> Option<Self> {
                if value == 0 { None } else { Some(Self(value)) }
            }

            /// Returns the integer carried by this identifier.
            pub const fn get(self) -> $repr {
                self.0
            }
        }
    };
}

define_id!(
    SurfaceId,
    u64,
    "Identifies one independently presented surface"
);
define_id!(
    NodeId,
    u64,
    "Identifies one scene node; allocations strictly increase within a scene epoch"
);
define_id!(
    TextSpanId,
    u64,
    "Identifies a logical text element without requiring a native scene node"
);
define_id!(
    ElementTypeId,
    u32,
    "Identifies an element schema negotiated when a surface attaches"
);
define_id!(
    PropertyId,
    u32,
    "Identifies a typed common-style or element-specific property"
);
define_id!(
    CommandId,
    u32,
    "Identifies a command declared by an element schema"
);
define_id!(
    EventId,
    u32,
    "Identifies a node-scoped event declared by an element schema"
);
define_id!(
    PointerId,
    u64,
    "Identifies one Host pointer stream for capture operations"
);
define_id!(
    MeasurementKey,
    u64,
    "Correlates one intrinsic measurement request with its immediate response"
);
define_id!(
    MeasurementRequestId,
    u64,
    "Correlates a deferred intrinsic measurement with its later completion"
);
define_id!(
    PreparedContentId,
    u64,
    "Identifies Host-prepared content shared by measurement and painting"
);
define_id!(
    ResourceId,
    u64,
    "Identifies an image or effect resource negotiated with the Host"
);

/// Set in the numbers of the props and operations of a `#[whisker::view]`, which
/// come from its contract instead of an element schema.
const VIEW_MEMBER: u32 = 1 << 31;

macro_rules! view_members {
    ($($name:ident),*) => {$(
        impl $name {
            /// The identifier of a member of a `#[whisker::view]`, below 2³¹.
            pub const fn view_member(member: u32) -> Self {
                Self(VIEW_MEMBER | member)
            }

            /// The member's number when this identifies one of a `#[whisker::view]`.
            pub const fn as_view_member(self) -> Option<u32> {
                if self.0 & VIEW_MEMBER == 0 {
                    None
                } else {
                    Some(self.0 & !VIEW_MEMBER)
                }
            }
        }
    )*};
}

view_members!(PropertyId, CommandId);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_is_reserved_for_every_id_width() {
        assert_eq!(NodeId::new(0), None);
        assert_eq!(PropertyId::new(0), None);
        assert_eq!(EventId::new(0), None);
        assert_eq!(MeasurementKey::new(0), None);
        assert_eq!(MeasurementRequestId::new(0), None);
        assert_eq!(PreparedContentId::new(0), None);
        assert_eq!(ResourceId::new(0), None);
    }

    #[test]
    fn id_round_trips_its_integer() {
        let id = NodeId::new(42).expect("non-zero ID");
        assert_eq!(id.get(), 42);
    }

    #[test]
    fn view_members_are_told_from_the_members_of_a_schema() {
        assert_eq!(PropertyId::view_member(3).as_view_member(), Some(3));
        assert_eq!(CommandId::view_member(0).as_view_member(), Some(0));
        assert_eq!(PropertyId::new(3).unwrap().as_view_member(), None);
        assert_eq!(CommandId::new(3).unwrap().as_view_member(), None);
    }
}
