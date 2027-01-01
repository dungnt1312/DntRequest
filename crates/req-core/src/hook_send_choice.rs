//! Which request `send` of a hook means, and what of it is sent. For the user and for agents that is the file as it is now:
//! the user is there, or is asked. A run nobody watches sends what its approval covers and nothing else.

use crate::caller_policy::Caller;
use crate::folder_settings::Inherited;
use crate::hook_engine_types::HookReply;
use crate::hook_gateway_host::GatewayHost;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::request_model::RequestDoc;

const NO_REQUEST: &str = "there is no such request in this collection. Write its path as in the tree, without the collection: auth/login";
pub(crate) const NOT_IN_RUN: &str = "Denied: a hook wants to send a request that is not part of the approved run";
const EDITED: &str = "Denied: this request, its folder settings, files or destination changed since the run was approved";

pub(crate) struct Chosen {
    pub path: ItemPath,
    pub doc: RequestDoc,
    /// `None` = read now.
    pub inherited: Option<Inherited>,
    /// Why it is not sent.
    pub refusal: Option<&'static str>,
}

impl GatewayHost<'_> {
    pub(crate) fn choose(&mut self, collection: &str, path: &str) -> HookReply<Chosen> {
        let unattended = self.caller == Caller::Schedule;
        let planned = || {
            let wanted = ItemPath::parse(&format!("{collection}/{path}")).ok()?;
            self.ctx.run.as_ref()?.approved_request(&wanted)
        };
        if let Some(planned) = planned().filter(|_| unattended) {
            let refusal = (!planned.is_as_approved(self.ctx, self.record.environment.as_deref())).then_some(EDITED);
            return Ok(Chosen { path: planned.path.clone(), doc: planned.doc.clone(), inherited: Some(planned.inherited.clone()), refusal });
        }
        let Some(found) = self.find(collection, path) else {
            self.trail.now.unknown.push(path.to_string());
            if unattended {
                self.trail.now.leave_out("a request that is not in this collection was not sent".into());
            }
            return Err(NO_REQUEST.to_string().into());
        };
        if unattended {
            // Only for the row in the log.
            let doc = self.ctx.workspace.read_request(&found).unwrap_or_default();
            return Ok(Chosen { path: found, doc, inherited: None, refusal: Some(NOT_IN_RUN) });
        }
        let doc = self.ctx.definitions.as_ref().unwrap_or(&self.ctx.workspace).read_request(&found).map_err(|_| "the request cannot be read".to_string())?;
        Ok(Chosen { path: found, doc, inherited: None, refusal: None })
    }

    /// Among the listed requests, so neither a link nor a path that leaves the collection leads anywhere.
    fn find(&self, collection: &str, path: &str) -> Option<ItemPath> {
        let wanted = ItemPath::parse(&format!("{collection}/{path}")).ok()?;
        let listed = self.ctx.definitions.as_ref().unwrap_or(&self.ctx.workspace).request_paths_in(&ItemPath::parse(collection).ok()?).ok()?;
        listed.iter().find(|path| **path == wanted).or_else(|| listed.iter().find(|path| same_name(path.as_str(), wanted.as_str()))).cloned()
    }
}
