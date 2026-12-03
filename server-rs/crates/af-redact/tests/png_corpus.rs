use af_redact::{
    INVALID_IMAGE_MARKER, MAX_PNG_BYTES, MAX_PNG_DIMENSION, PngImageBlock, PngRejection,
    VerifiedPngBytes, crc32, decode_strict_base64_bytes, encode_base64, gate_image_block,
};
use serde_json::json;

const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(12 + data.len());
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(tag);
    buf.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(tag);
    crc_input.extend_from_slice(data);
    buf.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    buf
}

fn ihdr_data(
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    compression: u8,
    filter: u8,
    interlace: u8,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(13);
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.push(bit_depth);
    out.push(color_type);
    out.push(compression);
    out.push(filter);
    out.push(interlace);
    out
}

fn build_png(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(PNG_SIG);
    for c in chunks {
        out.extend_from_slice(c);
    }
    out
}

fn minimal_valid_png() -> Vec<u8> {
    build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(
            b"IDAT",
            &[0x78, 0x9c, 0x63, 0x60, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01],
        ),
        chunk(b"IEND", &[]),
    ])
}

#[test]
fn crc32_matches_standard_fixed_vectors() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b"IEND"), 0xAE42_6082);
}

#[test]
fn valid_minimal_and_allowlisted_pngs_pass_and_roundtrip_base64() {
    let minimal = minimal_valid_png();
    let verified = VerifiedPngBytes::verify(minimal.clone()).expect("minimal valid png");
    assert_eq!(verified.width(), 1);
    assert_eq!(verified.height(), 1);
    assert_eq!(verified.as_bytes(), minimal.as_slice());

    let b64 = verified.to_base64();
    let from_b64 = VerifiedPngBytes::decode_strict_base64(&b64).expect("decode strict b64");
    assert_eq!(from_b64, verified);
    assert_eq!(
        VerifiedPngBytes::from_base64(&b64).expect("from_base64 alias"),
        verified
    );
    assert_eq!(
        VerifiedPngBytes::from_bytes(&minimal).expect("from_bytes"),
        verified
    );

    let block = PngImageBlock::new(verified.clone());
    assert_eq!(block.width(), 1);
    assert_eq!(block.height(), 1);
    assert_eq!(block.byte_len(), minimal.len());
    assert_eq!(
        block.to_content_block(),
        json!({
            "type": "image",
            "mimeType": "image/png",
            "data": b64
        })
    );

    let with_allowed = build_png(&[
        chunk(b"IHDR", &ihdr_data(64, 32, 8, 3, 0, 0, 0)),
        chunk(b"gAMA", &45_455u32.to_be_bytes()),
        chunk(b"sRGB", &[0]),
        chunk(b"pHYs", &[0, 0, 0x0b, 0x13, 0, 0, 0x0b, 0x13, 1]),
        chunk(b"PLTE", &[0, 0, 0, 255, 255, 255]),
        chunk(b"tRNS", &[255]),
        chunk(b"IDAT", &[0x01, 0x02]),
        chunk(b"IDAT", &[0x03, 0x04]),
        chunk(b"IEND", &[]),
    ]);
    let verified_allowed = VerifiedPngBytes::verify(with_allowed).expect("allowlisted chunks");
    assert_eq!(verified_allowed.width(), 64);
    assert_eq!(verified_allowed.height(), 32);
}

