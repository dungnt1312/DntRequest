//! Where a request goes, for the user to read: with what it inherits and the visible variables of one
//! environment filled in. Secrets stay `{{name}}`. For questions and lists only; the gateway works out the
//! real address by itself.

use crate::action_summary::SummaryPlace;
use crate::agent_environment_choice::unnamed_environment;
use crate::approvals_inbox_captures::has_store;
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_settings::CollectionSettings;
use crate::environment_store::Environment;
use crate::folder_settings::Inherited;
use crate::item_path::ItemPath;
use crate::request_model::RequestDoc;
use crate::resolved_url_preview::preview_url;
use crate::send_record_request::vars_with_names;
use crate::shown_text::host_remark;
use crate::variable_substitution::{VarMap, substitute};
use crate::workspace_store::Workspace;
use anyhow::Result;
use reqwest::Url;

pub(crate) struct AddressScope {
    pub inherited: Inherited,
    visible: VarMap,
}

/// The default environment of the collection; `None` when it has none or it is gone.
pub(crate) fn default_environment_of(ws: &Workspace, collection: &str) -> Result<Option<Environment>> {
    // Without `collection.json` there is no store, and opening one would make the file.
    if !has_store(ws, collection)? {
        return Ok(None);
    }
    let name = CollectionSettings::load_or_create(ws, collection)?.default_environment;
    Ok(name.and_then(|name| CollectionEnvironments::open(ws, collection).ok()?.load(&name).ok()))
}

/// The folder `path` is in, or the nearest one above it that is there.
fn existing_folder(ws: &Workspace, path: &ItemPath) -> Option<ItemPath> {
    let mut folder = path.parent();
    while folder.as_ref().is_some_and(|folder| !ws.root().join(folder.as_str()).is_dir()) {
        folder = folder.and_then(|folder| folder.parent());
    }
    folder
}

impl AddressScope {
    pub fn new(inherited: Inherited, environment: Option<&Environment>) -> Self {
        let visible = vars_with_names(&inherited.scope(environment), |name| format!("{{{{{name}}}}}"));
        Self { inherited, visible }
    }

    /// `with` the named environment, else the default one of the collection.
    pub fn of(ws: &Workspace, path: &ItemPath, environment: Option<&str>) -> Result<Self> {
        let default = match (environment, existing_folder(ws, path)) {
            (None, Some(inside)) => default_environment_of(ws, inside.collection())?.map(|default| default.name),
            _ => None,
        };
        Self::with(ws, path, environment.or(default.as_deref()))
    }

    /// For a request at `path`, whose folder need not exist yet. `environment`: `None` = without one.
    pub fn with(ws: &Workspace, path: &ItemPath, environment: Option<&str>) -> Result<Self> {
        let Some(inside) = existing_folder(ws, path) else { return Ok(Self::new(Inherited::default(), None)) };
        let environment = match environment {
            Some(name) if has_store(ws, inside.collection())? => CollectionEnvironments::open(ws, inside.collection())?.load(name).ok(),
            _ => None,
        };
        Ok(Self::new(Inherited::load(ws, Some(&inside))?, environment.as_ref()))
    }

    /// For a request an agent writes: with the environment its calls use when they name none. What cannot be
    /// decided or read fills nothing in; the names stay visible.
    pub fn of_agent(place: SummaryPlace, path: &ItemPath) -> Self {
        let environment = existing_folder(place.ws, path).and_then(|inside| unnamed_environment(place.ws, place.environments, inside.collection()).ok()?);
        Self::with(place.ws, path, environment.as_deref()).unwrap_or_else(|_| Self::new(Default::default(), None))
    }

    /// The whole address of a request as saved.
    pub fn address(&self, doc: &RequestDoc) -> String {
        preview_url(&self.inherited.apply(doc), &self.visible)
    }

    pub fn filled(&self, text: &str) -> String {
        substitute(text, &self.visible)
    }
}

/// Scheme, host and port of an address: what decides who gets the request. A user name in front of the
/// host is left out, since `https://api.test@other.test` goes to `other.test`.
pub(crate) fn origin(address: &str) -> String {
    let address = address.trim();
    if !address.contains("{{")
        && let Ok(url) = Url::parse(address)
        && let Some(host) = url.host_str()
    {
        let port = url.port().map_or_else(String::new, |port| format!(":{port}"));
        return format!("{}://{host}{port}", url.scheme());
    }
    let (scheme, rest) = address.split_once("://").map_or(("", address), |(scheme, rest)| (scheme, rest));
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    // As the wire has it, also when only the path has a name left in it.
    let parsed = Url::parse(&format!("http://{host}")).ok().filter(|_| !host.contains("{{") && !host.is_empty()).and_then(|url| Some(format!("{}{}", url.host_str()?, url.port().map_or_else(String::new, |port| format!(":{port}")))));
    let host = parsed.as_deref().unwrap_or(host);
    if scheme.is_empty() { host.to_string() } else { format!("{scheme}://{host}") }
}

/// `origin` for the user to read, with a remark when the host was typed in letters that are not on the wire.
pub(crate) fn named_origin(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    format!("{}{}", origin(address), host_remark(host).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::origin;

    #[test]
    fn the_origin_is_where_the_request_really_goes() {
        let cases = [
            ("https://api.test/v1?x=1", "https://api.test"),
            ("https://api.test@other.test:8443/v1", "https://other.test:8443"),
            ("https://{{user}}@other.test/v1", "https://other.test"),
            ("https://other.test\\@api.test/{{id}}", "https://other.test"),
            ("{{base}}/v1", "{{base}}"),
            ("https://\u{430}pi.test/{{id}}", "https://xn--pi-6kc.test"),
            ("", ""),
        ];
        for (address, wanted) in cases {
            assert_eq!(origin(address), wanted, "{address}");
        }
    }
}
