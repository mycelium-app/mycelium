use mycelium_control::test_support::remote_images::*;

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();

    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0]);

    bytes
}

#[test]
fn png_gif_jpeg_webp_and_avif_are_recognised_from_their_bytes_with_their_sizes() {
    let gif = [b"GIF89a".as_slice(), &[10, 0, 20, 0]].concat();
    let jpeg = [0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0x01, 0x2c, 0x02, 0x58, 3];
    let lossless = [b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f".as_slice(), &(99u32 | (49u32 << 14)).to_le_bytes()].concat();
    let extended = [b"RIFF\0\0\0\0WEBPVP8X\0\0\0\0\0\0\0\0".as_slice(), &[0x1f, 0x03, 0x00, 0xe7, 0x01, 0x00]].concat();
    let avif = [b"\0\0\0\x18ftypavif\0\0\0\0avifmif1".as_slice(), b"\0\0\0\x14ispe\0\0\0\0\0\0\x03\x20\0\0\x02\x58"].concat();

    assert_eq!(sniff(&png(640, 480)), Some(("image/png", 640, 480)));
    assert_eq!(sniff(&gif), Some(("image/gif", 10, 20)));
    assert_eq!(sniff(&jpeg), Some(("image/jpeg", 600, 300)));
    assert_eq!(sniff(&lossless), Some(("image/webp", 100, 50)));
    assert_eq!(sniff(&extended), Some(("image/webp", 800, 488)));
    assert_eq!(sniff(&avif), Some(("image/avif", 800, 600)));
}

#[test]
fn svg_html_and_unreadable_headers_are_not_images() {
    assert_eq!(sniff(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"), None);
    assert_eq!(sniff(b"<!doctype html><title>Not an image</title>"), None);
    assert_eq!(sniff(b"\x89PNG\r\n\x1a\n"), None);
}

#[test]
fn a_literal_address_is_refused_even_when_public_and_http_is_refused_by_name() {
    let refusal = |address: &str| requested(address).err().map(|refusal| refusal.code);

    assert_eq!(refusal("https://93.184.215.14/a.png"), Some("image_address_refused"));
    assert_eq!(refusal("https://10.0.0.1/a.png"), Some("image_private_address"));
    assert_eq!(refusal("http://10.0.0.1/a.png"), Some("image_private_address"));
    assert_eq!(refusal("http://example.com/a.png"), Some("image_not_https"));
    assert_eq!(refusal("https://user:word@example.com/a.png"), Some("image_address_refused"));
    assert_eq!(refusal("https://example.com/a.png"), None);
}
