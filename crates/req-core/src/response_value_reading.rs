//! Takes the numbers of value panels out of an answer at the moment it is logged. The text a
//! panel picks is compared with everything that is hidden from that answer (secrets, captured values,
//! OAuth tokens, cookies) before it becomes a number; what matches leaves only the note "hidden".

use crate::caller_policy::Caller;
use crate::dashboard_panel_store::value_panels_of;
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_name};
use crate::project_ref::ProjectKey;
use crate::request_destination::Destination;
use crate::request_model::RequestDoc;
use crate::response_value_rule::{Answer, ValueRule, ValueSource, number_of};
use crate::response_values::ResponseValues;
use crate::secret_guess_guard::{HitSecret, note_candidate};
use crate::secret_mask::SecretSet;
use crate::send_gateway::Job;
use crate::send_record::MaskedSendRecord;

/// From this many digits on a JSON number may have been rounded, so that a secret in it is not seen.
const EXACT_DIGITS: usize = 15;

/// What is collected: panels that differ only in how they draw it share the values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetricKey {
    pub project: ProjectKey,
    /// Lower case.
    pub request: String,
    /// Lower case; empty = any.
    pub environment: String,
    pub source: ValueSource,
    pub path: String,
}

/// Request, environment, source and path as a `MetricKey` has them.
pub(crate) fn metric_parts(request: &str, environment: Option<&str>, rule: &ValueRule) -> (String, String, ValueSource, String) {
    let path = rule.path.trim();
    let path = if rule.source == ValueSource::Header { path.to_ascii_lowercase() } else { path.to_string() };
    (fold(request), fold(environment.unwrap_or_default()), rule.source, path)
}

impl MetricKey {
    pub(crate) fn new(project: ProjectKey, request: &str, environment: Option<&str>, rule: &ValueRule) -> Self {
        let (request, environment, source, path) = metric_parts(request, environment, rule);
        Self { project, request, environment, source, path }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    Number(f64),
    /// No value there, or not a number.
    Missing,
    /// It is or holds a secret.
    Hidden,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetricReading {
    pub metric: MetricKey,
    pub reading: Reading,
}

fn digits(text: &str) -> usize {
    text.bytes().filter(u8::is_ascii_digit).count()
}

/// `whole` = the text the value stands in, as the server wrote it.
pub(crate) fn judge(text: &str, whole: &str, mask: &SecretSet) -> Reading {
    if mask.find(text).is_some() {
        return Reading::Hidden;
    }
    let Some(number) = number_of(text) else { return Reading::Missing };
    // `4.8e5` is stored, and shown, as 480000.
    let plain = number.to_string();
    let rounded = digits(text).max(digits(&plain)) >= EXACT_DIGITS && mask.find_in_number(whole).is_some();
    if rounded || mask.find(&plain).is_some() || mask.find_equal_number(number).is_some() { Reading::Hidden } else { Reading::Number(number) }
}

/// One reading per metric of the request. `mask` holds everything hidden from this answer;
/// `withheld` = nobody may see it.
pub(crate) fn read_values(job: &Job, response: &ResponseValues, mask: &SecretSet, record: &mut MaskedSendRecord, withheld: bool) {
    let Some(path) = record.item_path.as_deref().filter(|_| job.ctx.log.is_some()).and_then(|path| ItemPath::parse(path).ok()) else { return };
    // What stands in the user's own editor is the user's. Others may send a version that is not the saved one,
    // for example a chat its staged one.
    let sent = Some(job.doc).filter(|_| job.caller != Caller::User);
    let destination = |sent: &RequestDoc| Destination::of(sent, &job.target.inherited, job.scope, record.environment.as_deref());
    let project = ProjectKey::of(&job.ctx.workspace);
    for (panel, rule) in value_panels_of(&job.ctx.workspace, &path, sent, destination) {
        let applies = panel.environment.as_deref().is_none_or(|wanted| record.environment.as_deref().is_some_and(|sent| same_name(wanted, sent)));
        let metric = MetricKey::new(project.clone(), path.as_str(), panel.environment.as_deref(), &rule);
        if !applies || record.values.iter().any(|v| v.metric == metric) {
            continue;
        }
        let reading = if withheld { Reading::Hidden } else { read(job, response, mask, &rule) };
        record.values.push(MetricReading { metric, reading });
    }
}

fn read(job: &Job, response: &ResponseValues, mask: &SecretSet, rule: &ValueRule) -> Reading {
    let headers = &response.response.headers;
    let json = if rule.source == ValueSource::Body { response.json().ok() } else { None };
    let Ok(text) = rule.pick(&Answer { json, headers }) else { return Reading::Missing };
    let whole = if rule.source == ValueSource::Body { response.text().unwrap_or_default() } else { text.as_str() };
    let reading = judge(&text, whole, mask);
    // The masked answer does not show this match, so "hidden" would tell an agent that its guess was right.
    if reading == Reading::Hidden
        && job.caller.is_agent()
        && mask.find(whole).is_none()
        && let Some(name) = number_of(&text).and_then(|number| mask.find(&number.to_string()).or_else(|| mask.find_equal_number(number)))
    {
        // It locks the agent's tools after a few; this value stays hidden either way.
        let _ = note_candidate(&job.ctx.workspace, job.caller, HitSecret::of(mask, name, None), &text);
    }
    reading
}
