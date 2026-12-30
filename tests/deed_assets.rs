//! The recreated title-deed card images (assets/deeds/*.raw.z, embedded via
//! src/deeds_table.rs) must all inflate to exactly w*h*3 bytes, and every
//! language must carry the full set: 28 deed spaces + the jail card (99).
use flate2::read::ZlibDecoder;
use std::io::Read;
use monopoly3d_lib::deeds::DEED_TABLE;

#[test]
fn all_deed_assets_inflate() {
    for (lang, space, w, h, z) in DEED_TABLE {
        let mut out = Vec::new();
        ZlibDecoder::new(*z).read_to_end(&mut out)
            .unwrap_or_else(|e| panic!("{lang}_{space}: zlib error {e}"));
        assert_eq!(out.len(), (*w as usize) * (*h as usize) * 3,
            "{lang}_{space}: expected {} bytes", (*w as usize) * (*h as usize) * 3);
    }
}

#[test]
fn every_language_has_all_cards() {
    for lang in ["us", "nl", "uk", "de"] {
        let n = DEED_TABLE.iter().filter(|e| e.0 == lang).count();
        assert_eq!(n, 29, "language {lang}: expected 29 cards (28 deeds + jail card), got {n}");
    }
    // spot-check: the 28 deed spaces are present in every language
    for space in [1u16, 3, 5, 6, 8, 9, 11, 12, 13, 14, 15, 16, 18, 19, 21, 23,
                  24, 25, 26, 27, 28, 29, 31, 32, 34, 35, 37, 39, 99] {
        for lang in ["us", "nl", "uk", "de"] {
            assert!(DEED_TABLE.iter().any(|e| e.0 == lang && e.1 == space),
                "missing {lang}_{space}");
        }
    }
}
