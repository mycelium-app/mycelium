use mycelium_control::test_support::open_outline::*;

#[test]
fn a_document_is_found_by_id_url_id_or_address() {
    let id = "6a1b2c3d-0000-4000-8000-000000000001";

    assert_eq!(document_id(id), id);
    assert_eq!(document_id("aB3dE5fG"), "aB3dE5fG");
    assert_eq!(document_id("https://docs.example/doc/release-notes-aB3dE5fG/"), "aB3dE5fG");
    assert_eq!(document_id(&format!("https://docs.example/doc/{id}")), id);
}
