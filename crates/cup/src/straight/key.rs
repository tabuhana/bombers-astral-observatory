//! A key for one meeting, and a connection that only takes the other one's.

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::Ed25519KeyPair;
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use quinn::rustls::client::{AlwaysResolvesClientRawPublicKeys, Resumption};
use quinn::rustls::crypto::{
    CryptoProvider, WebPkiSupportedAlgorithms, aws_lc_rs::default_provider,
    verify_tls13_signature_with_raw_key,
};
use quinn::rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer,
    UnixTime,
};
use quinn::rustls::server::AlwaysResolvesServerRawPublicKeys;
use quinn::rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use quinn::rustls::sign::CertifiedKey;
use quinn::rustls::version::TLS13;
use quinn::rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error,
    PeerIncompatible, ServerConfig, SignatureScheme,
};

/// Both have to mean the same by what they say.
const SPEAKS: &[u8] = b"bombers-straight-1";

pub struct Key {
    /// Base64, for the other one.
    pub public: String,
    own: Arc<CertifiedKey>,
    provider: Arc<CryptoProvider>,
}

impl Key {
    pub fn new() -> Result<Self> {
        let made = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new());
        let made = made.ok().context("no key could be made")?;
        let secret = PrivatePkcs8KeyDer::from(made.as_ref().to_vec());
        let provider = Arc::new(default_provider());
        let secret = provider
            .key_provider
            .load_private_key(PrivateKeyDer::Pkcs8(secret))?;
        let public = secret.public_key().context("no key could be made")?;
        let public = public.as_ref().to_vec();
        Ok(Self {
            public: BASE64_URL_SAFE_NO_PAD.encode(&public),
            own: Arc::new(CertifiedKey::new(
                vec![CertificateDer::from(public)],
                secret,
            )),
            provider,
        })
    }

    /// For taking a knock and for knocking. Nobody but who has the other half of `theirs`
    /// gets in either way.
    pub fn only(&self, theirs: &str) -> Result<(QuicServerConfig, QuicClientConfig)> {
        ensure!(theirs != self.public, "that's this one's own key");
        let theirs = BASE64_URL_SAFE_NO_PAD.decode(theirs).ok();
        let only = Arc::new(Only {
            key: theirs.context("that isn't a key")?,
            ways: self.provider.signature_verification_algorithms,
        });

        let mut takes = ServerConfig::builder_with_provider(self.provider.clone())
            .with_protocol_versions(&[&TLS13])?
            .with_client_cert_verifier(only.clone())
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(
                self.own.clone(),
            )));
        takes.alpn_protocols = vec![SPEAKS.to_vec()];
        takes.send_tls13_tickets = 0;

        let mut knocks = ClientConfig::builder_with_provider(self.provider.clone())
            .with_protocol_versions(&[&TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(only)
            .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(
                self.own.clone(),
            )));
        knocks.alpn_protocols = vec![SPEAKS.to_vec()];
        knocks.resumption = Resumption::disabled();
        Ok((takes.try_into()?, knocks.try_into()?))
    }
}

#[derive(Debug)]
struct Only {
    key: Vec<u8>,
    ways: WebPkiSupportedAlgorithms,
}

impl Only {
    fn is(&self, shown: &CertificateDer<'_>) -> Result<(), Error> {
        match shown.as_ref() == self.key {
            true => Ok(()),
            false => Err(CertificateError::ApplicationVerificationFailure.into()),
        }
    }

    fn signed(
        &self,
        message: &[u8],
        shown: &CertificateDer<'_>,
        seal: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let key = SubjectPublicKeyInfoDer::from(shown.as_ref());
        verify_tls13_signature_with_raw_key(message, &key, seal, &self.ways)
    }
}

const OLD: Error = Error::PeerIncompatible(PeerIncompatible::Tls13RequiredForQuic);

impl ServerCertVerifier for Only {
    fn verify_server_cert(
        &self,
        shown: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.is(shown).map(|()| ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(OLD)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        shown: &CertificateDer<'_>,
        seal: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, shown, seal)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.ways.supported_schemes()
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for Only {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        shown: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.is(shown).map(|()| ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(OLD)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        shown: &CertificateDer<'_>,
        seal: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, shown, seal)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.ways.supported_schemes()
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}
