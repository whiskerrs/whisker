#[test]
fn required_component_and_view_props_are_checked_by_the_builder_type() {
    let tests = trybuild::TestCases::new();
    tests.compile_fail("tests/ui/missing_required_component_prop.rs");
    tests.compile_fail("tests/ui/missing_required_view_prop.rs");
    tests.compile_fail("tests/ui/view_reference.rs");
    tests.compile_fail("tests/ui/view_style.rs");
    tests.compile_fail("tests/ui/view_children.rs");
    tests.compile_fail("tests/ui/unsupported_data.rs");
    tests.compile_fail("tests/ui/main_return_type.rs");
}
