//! Client certificates and private certificate authorities, per host, set by the user in
//! Settings › Certificates. `<data dir>/certificates.json` holds hosts and file paths, key
//! passwords and the leave for agents are in a DPAPI file beside it. Neither a tool nor a workspace file reaches them, and
//! a certificate is only offered to its own host.

use crate::app_paths::write_file_atomic;
use crate::windows_dpapi_secret::{protect, unprotect};
use anyhow::{Context, Result, anyhow, bail, ensure};
use pkcs8::EncryptedPrivateKeyInfo;
use pkcs8::der::pem::PemLabel;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

const LIST_FILE: &str = "certificates.json";
const PASSWORD_FILE: &str = "certificates.secrets";

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostCertificate {
    /// `api.example.com`, or `api.example.com:8443` for that port only.
    pub host: String,
    /// PEM file with the authority the server's certificate is signed by; empty = none.
    pub ca_file: String,
    /// PEM files of the client certificate (with its chain) and its key; both or none.
    pub cert_file: String,
    pub key_file: String,
    #[serde(skip)]
    pub key_password: String,
    /// The AI assistant, MCP agents and schedules may present the client certificate too. Kept
    /// with the password, so editing the list file cannot switch it on.
    #[serde(skip)]
    pub allow_agents: bool,
}

/// The encrypted file.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Protected {
    passwords: BTreeMap<String, String>,
    /// Hosts whose certificate agents may use.
    agents: BTreeSet<String>,
}

impl Protected {
    fn read(data_dir: &Path) -> Result<Self> {
        let blob = match std::fs::read(data_dir.join(PASSWORD_FILE)) {
            Ok(blob) => blob,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).context("couldn't read the certificate passwords"),
        };
        let plain = unprotect(&blob).context("couldn't open the certificate passwords")?;
        // The first version was only the list of passwords. The parser message could quote one.
        serde_json::from_slice(&plain)
            .or_else(|_| serde_json::from_slice(&plain).map(|passwords| Self { passwords, agents: BTreeSet::new() }))
            .map_err(|_| anyhow!("the certificate passwords are damaged"))
    }
}

impl fmt::Debug for HostCertificate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HostCertificate({}, {}, {}, {})", self.host, self.ca_file, self.cert_file, self.key_file)
    }
}

/// What a connection needs, read from the files. Also the key of the client cache, so an edited
/// file gets a new client.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct CertificateMaterial {
    pub ca: Option<Vec<u8>>,
    /// Certificate chain and readable key, in one PEM text.
    pub identity: Option<Vec<u8>>,
}

fn normal_host(host: &str) -> Result<String> {
    let host = host.trim().trim_start_matches("https://").trim_end_matches('/').to_lowercase();
    let url = Url::parse(&format!("https://{host}")).ok().filter(|u| u.path() == "/" && u.query().is_none() && u.username().is_empty() && u.has_host());
    let url = url.filter(|_| !host.is_empty() && !host.contains('*')).ok_or_else(|| anyhow!("write a host like api.example.com or api.example.com:8443"))?;
    let name = url.host_str().unwrap_or_default();
    // `Url` drops the port when it is 443, the only one plain https uses.
    Ok(match host.rsplit_once(':').and_then(|(_, port)| port.parse::<u16>().ok()) {
        Some(port) => format!("{name}:{port}"),
        None => name.to_string(),
    })
}

fn read(path: &str, what: &str) -> Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("couldn't read the {what} {path}"))
}

/// The key as rustls takes it: an encrypted one is opened with `password`.
fn readable_key(pem: Vec<u8>, path: &str, password: &str) -> Result<Vec<u8>> {
    let text = String::from_utf8(pem).map_err(|_| anyhow!("the key file {path} is not a PEM file"))?;
    ensure!(!text.contains("Proc-Type: 4,ENCRYPTED"), "the key {path} is encrypted in an old format; convert it with: openssl pkcs8 -topk8");
    if !text.contains(EncryptedPrivateKeyInfo::PEM_LABEL) {
        return Ok(text.into_bytes());
    }
    ensure!(!password.is_empty(), "the key {path} is encrypted and needs its password");
    let (_, document) = pkcs8::SecretDocument::from_pem(text.trim()).map_err(|_| anyhow!("the key file {path} is damaged"))?;
    let encrypted = EncryptedPrivateKeyInfo::try_from(document.as_bytes()).map_err(|_| anyhow!("the key {path} uses an encryption that is not supported"))?;
    let plain = encrypted.decrypt(password).map_err(|_| anyhow!("couldn't open the key {path}: wrong password or unsupported encryption"))?;
    let pem = plain.to_pem("PRIVATE KEY", pkcs8::LineEnding::LF).map_err(|_| anyhow!("the key file {path} is damaged"))?;
    Ok(pem.as_bytes().to_vec())
}

impl HostCertificate {
    fn material(&self) -> Result<CertificateMaterial> {
        let ca = (!self.ca_file.is_empty()).then(|| read(&self.ca_file, "certificate authority file")).transpose()?;
        let identity = if self.cert_file.is_empty() && self.key_file.is_empty() {
            None
        } else {
            let mut pem = read(&self.cert_file, "client certificate")?;
            pem.push(b'\n');
            pem.extend(readable_key(read(&self.key_file, "client key")?, &self.key_file, &self.key_password)?);
            Some(pem)
        };
        Ok(CertificateMaterial { ca, identity })
    }

