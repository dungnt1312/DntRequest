//! The data folder is decided in one place, and agents hear nothing of profiles. Both are read off the sources.

use std::path::{Path, PathBuf};

fn sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() { walk(&path, found) } else if path.extension().is_some_and(|e| e == "rs") { found.push(path) }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    ["req-core/src", "req-app/src"].iter().for_each(|dir| walk(&crates.join(dir), &mut files));
    let code = |path: &Path| std::fs::read_to_string(path).unwrap().lines().filter(|line| !line.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    files.iter().map(|path| (path.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/"), code(path))).collect()
}

#[test]
fn only_one_file_knows_where_the_data_is() {
    let known = ["\"APPDATA\"", "\"LOCALAPPDATA\"", "var_os(\"REQ_STUDIO_DATA_DIR\")", "\"ReqStudio\"", "\"ReqStudio-profiles\"", "data_local_dir", "config_dir()"];
    let hits: Vec<_> = sources().into_iter().filter(|(_, code)| known.iter().any(|word| code.contains(word))).map(|(name, _)| name).collect();
    assert_eq!(hits, ["req-core/src/data_root.rs"]);
}

#[test]
fn no_code_of_the_agents_names_a_profile() {
    let agents = ["api_tool", "mcp_server", "mcp_call", "mcp_hub", "agent_", "llm_chat", "chat_", "action_"];
    let words = ["profile_registry", "profile_store", "profile_instance", "data_root", "crate::profiles", "ProfileKey"];
    let of_agents = |name: &str| agents.iter().any(|start| name.rsplit('/').next().unwrap().starts_with(start)) || name.contains("chat_sidebar/");
    let hits: Vec<_> = sources().into_iter().filter(|(name, code)| of_agents(name) && words.iter().any(|word| code.contains(word))).map(|(name, _)| name).collect();
    assert!(hits.is_empty(), "{hits:?}");
    let tools = req_core::api_tool_registry::default_registry();
    let offered = tools.definitions().to_string().to_lowercase();
    assert!(!offered.contains("profile"), "a tool speaks of profiles");
}