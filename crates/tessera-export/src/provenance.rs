//! C2PA manifests on what the library makes (spec §14.1, Design Law 8).
//!
//! Every image Tessera produces (a caption drawn on a photo, a restored
//! scan, a generated picture) is written with a signed C2PA manifest
//! inside the file: what was done, by what, from which original, and
//! whether a trained model generated any of it. Other software that reads
//! Content Credentials reads it; so does Tessera, on any file it is shown.
//!
//! **Who signs.** The library, with its hub key. C2PA wants an X.509
//! certificate, so the library makes its own: a root made once for this
//! library, and under it a certificate whose public key *is* the hub key.
//! No authority issued it, so other software will say "signed, by a signer
//! it does not know", which is the truth. To a hub that has paired with
//! this one the signer is known exactly: it is the key they paired with.
//!
//! **What it never does.** Nothing here touches the network (no
//! timestamp authority, no trust list, no revocation lookup), and nothing
//! of the source photo is embedded but its content hash: no thumbnail, no
//! file name, no path.

use std::io::Cursor;

use base64::Engine as _;
use c2pa::{Builder, CallbackSigner, Context, Reader, SigningAlg};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, PKCS_ED25519,
};
use serde::Serialize;
use serde_json::json;
use tessera_core::{Error, Result};

use crate::sign::to_hex;

/// IPTC's term for "a trained model made part of this, over real media".
const COMPOSITE_WITH_AI: &str =
    "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia";
/// IPTC's term for "an algorithm, not a trained model, changed this".
const ALGORITHMIC: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/algorithmicMedia";

/// An Ed25519 public key as it sits inside a certificate.
const ED25519_SPKI: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// The library's signing identity for C2PA: its certificate chain and the
/// hub key the chain ends in.
#[derive(Clone)]
pub struct Credentials {
    chain_pem: String,
    key_pem: String,
}

/// An Ed25519 secret as PKCS#8.
fn pkcs8(secret: &[u8; 32]) -> Vec<u8> {
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend_from_slice(secret);
    der
}

fn cert(e: rcgen::Error) -> Error {
    Error::InvalidData(format!("the library's certificate could not be made: {e}"))
}

fn c2pa_err(e: c2pa::Error) -> Error {
    Error::InvalidData(format!("the content credential could not be written: {e}"))
}

impl Credentials {
    /// Make the library's certificates: a root of its own, and under it a
    /// certificate for the hub key. The root's key is used once, here, and
    /// dropped: nothing else is ever issued under it.
    pub fn make(hub_secret: &[u8; 32]) -> Result<Self> {
        let root_key = KeyPair::generate_for(&PKCS_ED25519).map_err(cert)?;
        let mut root = CertificateParams::new(Vec::<String>::new()).map_err(cert)?;
        root.distinguished_name
            .push(DnType::CommonName, "Tessera library root");
        root.distinguished_name
            .push(DnType::OrganizationName, "Tessera");
        root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        root.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let root_cert = root.self_signed(&root_key).map_err(cert)?;
        let issuer = Issuer::new(root, root_key);

        let leaf_key = Self::key(hub_secret)?;
        let mut leaf = CertificateParams::new(Vec::<String>::new()).map_err(cert)?;
        leaf.distinguished_name
            .push(DnType::CommonName, "Tessera library");
        leaf.distinguished_name
            .push(DnType::OrganizationName, "Tessera");
        leaf.is_ca = IsCa::ExplicitNoCa;
        leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::EmailProtection];
        leaf.use_authority_key_identifier_extension = true;
        let leaf_cert = leaf.signed_by(&leaf_key, &issuer).map_err(cert)?;

        Ok(Self {
            chain_pem: format!("{}{}", leaf_cert.pem(), root_cert.pem()),
            key_pem: leaf_key.serialize_pem(),
        })
    }

    /// The identity again, from a chain [`Credentials::make`] made before
    /// and the library kept. `None` if the chain is not for this hub key,
    /// in which case a new one is made.
    pub fn from_chain(hub_secret: &[u8; 32], chain_pem: &str) -> Option<Self> {
        let key = Self::key(hub_secret).ok()?;
        let ours = to_hex(key.public_key_raw());
        (signer_key(chain_pem)? == ours).then(|| Self {
            chain_pem: chain_pem.to_string(),
            key_pem: key.serialize_pem(),
        })
    }

    fn key(hub_secret: &[u8; 32]) -> Result<KeyPair> {
        KeyPair::from_pkcs8_der_and_sign_algo(&pkcs8(hub_secret).into(), &PKCS_ED25519)
            .map_err(cert)
    }

    /// The certificate chain, to keep.
    pub fn chain_pem(&self) -> &str {
        &self.chain_pem
    }

    /// The hub key these sign as, as hex.
    pub fn hub(&self) -> String {
        signer_key(&self.chain_pem).unwrap_or_default()
    }
}

/// How an image came to be, as far as honesty is concerned.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Changed by ordinary means: text drawn on, levels, a filter.
    Edited,
    /// A trained model generated some or all of its pixels.
    Generated,
}

/// What a manifest says of the image it is in.
#[derive(Clone, Debug)]
pub struct Claim<'a> {
    /// Edited, or generated.
    pub how: How,
    /// What was done, in a few words: "caption", "restore", "stylize: sketch".
    pub what: &'a str,
    /// What did it: a model's name, or the renderer's.
    pub tool: &'a str,
    /// The content hash of the original it was made from, as hex.
    pub source: Option<&'a str>,
}