    /// Everything that would fail at send time, found when the user saves.
    fn check(&self) -> Result<()> {
        ensure!(self.cert_file.is_empty() == self.key_file.is_empty(), "a client certificate needs both the certificate and its key");
        ensure!(!self.ca_file.is_empty() || !self.cert_file.is_empty(), "choose a certificate authority or a client certificate");
        self.material()?.apply(reqwest::Client::builder().use_rustls_tls())?.build().map(drop).map_err(|_| anyhow!("the certificate and the key do not belong together"))
    }
}

impl CertificateMaterial {
    pub fn apply(&self, mut builder: reqwest::ClientBuilder) -> Result<reqwest::ClientBuilder> {
        if let Some(ca) = &self.ca {
            let authorities = reqwest::Certificate::from_pem_bundle(ca).ok().filter(|list| !list.is_empty()).ok_or_else(|| anyhow!("the certificate authority file holds no PEM certificate"))?;
            for authority in authorities {
                builder = builder.add_root_certificate(authority);
            }
        }
        if let Some(identity) = &self.identity {
            builder = builder.identity(reqwest::Identity::from_pem(identity).map_err(|_| anyhow!("the client certificate or its key is not a PEM file"))?);
        }
        Ok(builder)
    }
}

/// The certificates the user set, for one send.
#[derive(Clone, Default)]
pub struct HostCertificates(Vec<HostCertificate>);

impl HostCertificates {
    pub fn load(data_dir: &Path) -> Result<Self> {
        let path = data_dir.join(LIST_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("couldn't read {}", path.display())),
        };
        let mut list: Vec<HostCertificate> = serde_json::from_str(&text).with_context(|| format!("{} is damaged", path.display()))?;
        let mut protected = Protected::read(data_dir)?;
        for entry in &mut list {
            entry.key_password = protected.passwords.remove(&entry.host).unwrap_or_default();
            entry.allow_agents = protected.agents.contains(&entry.host);
        }
        Ok(Self(list))
    }

    pub fn list(&self) -> &[HostCertificate] {
        &self.0
    }

    /// Adds `entry`, or replaces the one of the same host, once its files can be used.
    pub fn save(data_dir: &Path, mut entry: HostCertificate) -> Result<()> {
        entry.host = normal_host(&entry.host)?;
        entry.check()?;
        let mut all = Self::load(data_dir)?.0;
        all.retain(|known| known.host != entry.host);
        all.push(entry);
        all.sort_by(|a, b| a.host.cmp(&b.host));
        Self::write(data_dir, &all)
    }

    /// The user lets agents present the client certificate of `host`, or no longer.
    pub fn set_allow_agents(data_dir: &Path, host: &str, allow: bool) -> Result<()> {
        let mut all = Self::load(data_dir)?.0;
        let entry = all.iter_mut().find(|known| known.host == host).with_context(|| format!("no certificate for {host}"))?;
        entry.allow_agents = allow;
        Self::write(data_dir, &all)
    }

    pub fn remove(data_dir: &Path, host: &str) -> Result<()> {
        let mut all = Self::load(data_dir)?.0;
        all.retain(|known| known.host != host);
        Self::write(data_dir, &all)
    }

    fn write(data_dir: &Path, all: &[HostCertificate]) -> Result<()> {
        let passwords = all.iter().filter(|c| !c.key_password.is_empty()).map(|c| (c.host.clone(), c.key_password.clone())).collect();
        let agents = all.iter().filter(|c| c.allow_agents).map(|c| c.host.clone()).collect();
        let protected = Protected { passwords, agents };
        std::fs::create_dir_all(data_dir).context("couldn't create the data folder")?;
        write_file_atomic(&data_dir.join(PASSWORD_FILE), &protect(&serde_json::to_vec(&protected)?)?).context("couldn't save the certificate passwords")?;
        write_file_atomic(&data_dir.join(LIST_FILE), &serde_json::to_vec_pretty(all)?).context("couldn't save the certificates")
    }

    /// An entry with the port wins over one for the whole host.
    fn entry_for(&self, url: &Url) -> Option<&HostCertificate> {
        let host = url.host_str().filter(|_| url.scheme() == "https")?;
        let with_port = format!("{host}:{}", url.port_or_known_default().unwrap_or(443));
        self.0.iter().find(|c| c.host == with_port).or_else(|| self.0.iter().find(|c| c.host == host))
    }

    /// The entry whose client certificate `url` would be shown.
    pub(crate) fn client_certificate_for(&self, url: &Url) -> Option<&HostCertificate> {
        self.entry_for(url).filter(|entry| !entry.cert_file.is_empty())
    }

    /// Host and files used for `url`, without the password.
    pub(crate) fn choice_for(&self, url: &str) -> Option<[&str; 4]> {
        let url = Url::parse(url).ok()?;
        self.entry_for(&url).map(|c| [c.host.as_str(), &c.ca_file, &c.cert_file, &c.key_file])
    }

    /// What an agent's request gets: authorities as they are, client certificates only with leave.
    pub(crate) fn for_agents(mut self) -> Self {
        for entry in self.0.iter_mut().filter(|entry| !entry.allow_agents) {
            entry.cert_file.clear();
            entry.key_file.clear();
        }
        self
    }

    /// For one hop.
    pub(crate) fn material_for(&self, url: &Url) -> Result<Option<CertificateMaterial>> {
        let Some(entry) = self.entry_for(url) else { return Ok(None) };
        match entry.material() {
            Ok(material) => Ok(Some(material)),
            Err(error) => bail!("Certificates for {}: {error:#}", entry.host),
        }
    }
}
