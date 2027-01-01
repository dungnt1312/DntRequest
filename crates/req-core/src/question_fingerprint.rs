//! What a question is about, as one hash: two questions with the same one ask for the same thing. It holds more than the
//! user is shown, since a body or a script can change while its size and name stay.

use crate::dynamic_values::is_dynamic;
use crate::request_payload::Segment;
use crate::send_gateway::Job;
use crate::send_gateway_guard::Filled;
use sha2::{Digest, Sha256};

/// Of all `parts`, each with its length, so that none can pass for a piece of another.
pub(crate) fn fingerprint(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Of one send: the request with all it inherits, the visible values it is filled with, its hooks and its files. Of a
/// secret only the name counts: the user may give it another value in between. Made up values differ every time.
pub(crate) fn fingerprint_of_send(job: &Job, filled: &Filled) -> String {
    let doc = serde_json::to_string(job.doc).unwrap_or_default();
    let mut variables = String::new();
    for variable in job.scope.variables.iter().filter(|v| !is_dynamic(v.key.trim())) {
        let value = if variable.secret { None } else { Some(&variable.value) };
        variables.push_str(&format!("{:?}\n", (&variable.key, variable.secret, variable.enabled, value)));
    }
    let hooks = format!("{:?}{:?}", job.target.hooks.before, job.target.hooks.after);
    let mut files: Vec<u8> = Vec::new();
    for segment in filled.real.body.iter().flat_map(|body| body.segments()) {
        let Segment::File(file) = segment else { continue };
        files.extend(file.path.as_bytes());
        let Some(opened) = &file.opened else { continue };
        files.extend(opened.len.to_le_bytes());
        match &opened.small {
            Some(content) => files.extend(content),
            // Too large to read twice.
            None => files.extend(format!("{:?}", std::fs::metadata(&opened.path).and_then(|meta| meta.modified()).ok()).into_bytes()),
        }
    }
    fingerprint(&[doc.as_bytes(), variables.as_bytes(), hooks.as_bytes(), &files])
}

#[cfg(test)]
mod tests {
    use super::fingerprint;

    #[test]
    fn a_part_cannot_pass_for_a_piece_of_another() {
        assert_eq!(fingerprint(&[b"ab", b"c"]), fingerprint(&[b"ab", b"c"]));
        assert_ne!(fingerprint(&[b"ab", b"c"]), fingerprint(&[b"a", b"bc"]));
        assert_eq!(fingerprint(&[]).len(), 64);
    }
}