#[test]
fn c01_rejects_text_metadata_and_unknown_chunks() {
    for tag in [
        *b"tEXt", *b"zTXt", *b"iTXt", *b"eXIf", *b"iCCP", *b"tIME", *b"sPLT", *b"hIST", *b"pRvt",
        *b"FOOB",
    ] {
        let poisoned = build_png(&[
            chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
            chunk(&tag, b"secret=sk-1234567890abcdef"),
            chunk(b"IDAT", &[0x00]),
            chunk(b"IEND", &[]),
        ]);
        assert_eq!(
            VerifiedPngBytes::verify(poisoned.clone()),
            Err(PngRejection::ForbiddenChunk(tag)),
            "expected ForbiddenChunk for {:?}",
            std::str::from_utf8(&tag)
        );

        if tag[0].is_ascii_lowercase() {
            let captured = VerifiedPngBytes::from_capture(&poisoned)
                .expect("from_capture strips ancillary chunks");
            assert_eq!(captured.width(), 1);
            assert_eq!(captured.height(), 1);
            assert!(VerifiedPngBytes::verify(captured.into_bytes()).is_ok());
        } else {
            assert_eq!(
                VerifiedPngBytes::from_capture(&poisoned),
                Err(PngRejection::ForbiddenChunk(tag))
            );
        }
    }
}

#[test]
fn c02_rejects_single_bit_crc_corruption_on_every_chunk() {
    let base = build_png(&[
        chunk(b"IHDR", &ihdr_data(2, 2, 8, 6, 0, 0, 0)),
        chunk(b"gAMA", &45_455u32.to_be_bytes()),
        chunk(b"IDAT", &[0x78, 0x9c, 0x01, 0x00]),
        chunk(b"IEND", &[]),
    ]);

    let ihdr_crc_pos = 8 + 4 + 4 + 13 + 3;
    let gama_start = ihdr_crc_pos + 1;
    let gama_crc_pos = gama_start + 4 + 4 + 4 + 3;
    let idat_start = gama_crc_pos + 1;
    let idat_data_pos = idat_start + 8;
    let idat_crc_pos = idat_start + 4 + 4 + 4 + 3;
    let iend_crc_pos = base.len() - 1;

    for pos in [
        ihdr_crc_pos,
        gama_crc_pos,
        idat_data_pos,
        idat_crc_pos,
        iend_crc_pos,
    ] {
        let mut flipped = base.clone();
        flipped[pos] ^= 0x01;
        assert_eq!(
            VerifiedPngBytes::verify(flipped),
            Err(PngRejection::CrcMismatch),
            "expected CrcMismatch for bit flip at byte {pos}"
        );
    }

    let mut bad_text = build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"tEXt", b"note"),
        chunk(b"IDAT", &[0x00]),
        chunk(b"IEND", &[]),
    ]);
    let text_data_pos = 8 + 25 + 8;
    bad_text[text_data_pos] ^= 0x01;
    assert_eq!(
        VerifiedPngBytes::from_capture(&bad_text),
        Err(PngRejection::CrcMismatch)
    );
}

#[test]
fn c03_rejects_trailing_bytes_missing_idat_and_missing_iend() {
    let mut with_trailing = minimal_valid_png();
    with_trailing.push(0x00);
    assert_eq!(
        VerifiedPngBytes::verify(with_trailing.clone()),
        Err(PngRejection::TrailingBytes)
    );
    assert_eq!(
        VerifiedPngBytes::from_capture(&with_trailing),
        Err(PngRejection::TrailingBytes)
    );

    let missing_idat = build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"IEND", &[]),
    ]);
    assert_eq!(
        VerifiedPngBytes::verify(missing_idat),
        Err(PngRejection::MissingIdat)
    );

    let missing_iend = build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"IDAT", &[0x00]),
    ]);
    assert_eq!(
        VerifiedPngBytes::verify(missing_iend),
        Err(PngRejection::MissingIend)
    );

    let nonempty_iend = build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"IDAT", &[0x00]),
        chunk(b"IEND", &[0x01]),
    ]);
    assert_eq!(
        VerifiedPngBytes::verify(nonempty_iend),
        Err(PngRejection::ChunkLayout)
    );
}

