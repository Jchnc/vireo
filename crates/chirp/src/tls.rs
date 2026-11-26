//! The certificate authorities a request trusts when the user added some of their own, such as
//! those of a company that opens the traffic of its network, or of a server made for testing.

use std::path::{Path, PathBuf};

use ureq::tls::{Certificate, PemItem, RootCerts, parse_pem};

/// The roots to trust: those of the system, which a server on the internet is checked against,
/// and the certificates of `files`, each a PEM file of one or more certificates or one
/// certificate in DER form.
///
/// # Errors
/// A message naming the file when one cannot be read or holds no certificate.
pub fn roots(files: &[PathBuf]) -> Result<RootCerts, String> {
    let mut certificates: Vec<Certificate<'static>> = rustls_native_certs::load_native_certs()
        .certs
        .iter()
        .map(|der| Certificate::from_der(der.as_ref()).to_owned())
        .collect();
    for file in files {
        certificates.extend(read(file)?);
    }
    Ok(RootCerts::new_with_certs(&certificates))
}

/// The certificates of one file.
fn read(file: &Path) -> Result<Vec<Certificate<'static>>, String> {
    let shown = file.display();
    let bytes = std::fs::read(file)
        .map_err(|error| format!("The certificate {shown} was not read: {error}"))?;
    let found = certificates_in(&bytes).map_err(|why| format!("{shown}: {why}"))?;
    if found.is_empty() {
        return Err(format!("{shown} holds no certificate"));
    }
    Ok(found)
}

/// The certificates in the bytes of a file: those of a PEM text, or the one of a DER file.
fn certificates_in(bytes: &[u8]) -> Result<Vec<Certificate<'static>>, String> {
    if !bytes.windows(10).any(|window| window == b"-----BEGIN") {
        return Ok(if bytes.is_empty() {
            Vec::new()
        } else {
            vec![Certificate::from_der(bytes).to_owned()]
        });
    }
    let mut found = Vec::new();
    for item in parse_pem(bytes) {
        if let PemItem::Certificate(certificate) = item.map_err(|error| error.to_string())? {
            found.push(certificate.to_owned());
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_there_is_named_in_the_error() {
        let error = roots(&[PathBuf::from("no/such/ca.pem")]).unwrap_err();
        assert!(error.contains("no/such/ca.pem"), "{error}");
    }

    #[test]
    fn a_pem_without_a_certificate_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.pem");
        std::fs::write(
            &path,
            "-----BEGIN NOTHING-----\nAAAA\n-----END NOTHING-----\n",
        )
        .unwrap();
        let error = roots(&[path]).unwrap_err();
        assert!(error.contains("holds no certificate"), "{error}");
        let empty = dir.path().join("empty.pem");
        std::fs::write(&empty, "").unwrap();
        assert!(roots(&[empty]).is_err());
    }

    #[test]
    fn a_der_file_is_taken_as_one_certificate() {
        // The bytes are not checked here: the TLS provider does that when it is used.
        assert_eq!(
            certificates_in(&[0x30, 0x03, 0x01, 0x01, 0x00])
                .unwrap()
                .len(),
            1
        );
    }
}
