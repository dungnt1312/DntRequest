//! The body of a resolved request: bytes in memory, one file, or multipart parts. Files are only
//! named here; `request_file_access` opens them and the sender streams them.

use crate::secret_mask::SecretSet;
use std::borrow::Cow;
use std::path::PathBuf;

/// Files up to this size are read at once and checked for secrets; larger ones are streamed.
pub(crate) const SCANNED_FILE_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct OpenedFile {
    pub path: PathBuf,
    pub len: u64,
    /// The content of a small file.
    pub small: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BodyFileRef {
    /// As written in the request.
    pub path: String,
    pub opened: Option<OpenedFile>,
}

impl BodyFileRef {
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), opened: None }
    }

    pub fn file_name(&self) -> &str {
        self.path.trim().rsplit(['/', '\\']).next().unwrap_or_default()
    }

    fn shown(&self) -> String {
        match &self.opened {
            Some(file) => format!("<file {}, {} bytes>", self.path, file.len),
            None => format!("<file {}>", self.path),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PartContent {
    Text(String),
    File(BodyFileRef),
}

#[derive(Clone, Debug, PartialEq)]
pub struct WirePart {
    pub name: String,
    /// Empty = the part has no `Content-Type`.
    pub content_type: String,
    pub content: PartContent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RequestPayload {
    Bytes(Vec<u8>),
    File(BodyFileRef),
    Multipart { boundary: String, parts: Vec<WirePart> },
}

impl From<Vec<u8>> for RequestPayload {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Bytes(bytes)
    }
}

/// What the sender writes, in order.
pub(crate) enum Segment<'a> {
    Bytes(Cow<'a, [u8]>),
    File(&'a BodyFileRef),
}

/// As browsers do: the three characters that would break the quoted name.
pub(crate) fn quoted(text: &str) -> String {
    text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A")
}

fn part_head(boundary: &str, part: &WirePart) -> String {
    let mut head = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"", quoted(&part.name));
    if let PartContent::File(file) = &part.content {
        head.push_str(&format!("; filename=\"{}\"", quoted(file.file_name())));
    }
    if !part.content_type.is_empty() {
        head.push_str(&format!("\r\nContent-Type: {}", part.content_type));
    }
    head.push_str("\r\n\r\n");
    head
}

impl RequestPayload {
    pub(crate) fn segments(&self) -> Vec<Segment<'_>> {
        match self {
            Self::Bytes(bytes) => vec![Segment::Bytes(Cow::Borrowed(bytes))],
            Self::File(file) => vec![Segment::File(file)],
            Self::Multipart { boundary, parts } => {
                let mut out = Vec::new();
                for part in parts {
                    out.push(Segment::Bytes(part_head(boundary, part).into_bytes().into()));
                    out.push(match &part.content {
                        PartContent::Text(text) => Segment::Bytes(text.as_bytes().into()),
                        PartContent::File(file) => Segment::File(file),
                    });
                    out.push(Segment::Bytes(b"\r\n"[..].into()));
                }
                out.push(Segment::Bytes(format!("--{boundary}--\r\n").into_bytes().into()));
                out
            }
        }
    }

    /// The bytes of a body without files.
    pub fn in_memory(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// Bytes on the wire; a file not opened yet counts as empty.
    pub fn len(&self) -> u64 {
        let size = |segment: Segment| match segment {
            Segment::Bytes(bytes) => bytes.len() as u64,
            Segment::File(file) => file.opened.as_ref().map_or(0, |f| f.len),
        };
        self.segments().into_iter().map(size).sum()
    }

    /// `len` for places that count in memory sizes.
    pub fn size(&self) -> usize {
        usize::try_from(self.len()).unwrap_or(usize::MAX)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The body as text for people and logs; files appear as a note, never with their content.
    pub fn shown_text(&self) -> String {
        let text = |segment: Segment| match segment {
            Segment::Bytes(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Segment::File(file) => file.shown(),
        };
        self.segments().into_iter().map(text).collect()
    }

    /// Paths of the files, as written in the request.
    pub(crate) fn file_paths(&self) -> Vec<&str> {
        self.segments()
            .into_iter()
            .filter_map(|segment| match segment {
                Segment::File(file) => Some(file.path.as_str()),
                Segment::Bytes(_) => None,
            })
            .collect()
    }

    pub(crate) fn files_mut(&mut self) -> Vec<&mut BodyFileRef> {
        match self {
            Self::Bytes(_) => Vec::new(),
            Self::File(file) => vec![file],
            Self::Multipart { parts, .. } => parts
                .iter_mut()
                .filter_map(|part| match &mut part.content {
                    PartContent::File(file) => Some(file),
                    PartContent::Text(_) => None,
                })
                .collect(),
        }
    }

    /// Takes over the file sizes of the same body resolved from other values.
    pub(crate) fn copy_file_sizes(&mut self, from: &Self) {
        let sizes = from.segments().into_iter().filter_map(|segment| match segment {
            Segment::File(file) => Some(file.opened.as_ref().map(|f| OpenedFile { small: None, ..f.clone() })),
            Segment::Bytes(_) => None,
        });
        for (file, opened) in self.files_mut().into_iter().zip(sizes.collect::<Vec<_>>()) {
            file.opened = opened;
        }
    }

    /// Name of a secret in the body, small files included. Huge files are not searched.
    pub(crate) fn find_secret<'a>(&self, secrets: &'a SecretSet) -> Option<&'a str> {
        self.segments().into_iter().find_map(|segment| match segment {
            Segment::Bytes(bytes) => secrets.find(&String::from_utf8_lossy(&bytes)),
            Segment::File(file) => {
                let small = file.opened.as_ref().and_then(|f| f.small.as_ref());
                secrets.find(&file.path).or_else(|| small.and_then(|bytes| secrets.find(&String::from_utf8_lossy(bytes))))
            }
        })
    }

    /// The same body with every secret shown as `{{name}}`.
    pub(crate) fn masked(&self, secrets: &SecretSet) -> Self {
        let file = |file: &BodyFileRef| BodyFileRef { path: secrets.mask(&file.path), opened: file.opened.clone() };
        match self {
            Self::Bytes(bytes) => Self::Bytes(secrets.mask(&String::from_utf8_lossy(bytes)).into_bytes()),
            Self::File(f) => Self::File(file(f)),
            Self::Multipart { boundary, parts } => Self::Multipart {
                boundary: boundary.clone(),
                parts: parts
                    .iter()
                    .map(|part| WirePart {
                        name: secrets.mask(&part.name),
                        content_type: secrets.mask(&part.content_type),
                        content: match &part.content {
                            PartContent::Text(text) => PartContent::Text(secrets.mask(text)),
                            PartContent::File(f) => PartContent::File(file(f)),
                        },
                    })
                    .collect(),
            },
        }
    }
}