#[test]
fn rejects_bad_signature_ihdr_position_dimensions_and_chunk_ordering() {
    assert_eq!(
        VerifiedPngBytes::verify(b"not a png file".to_vec()),
        Err(PngRejection::Signature)
    );

    let ihdr_second = build_png(&[
        chunk(b"gAMA", &45_455u32.to_be_bytes()),
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"IDAT", &[0x00]),
        chunk(b"IEND", &[]),
    ]);
    assert_eq!(
        VerifiedPngBytes::verify(ihdr_second.clone()),
        Err(PngRejection::IhdrInvalid)
    );
    assert_eq!(
        VerifiedPngBytes::from_capture(&ihdr_second),
        Err(PngRejection::IhdrInvalid)
    );

    let text_before_ihdr = build_png(&[
        chunk(b"tEXt", b"pre"),
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"IDAT", &[0x00]),
        chunk(b"IEND", &[]),
    ]);
    assert_eq!(
        VerifiedPngBytes::from_capture(&text_before_ihdr),
        Err(PngRejection::IhdrInvalid)
    );

    for bad_ihdr in [
        ihdr_data(0, 1, 8, 2, 0, 0, 0),
        ihdr_data(1, 0, 8, 2, 0, 0, 0),
        ihdr_data(MAX_PNG_DIMENSION + 1, 1, 8, 2, 0, 0, 0),
        ihdr_data(1, MAX_PNG_DIMENSION + 1, 8, 2, 0, 0, 0),
        ihdr_data(1, 1, 4, 2, 0, 0, 0),
        ihdr_data(1, 1, 16, 3, 0, 0, 0),
        ihdr_data(1, 1, 8, 5, 0, 0, 0),
        ihdr_data(1, 1, 8, 2, 1, 0, 0),
        ihdr_data(1, 1, 8, 2, 0, 1, 0),
        ihdr_data(1, 1, 8, 2, 0, 0, 2),
        vec![0u8; 12],
    ] {
        let png = build_png(&[
            chunk(b"IHDR", &bad_ihdr),
            chunk(b"IDAT", &[0x00]),
            chunk(b"IEND", &[]),
        ]);
        assert_eq!(
            VerifiedPngBytes::verify(png),
            Err(PngRejection::IhdrInvalid)
        );
    }

    let split_idat = build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"IDAT", &[0x01]),
        chunk(b"pHYs", &[0, 0, 0, 1, 0, 0, 0, 1, 0]),
        chunk(b"IDAT", &[0x02]),
        chunk(b"IEND", &[]),
    ]);
    assert_eq!(
        VerifiedPngBytes::verify(split_idat),
        Err(PngRejection::ChunkLayout)
    );

    let plte_after_idat = build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"IDAT", &[0x01]),
        chunk(b"PLTE", &[0, 0, 0]),
        chunk(b"IEND", &[]),
    ]);
    assert_eq!(
        VerifiedPngBytes::verify(plte_after_idat),
        Err(PngRejection::ChunkLayout)
    );

    let dup_plte = build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 3, 0, 0, 0)),
        chunk(b"PLTE", &[0, 0, 0]),
        chunk(b"PLTE", &[1, 1, 1]),
        chunk(b"IDAT", &[0x01]),
        chunk(b"IEND", &[]),
    ]);
    assert_eq!(
        VerifiedPngBytes::verify(dup_plte),
        Err(PngRejection::ChunkLayout)
    );

    let mut truncated = minimal_valid_png();
    truncated.truncate(truncated.len() - 3);
    assert_eq!(
        VerifiedPngBytes::verify(truncated),
        Err(PngRejection::ChunkLayout)
    );

    let oversized = vec![0u8; MAX_PNG_BYTES + 1];
    assert_eq!(
        VerifiedPngBytes::verify(oversized),
        Err(PngRejection::TooLarge)
    );
}