/// Write `image` again with a signed manifest inside it. `format` is its
/// MIME type: `image/jpeg` or `image/png`. The picture is unchanged; the
/// bytes are not, so this is done before the file is taken into the
/// library.
pub fn sign(
    credentials: &Credentials,
    claim: &Claim<'_>,
    format: &str,
    image: &[u8],
) -> Result<Vec<u8>> {
    let key_pem = credentials.key_pem.clone();
    let signer = CallbackSigner::new(
        move |_: *const (), data: &[u8]| CallbackSigner::ed25519_sign(data, key_pem.as_bytes()),
        SigningAlg::Ed25519,
        credentials.chain_pem.as_bytes(),
    );

    let mut action = json!({
        "action": "c2pa.edited",
        "description": claim.what,
        "softwareAgent": { "name": claim.tool },
        "digitalSourceType": match claim.how {
            How::Edited => ALGORITHMIC,
            How::Generated => COMPOSITE_WITH_AI,
        },
    });
    let mut definition = json!({
        "format": format,
        "claim_generator_info": [{ "name": "Tessera", "version": env!("CARGO_PKG_VERSION") }],
    });
    let mut actions = Vec::new();
    if let Some(source) = claim.source {
        // The original, by its content hash and nothing else.
        definition["ingredients"] = json!([{
            "title": source,
            "format": format,
            "relationship": "parentOf",
            "instance_id": format!("blake3:{source}"),
            "label": "source",
        }]);
        actions.push(json!({
            "action": "c2pa.opened",
            "parameters": { "ingredientIds": ["source"] },
        }));
        action["parameters"] = json!({ "ingredientIds": ["source"] });
    } else {
        action["action"] = json!("c2pa.created");
    }
    actions.push(action);
    definition["assertions"] = json!([{ "label": "c2pa.actions", "data": { "actions": actions } }]);

    let mut builder = Builder::from_context(Context::new())
        .with_definition(definition.to_string())
        .map_err(c2pa_err)?;
    let mut out = Cursor::new(Vec::new());
    builder
        .sign(&signer, format, &mut Cursor::new(image), &mut out)
        .map_err(c2pa_err)?;
    Ok(out.into_inner())
}

/// What a file's manifest says, and whether it holds.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Provenance {
    /// Whether the manifest's signature is good and the picture is the one
    /// it was signed over. `false`: the file was changed after signing, or
    /// the manifest was.
    pub intact: bool,
    /// The key that signed, as hex, when it is an Ed25519 key: a Tessera
    /// library's hub key. `None` for other software's signatures.
    pub signer: Option<String>,
    /// Who the certificate says signed.
    pub signed_by: Option<String>,
    /// What produced the file.
    pub generator: Option<String>,
    /// Whether it says a trained model generated any of the picture.
    pub generated: bool,
    /// What was done, in order.
    pub actions: Vec<String>,
}

/// Read the manifest inside an image, if it has one. `None`: no manifest,
/// which says nothing either way about where the picture came from.
pub fn read(format: &str, image: &[u8]) -> Option<Provenance> {
    let reader = Reader::from_context(Context::new())
        .with_stream(format, Cursor::new(image))
        .ok()?;
    let manifest = reader.active_manifest()?;
    // "Not on a trust list" is expected of a library's own certificate and
    // is not damage; anything else that fails is.
    let intact = reader
        .validation_results()
        .and_then(|r| r.active_manifest())
        .is_some_and(|m| {
            m.failure()
                .iter()
                .all(|f| f.code() == "signingCredential.untrusted")
        });
    let info = manifest.signature_info();
    let value: serde_json::Value = serde_json::from_str(&reader.json()).unwrap_or_default();
    let label = reader.active_label().unwrap_or_default();
    let mut actions = Vec::new();
    let mut generated = false;
    for assertion in value["manifests"][label]["assertions"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for action in assertion["data"]["actions"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let source = action["digitalSourceType"].as_str().unwrap_or_default();
            // Every IPTC term for a trained model's output ends this way:
            // trainedAlgorithmicMedia, compositeWithTrainedAlgorithmicMedia.
            generated |= source.ends_with("rainedAlgorithmicMedia");
            let name = action["action"].as_str().unwrap_or_default();
            actions.push(match action["description"].as_str() {
                Some(what) => format!("{name}: {what}"),
                None => name.to_string(),
            });
        }
    }
    Some(Provenance {
        intact,
        signer: info.and_then(|i| signer_key(i.cert_chain())),
        signed_by: info.and_then(|i| i.common_name.clone()),
        generator: manifest
            .claim_generator_info
            .as_ref()
            .and_then(|g| g.first())
            .map(|g| g.name.clone()),
        generated,
        actions,
    })
}

/// The Ed25519 key of the first certificate in a PEM chain, as hex.
fn signer_key(chain_pem: &str) -> Option<String> {
    let body: String = chain_pem
        .lines()
        .skip_while(|l| !l.starts_with("-----BEGIN"))
        .skip(1)
        .take_while(|l| !l.starts_with("-----END"))
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .ok()?;
    let at = der
        .windows(ED25519_SPKI.len())
        .position(|w| w == ED25519_SPKI)?;
    let key = der.get(at + ED25519_SPKI.len()..at + ED25519_SPKI.len() + 32)?;
    Some(to_hex(key))
}
