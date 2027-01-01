//! What may be shown, logged or given to an agent of a hook run: the same facts with every secret replaced.

use crate::hook_engine_types::HookOutcome;
use crate::secret_mask::SecretSet;

/// Stands for a signature or a hash, as `{{name}}` stands for a secret.
pub(crate) const DERIVED: &str = "made by a hook";

/// Longer error texts are cut, after masking.
const MAX_ERROR: usize = 2048;

pub(crate) struct HookReport {
    /// All lines as one text, so that a secret printed over several lines is found too.
    pub console: String,
    pub console_cut: bool,
    pub error: Option<String>,
    pub set: Vec<String>,
    pub sent: Vec<String>,
}

impl HookOutcome {
    /// `known` with everything this run made from it. The gateway masks the request, the log row and the answer of
    /// the send with it.
    pub fn secrets_of_run(&self, known: &SecretSet) -> SecretSet {
        let mut secrets = known.clone();
        secrets.add_hex_copies();
        secrets.add_all(self.derived.iter().map(|value| (DERIVED, value.as_str())));
        secrets
    }

    pub fn report(&self, known: &SecretSet) -> HookReport {
        let secrets = self.secrets_of_run(known);
        let all = |texts: &[String]| texts.iter().map(|text| secrets.mask(text)).collect();
        HookReport {
            console: secrets.mask(&self.console.join("\n")),
            console_cut: self.console_cut,
            error: self.error.as_ref().map(|error| secrets.mask_capped(&error.to_string(), MAX_ERROR).0),
            set: all(&self.set),
            sent: all(&self.sent),
        }
    }
}
