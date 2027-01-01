//! "Create sample collection" of the welcome screen: two requests against httpbin.org and one
//! environment with a non-secret `base_url`.

use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_settings::CollectionSettings;
use crate::environment_store::{EnvVar, Environment};
use crate::item_path::ItemPath;
use crate::request_model::{KeyValue, RequestBody, RequestDoc};
use crate::workspace_store::Workspace;
use anyhow::Result;

const ENVIRONMENT: &str = "dev";

/// Creates the collection under a free name and returns the request to open first.
pub fn create_sample_collection(ws: &Workspace) -> Result<ItemPath> {
    let mut name = "Sample".to_string();
    let mut n = 2;
    while ws.exists(&ItemPath::parse(&name)?) {
        name = format!("Sample {n}");
        n += 1;
    }
    let get = RequestDoc {
        url: "{{base_url}}/get".into(),
        params: vec![KeyValue { description: "Page number".into(), ..KeyValue::new("page", "1") }],
        headers: vec![KeyValue::new("Accept", "application/json")],
        docs: "# List things\n\nA first `GET`. Press **Send**.".into(),
        ..RequestDoc::default()
    };
    let post = RequestDoc {
        method: "POST".into(),
        url: "{{base_url}}/post".into(),
        body: RequestBody::Raw { content_type: "application/json".into(), text: "{\n  \"name\": \"Ada\"\n}".into() },
        ..RequestDoc::default()
    };
    let first = ItemPath::parse(&format!("{name}/List things"))?;
    ws.write_request(&first, &get)?;
    ws.write_request(&ItemPath::parse(&format!("{name}/Create thing"))?, &post)?;
    let mut base_url = EnvVar::new("base_url", "https://httpbin.org");
    base_url.secret = false;
    let environment = Environment { name: ENVIRONMENT.into(), variables: vec![base_url], production: false, policy: Default::default() };
    CollectionEnvironments::open(ws, &name)?.save(&environment)?;
    let mut settings = CollectionSettings::load_or_create(ws, &name)?;
    settings.default_environment = Some(ENVIRONMENT.into());
    settings.save(ws, &name)?;
    Ok(first)
}
