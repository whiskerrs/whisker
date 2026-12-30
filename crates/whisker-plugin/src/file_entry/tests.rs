use super::*;

#[test]
fn base64_round_trips_arbitrary_bytes() {
    for input in [
        &b""[..],
        &b"f"[..],
        &b"fo"[..],
        &b"foo"[..],
        &b"foob"[..],
        &b"fooba"[..],
        &b"foobar"[..],
        &[0u8, 1, 2, 253, 254, 255][..],
    ] {
        let encoded = base64_encode(input);
        assert!(encoded.is_ascii(), "base64 must be ASCII: {encoded}");
        let decoded = base64_decode(&encoded).expect("decode");
        assert_eq!(decoded, input, "round trip for {input:?}");
    }
}

#[test]
fn base64_matches_known_vectors() {
    // RFC 4648 test vectors.
    assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_decode("Zm9vYmFy").unwrap(), b"foobar");
    assert_eq!(base64_decode("Zm8=").unwrap(), b"fo");
}

#[test]
fn base64_decode_rejects_garbage() {
    assert!(base64_decode("not valid!").is_err());
}

#[test]
fn file_entry_binary_round_trips_through_json() {
    let raw = &[0x89u8, 0x50, 0x4e, 0x47, 0x00, 0xff];
    let entry = FileEntry::binary(raw);
    let json = serde_json::to_string(&entry).unwrap();
    let back: FileEntry = serde_json::from_str(&json).unwrap();
    assert_eq!(back.to_bytes().unwrap(), raw);
}

#[test]
fn file_entry_text_to_bytes_is_utf8() {
    let entry = FileEntry::text("hello");
    assert_eq!(entry.to_bytes().unwrap(), b"hello");
    assert!(entry.contents_base64.is_none());
}

#[test]
fn file_entry_text_default_decodes_without_base64_field() {
    let json = r#"{"contents":"old text"}"#;
    let entry: FileEntry = serde_json::from_str(json).unwrap();
    assert_eq!(entry.to_bytes().unwrap(), b"old text");
}
