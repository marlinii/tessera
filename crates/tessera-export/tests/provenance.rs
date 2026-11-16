//! A manifest written into a picture and read back: who signed, what was
//! done, whether a model made it — and that changing the picture shows.

use std::io::Cursor;

use image::{ImageFormat, Rgb, RgbImage};
use tessera_export::provenance::{read, sign, Claim, Credentials, How};
use tessera_export::Signer;

fn picture(format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    RgbImage::from_fn(96, 64, |x, y| Rgb([(x * 2) as u8, (y * 3) as u8, 120]))
        .write_to(&mut out, format)
        .unwrap();
    out.into_inner()
}

#[test]
fn a_made_picture_says_so_under_the_hubs_own_key() {
    let hub = [5u8; 32];
    let credentials = Credentials::make(&hub).unwrap();
    // The certificate is for the hub key itself.
    assert_eq!(credentials.hub(), Signer::from_bytes(&hub).public_hex());

    let source = "ab".repeat(32);
    for (format, mime) in [
        (ImageFormat::Jpeg, "image/jpeg"),
        (ImageFormat::Png, "image/png"),
    ] {
        let plain = picture(format);
        assert_eq!(read(mime, &plain), None, "an ordinary file carries none");

        let made = sign(
            &credentials,
            &Claim {
                how: How::Generated,
                what: "stylize: watercolour",
                tool: "sd-turbo",
                source: Some(&source),
            },
            mime,
            &plain,
        )
        .unwrap();
        // The same picture, pixel for pixel.
        assert_eq!(
            image::load_from_memory(&made).unwrap().to_rgb8(),
            image::load_from_memory(&plain).unwrap().to_rgb8()
        );
        let p = read(mime, &made).unwrap();
        assert!(p.intact, "{p:?}");
        assert!(p.generated);
        assert_eq!(p.signer.as_deref(), Some(credentials.hub().as_str()));
        assert_eq!(p.generator.as_deref(), Some("Tessera"));
        assert!(
            p.actions
                .iter()
                .any(|a| a == "c2pa.edited: stylize: watercolour"),
            "{p:?}"
        );
        // Of the source, only its hash: no name, no path.
        let text = String::from_utf8_lossy(&made);
        assert!(text.contains(&source));

        let edited = sign(
            &credentials,
            &Claim {
                how: How::Edited,
                what: "caption",
                tool: "tessera",
                source: Some(&source),
            },
            mime,
            &plain,
        )
        .unwrap();
        let p = read(mime, &edited).unwrap();
        assert!(p.intact && !p.generated, "{p:?}");
    }
}

#[test]
fn a_picture_changed_after_signing_no_longer_holds() {
    let credentials = Credentials::make(&[6; 32]).unwrap();
    let made = sign(
        &credentials,
        &Claim {
            how: How::Generated,
            what: "restore",
            tool: "model",
            source: None,
        },
        "image/jpeg",
        &picture(ImageFormat::Jpeg),
    )
    .unwrap();
    assert!(read("image/jpeg", &made).unwrap().intact);

    // Flip a byte of the picture itself, near the end of the file.
    let mut changed = made.clone();
    let at = changed.len() - 40;
    changed[at] ^= 0x55;
    let p = read("image/jpeg", &changed).unwrap();
    assert!(!p.intact, "a changed picture must not pass: {p:?}");
    assert!(p.generated, "and it still says what it was");
}

#[test]
fn the_chain_is_kept_and_only_fits_its_own_hub() {
    let made = Credentials::make(&[7; 32]).unwrap();
    let again = Credentials::from_chain(&[7; 32], made.chain_pem()).unwrap();
    assert_eq!(again.hub(), made.hub());
    assert!(Credentials::from_chain(&[8; 32], made.chain_pem()).is_none());
    assert!(Credentials::from_chain(&[7; 32], "not a chain").is_none());
}