#[test]
fn c04_strict_base64_rejects_whitespace_newlines_and_non_canonical_padding() {
    let valid_png = minimal_valid_png();
    let valid_b64 = encode_base64(&valid_png);
    assert!(VerifiedPngBytes::decode_strict_base64(&valid_b64).is_ok());

    let with_newline = format!("{}\n{}", &valid_b64[..16], &valid_b64[16..]);
    assert_eq!(
        VerifiedPngBytes::decode_strict_base64(&with_newline),
        Err(PngRejection::Base64)
    );
    let with_space = format!(" {valid_b64}");
    assert_eq!(
        VerifiedPngBytes::decode_strict_base64(&with_space),
        Err(PngRejection::Base64)
    );
    let unpadded = valid_b64.trim_end_matches('=');
    if unpadded.len() != valid_b64.len() {
        assert_eq!(
            VerifiedPngBytes::decode_strict_base64(unpadded),
            Err(PngRejection::Base64)
        );
    }

    assert_eq!(decode_strict_base64_bytes(""), Err(PngRejection::Base64));
    assert_eq!(decode_strict_base64_bytes("ABC"), Err(PngRejection::Base64));
    assert_eq!(
        decode_strict_base64_bytes("AA=A"),
        Err(PngRejection::Base64)
    );
    assert_eq!(
        decode_strict_base64_bytes("===="),
        Err(PngRejection::Base64)
    );
    assert_eq!(
        decode_strict_base64_bytes("AB=="),
        Err(PngRejection::Base64)
    );
    assert_eq!(
        decode_strict_base64_bytes("AAB="),
        Err(PngRejection::Base64)
    );
    assert_eq!(
        decode_strict_base64_bytes("AA==AA=="),
        Err(PngRejection::Base64)
    );
    assert_eq!(
        decode_strict_base64_bytes("ab-d"),
        Err(PngRejection::Base64)
    );
    assert_eq!(
        decode_strict_base64_bytes("ab_d"),
        Err(PngRejection::Base64)
    );

    let mut padded_png = build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"IDAT", &[0x00]),
        chunk(b"IEND", &[]),
    ]);
    while padded_png.len().is_multiple_of(3) {
        padded_png = build_png(&[
            chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
            chunk(b"IDAT", &[0x00, 0x01]),
            chunk(b"IEND", &[]),
        ]);
    }
    let canon = encode_base64(&padded_png);
    let mut non_canon_bytes = canon.into_bytes();
    let pad_count = non_canon_bytes
        .iter()
        .rev()
        .take_while(|&&b| b == b'=')
        .count();
    let last_data_idx = non_canon_bytes.len() - pad_count - 1;
    let orig = non_canon_bytes[last_data_idx];
    non_canon_bytes[last_data_idx] = if orig == b'A' { b'B' } else { orig + 1 };
    let non_canon = String::from_utf8(non_canon_bytes).expect("ascii");
    assert_eq!(
        VerifiedPngBytes::decode_strict_base64(&non_canon),
        Err(PngRejection::Base64)
    );
}

#[test]
fn gate_image_block_allows_canonical_png_and_replaces_invalid_or_other_mime() {
    let valid_b64 = encode_base64(&minimal_valid_png());
    let gated_ok = gate_image_block(&json!({
        "type": "image",
        "mimeType": "image/png",
        "data": valid_b64,
        "extraSmuggled": "drop_me"
    }));
    assert_eq!(
        gated_ok,
        json!({
            "type": "image",
            "mimeType": "image/png",
            "data": valid_b64
        })
    );

    let poisoned_b64 = encode_base64(&build_png(&[
        chunk(b"IHDR", &ihdr_data(1, 1, 8, 2, 0, 0, 0)),
        chunk(b"tEXt", b"secret=sk-1234567890abcdef"),
        chunk(b"IDAT", &[0x00]),
        chunk(b"IEND", &[]),
    ]));
    assert_eq!(
        gate_image_block(&json!({
            "type": "image",
            "mimeType": "image/png",
            "data": poisoned_b64
        })),
        json!({
            "type": "text",
            "text": INVALID_IMAGE_MARKER
        })
    );

    assert_eq!(
        gate_image_block(&json!({
            "type": "image",
            "mimeType": "image/jpeg",
            "data": valid_b64
        })),
        json!({
            "type": "text",
            "text": INVALID_IMAGE_MARKER
        })
    );

    let text_block = json!({ "type": "text", "text": "hello" });
    assert_eq!(gate_image_block(&text_block), text_block);
}
