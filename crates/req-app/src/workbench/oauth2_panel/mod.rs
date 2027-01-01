//! OAuth 2 of one environment, shown in the Auth section: where the token comes from (kept in the
//! vault, not in the request), its state, and the buttons to get, renew and forget it. The browser
//! is opened by the click on "Sign in" and by nothing else.

mod view;

use super::Workbench;
use super::request_tab::{AuthKind, Section};
use crate::design_tokens::tokens;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::InputState;
use gpui_kit::*;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::oauth2_flow::OAuthScope;
use req_core::oauth2_settings::{ACCESS_TOKEN, OAuthGrant, OAuthSettings, forget_tokens};
use req_core::request_model::AuthConfig;
use req_core::trusted_collection_store::TrustedCollection;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct OAuthPanel {
    scope: OAuthScope,
    grant: OAuthGrant,
    authorization_url: Entity<InputState>,
    token_url: Entity<InputState>,
    client_id: Entity<InputState>,
    client_secret: Entity<InputState>,
    scopes: Entity<InputState>,
    has_token: bool,
    can_refresh: bool,
    expires_at_ms: Option<u64>,
    /// Set while a token is on its way; the flag gives up.
    running: Option<Arc<AtomicBool>>,
    error: Option<String>,
}

impl Drop for OAuthPanel {
    fn drop(&mut self) {
        if let Some(cancel) = &self.running {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl OAuthPanel {
    fn new(scope: OAuthScope, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (settings, error) = match TrustedCollection::open(&scope.workspace, &scope.collection) {
            Ok(trusted) => (trusted.oauth(&scope.environment), None),
            Err(err) => (OAuthSettings::default(), Some(format!("{err:#}"))),
        };
        let mut input = |text: &str, placeholder: &'static str, masked: bool| {
            let text = text.to_string();
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder).masked(masked);
                state.set_value(text, window, cx);
                state
            })
        };
        let mut this = Self {
            grant: settings.grant,
            authorization_url: input(&settings.authorization_url, "https://login.example.com/oauth2/authorize", false),
            token_url: input(&settings.token_url, "https://login.example.com/oauth2/token", false),
            client_id: input(&settings.client_id, "Client ID", false),
            client_secret: input(&settings.client_secret, "Empty for a public client", true),
            scopes: input(&settings.scopes, "Separated by spaces", false),
            has_token: false,
            can_refresh: false,
            expires_at_ms: None,
            running: None,
            error,
            scope,
        };
        this.read_state();
        this
    }

    fn read_state(&mut self) {
        let state = (|| {
            let settings = TrustedCollection::open(&self.scope.workspace, &self.scope.collection)?.oauth(&self.scope.environment);
            let env = CollectionEnvironments::open(&self.scope.workspace, &self.scope.collection)?.load(&self.scope.environment)?;
            anyhow::Ok((env.variables.iter().any(|v| v.key.trim() == ACCESS_TOKEN && !v.value.is_empty()), settings))
        })();
        match state {
            Ok((has_token, settings)) => (self.has_token, self.can_refresh, self.expires_at_ms) = (has_token, settings.can_refresh(), settings.expires_at_ms()),
            Err(err) => self.error = Some(format!("{err:#}")),
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let (authorization_url, token_url, client_id, client_secret, scopes) = (text(&self.authorization_url), text(&self.token_url), text(&self.client_id), text(&self.client_secret), text(&self.scopes));
        let result = TrustedCollection::open(&self.scope.workspace, &self.scope.collection).and_then(|mut trusted| {
            let mut settings = trusted.oauth(&self.scope.environment);
            (settings.grant, settings.authorization_url, settings.token_url) = (self.grant, authorization_url, token_url);
            (settings.client_id, settings.client_secret, settings.scopes) = (client_id, client_secret, scopes);
            trusted.set_oauth(&self.scope.environment, settings)
        });
        self.error = result.err().map(|err| format!("{err:#}"));
        self.read_state();
        cx.notify();
        self.error.is_none()
    }

    fn run(&mut self, work: impl FnOnce(Arc<AtomicBool>) -> anyhow::Result<()> + Send + 'static, cx: &mut Context<Self>) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.running = Some(cancel.clone());
        self.error = None;
        cx.notify();
        let task = cx.background_spawn({
            let cancel = cancel.clone();
            async move { work(cancel) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                this.running = None;
                match result {
                    Ok(()) => ui_toast::show(Toast::success(format!("Token stored for environment {}", this.scope.environment)), cx),
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                this.read_state();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The user's click: the only place that opens the sign-in page.
    fn get_token(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || !self.save(cx) {
            return;
        }
        let scope = self.scope.clone();
        if self.grant == OAuthGrant::ClientCredentials {
            return self.run(move |cancel| scope.client_credentials(cancel), cx);
        }
        match scope.start_sign_in() {
            Ok(sign_in) => {
                cx.open_url(&sign_in.url);
                self.run(move |cancel| sign_in.finish(cancel), cx);
            }
            Err(err) => {
                self.error = Some(format!("{err:#}"));
                cx.notify();
            }
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.running.is_none() && self.save(cx) {
            let scope = self.scope.clone();
            self.run(move |cancel| scope.refresh(cancel), cx);
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.running.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    fn forget(&mut self, cx: &mut Context<Self>) {
        self.error = forget_tokens(&self.scope.workspace, &self.scope.collection, &self.scope.environment).err().map(|err| format!("{err:#}"));
        self.read_state();
        cx.notify();
    }
}

/// The panel for what is on screen, with the environment it was made for.
pub(crate) struct ShownOAuth {
    collection: String,
    environment: String,
    panel: Entity<OAuthPanel>,
}

impl Workbench {
    /// Collection and environment whose token the active tab uses, while its Auth section shows it.
    fn oauth_in_view(&self) -> Option<(String, Option<String>)> {
        let tab = self.active_tab().filter(|t| t.section == Section::Auth)?;
        let inherited = self.vars.inherited.auth.as_ref().is_some_and(|auth| auth.value == AuthConfig::Oauth2);
        let used = tab.auth_kind == AuthKind::Oauth2 || (tab.auth_kind == AuthKind::Inherit && inherited);
        let path = tab.path.as_ref().filter(|p| used && p.parent().is_some())?;
        Some((path.collection().to_string(), self.selected_environment(path.collection())))
    }

    /// Before drawing: the panel follows the active tab and its environment.
    pub(super) fn follow_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.oauth_in_view().and_then(|(collection, environment)| Some((collection, environment?)));
        let Some((collection, environment)) = wanted else {
            // A sign-in that waits for the browser goes on while another tab is in front.
            if self.oauth.as_ref().is_some_and(|shown| shown.panel.read(cx).running.is_none()) {
                self.oauth = None;
            }
            return;
        };
        if self.oauth.as_ref().is_some_and(|shown| shown.collection == collection && shown.environment == environment) {
            return;
        }
        let Some(workspace) = self.workspace.clone() else { return };
        let mut scope = OAuthScope::new(workspace, &*collection, &*environment);
        scope.log = crate::request_log_service::handle(cx).log();
        let panel = cx.new(|cx| OAuthPanel::new(scope, window, cx));
        self.oauth = Some(ShownOAuth { collection, environment, panel });
    }

    pub(super) fn render_oauth(&self, cx: &App) -> Div {
        match (&self.oauth, self.oauth_in_view()) {
            (Some(shown), Some((_, Some(_)))) => div().child(shown.panel.clone()),
            (_, Some((_, None))) => div().text_color(tokens(cx).text_secondary).child("Choose an environment first: the token and how it is obtained belong to it."),
            _ => div().text_color(tokens(cx).text_secondary).child("Save the request in a collection first: the token belongs to one of its environments."),
        }
    }
}
