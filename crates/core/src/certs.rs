//! Local certificate authority limited to .test and localhost.

use crate::util::{command, protect, run, unprotect, write_atomic, Root};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa,
    Issuer, KeyPair, KeyUsagePurpose, NameConstraints,
};
use sha1::{Digest, Sha1};
use std::{fs, path::PathBuf};

pub const CA_NAME: &str = "Liberty Local CA";

fn ca_params() -> CertificateParams {
    let mut p = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, CA_NAME);
    p.distinguished_name = dn;
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    // Even a stolen key cannot impersonate a real website.
    p.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![
            GeneralSubtree::DnsName("test".into()),
            GeneralSubtree::DnsName("localhost".into()),
        ],
        excluded_subtrees: vec![],
    });
    let now = time::OffsetDateTime::now_utc();
    p.not_before = now - time::Duration::days(1);
    p.not_after = now + time::Duration::days(3650);
    p
}

pub fn ca_cert_path(root: &Root) -> PathBuf {
    root.certs().join("liberty-ca.crt")
}

/// Load the authority key, creating a new authority if this account cannot read it.
fn ca_key(root: &Root) -> Result<KeyPair> {
    let key_file = root.certs().join("liberty-ca.key.dpapi");
    if let Ok(stored) = fs::read_to_string(&key_file) {
        if let Ok(pem) = unprotect(stored.trim()) {
            if ca_cert_path(root).exists() {
                return Ok(KeyPair::from_pem(&pem)?);
            }
        }
    }
    let key = KeyPair::generate()?;
    let cert = ca_params().self_signed(&key)?;
    // Old site certificates were signed by the previous authority.
    for entry in fs::read_dir(root.certs()).into_iter().flatten().flatten() {
        let _ = fs::remove_file(entry.path());
    }
    write_atomic(&ca_cert_path(root), cert.pem())?;
    write_atomic(&key_file, protect(&key.serialize_pem())?)?;
    Ok(key)
}

/// Create the authority if there is none yet.
pub fn ensure_authority(root: &Root) -> Result<()> {
    fs::create_dir_all(root.certs())?;
    ca_key(root)?;
    Ok(())
}

pub fn site_cert(root: &Root, name: &str) -> Result<(PathBuf, PathBuf)> {
    fs::create_dir_all(root.certs())?;
    let ca = ca_key(root)?;
    // An existing pair is kept as it is, so change this file name whenever the names inside change.
    // The older pair stays: a running nginx may still point at it.
    let crt = root.certs().join(format!("{name}.test.local.crt"));
    let key = root.certs().join(format!("{name}.test.local.key"));
    if crt.exists() && key.exists() {
        return Ok((crt, key));
    }
    let host = format!("{name}.test");
    // localhost too, for a project that points its own https tool at this certificate.
    let mut p = CertificateParams::new(vec![host.clone(), format!("*.{host}"), "localhost".into()])?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, host);
    p.distinguished_name = dn;
    p.use_authority_key_identifier_extension = true;
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let now = time::OffsetDateTime::now_utc();
    p.not_before = now - time::Duration::days(1);
    p.not_after = now + time::Duration::days(820);
    let leaf = KeyPair::generate()?;
    let issuer = Issuer::new(ca_params(), ca);
    let cert = p.signed_by(&leaf, &issuer)?;
    write_atomic(&key, leaf.serialize_pem())?;
    write_atomic(&crt, cert.pem())?;
    Ok((crt, key))
}

/// How Windows identifies this folder's own authority. Its name is the same in every folder.
fn thumbprint(root: &Root) -> Result<String> {
    let pem = fs::read_to_string(ca_cert_path(root))?;
    let body: String = pem.lines().filter(|l| !l.starts_with('-')).collect();
    Ok(Sha1::digest(STANDARD.decode(body)?).iter().map(|b| format!("{b:02x}")).collect())
}

pub fn is_trusted(root: &Root) -> bool {
    thumbprint(root).is_ok_and(|id| {
        command("certutil").args(["-user", "-verifystore", "Root", &id]).output().is_ok_and(|o| o.status.success())
    })
}

/// Windows shows its own confirmation dialog before adding the authority.
pub fn trust(root: &Root) -> Result<()> {
    fs::create_dir_all(root.certs())?;
    ca_key(root)?;
    run(command("certutil").args(["-user", "-addstore", "Root"]).arg(ca_cert_path(root)))
        .context("the certificate was not added")?;
    // The app's earlier name left its own authority behind; Windows asks before removing it.
    let _ = run(command("certutil").args(["-user", "-delstore", "Root", "Devstack Local CA"]));
    Ok(())
}

pub fn untrust(root: &Root) -> Result<()> {
    run(command("certutil").args(["-user", "-delstore", "Root", &thumbprint(root)?]))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_authority_once_and_site_certificates() {
        let root = Root(std::env::temp_dir().join(format!("liberty-certs-{}", std::process::id())));
        let (crt, key) = site_cert(&root, "shop").unwrap();
        // A certificate made before localhost was added is not reused, and stays on disk.
        let old = root.certs().join("old.test.crt");
        fs::write(&old, "old").unwrap();
        fs::write(root.certs().join("old.test.key"), "old").unwrap();
        assert_ne!(site_cert(&root, "old").unwrap().0, old);
        assert_eq!(fs::read_to_string(&old).unwrap(), "old");
        let ca = fs::read_to_string(ca_cert_path(&root)).unwrap();
        assert!(fs::read_to_string(&crt).unwrap().contains("BEGIN CERTIFICATE"));
        assert!(fs::read_to_string(&key).unwrap().contains("PRIVATE KEY"));
        site_cert(&root, "blog").unwrap();
        assert_eq!(ca, fs::read_to_string(ca_cert_path(&root)).unwrap());
        // The same identifier Windows reports, and a new authority is not trusted just by its name.
        let dump = command("certutil").arg("-dump").arg(ca_cert_path(&root)).output().unwrap();
        assert!(String::from_utf8_lossy(&dump.stdout).contains(&thumbprint(&root).unwrap()));
        assert!(!is_trusted(&root));
        let _ = fs::remove_dir_all(&root.0);
    }
}
