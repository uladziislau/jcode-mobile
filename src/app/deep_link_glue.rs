//! Glue between `ios_ext` and the app: deep links open sessions, and the
//! Live Activity mirrors whichever session is busy.

use futures::StreamExt;
use gpui::{AppContext, Context};
use jcode_mobile_core::{CredentialStore, SessionState};

use super::MobileApp;
use crate::ios_ext::{self, DeepLink};

#[cfg(test)]
mod tests {
    use super::*;
    use jcode_mobile_core::ConnectionPhase;
    use crate::app::{init, lifecycle_coverage::fixture_app};
    use gpui::TestAppContext;

    #[test]
    fn offline_parser_fixtures_do_not_install_global_url_channels() {
        for (url, expected) in [
            ("jcode://new/", Some(DeepLink::NewSession { prompt: None })),
            (
                "jcode://ask?text=%20hello+%E2%9C%93%20&unused=x",
                Some(DeepLink::NewSession {
                    prompt: Some("hello ✓".into()),
                }),
            ),
            (
                "jcode://new?text=%20%20",
                Some(DeepLink::NewSession { prompt: None }),
            ),
            (
                "jcode://new?text=literal%ZZ%",
                Some(DeepLink::NewSession {
                    prompt: Some("literal%ZZ%".into()),
                }),
            ),
            (
                "jcode://session/fixture%2Done/",
                Some(DeepLink::OpenSession {
                    session_id: "fixture-one".into(),
                }),
            ),
            ("jcode://session/", None),
            ("https://fixture.invalid/session/one", None),
            ("jcode://unknown", None),
        ] {
            assert_eq!(ios_ext::parse(url), expected, "{url}");
        }
    }

    #[gpui::test]
    fn cold_signed_out_links_never_queue_prompts_or_create_tabs(cx: &mut TestAppContext) {
        cx.update(init);
        let (view, cx) = cx.add_window_view(fixture_app);
        view.update(cx, |app, cx| {
            app.sign_out(cx);
            let tab = app.active_tab;
            for url in [
                "jcode://new?text=not-authorized",
                "jcode://draft?text=not-authorized",
                "jcode://session/unknown",
                "jcode://new",
            ] {
                app.on_deep_link(ios_ext::parse(url).unwrap(), cx);
                assert_eq!(app.active_tab, tab);
                assert_eq!(app.tab_order, vec![tab]);
                assert!(app.auto_send.is_none());
                assert!(app.connection.is_none());
            }
        });
    }

    #[gpui::test]
    fn shared_draft_route_never_sends_on_connection_and_preserves_other_tab(cx: &mut TestAppContext) {
        cx.update(init);
        let (view, cx) = cx.add_window_view(fixture_app);
        view.update(cx, |app, cx| {
            let original = app.active_tab;
            app.composer.update(cx, |input, cx| input.set_text("Unrelated draft", cx));
            app.auto_send = Some("original pending request".into());
            let shared = " Shared text ✓\nhttps://example.invalid/?q=a&b=c ";
            let link = ios_ext::parse("jcode://draft?text=%20Shared+text+%E2%9C%93%0Ahttps%3A%2F%2Fexample.invalid%2F%3Fq%3Da%26b%3Dc%20").unwrap();
            app.on_deep_link(link, cx);
            let draft_tab = app.active_tab;
            assert_ne!(draft_tab, original);
            assert_eq!(app.composer.read(cx).text(), shared);
            assert!(app.auto_send.is_none() && app.connection.is_none());
            app.session.phase = ConnectionPhase::Connected;
            app.session.session_id = Some("draft-only-fixture".into());
            app.flush_pending_send(cx);
            assert!(app.session.transcript.is_empty(), "connection must not submit shared content");
            assert_eq!(app.composer.read(cx).text(), shared);
            app.focus_tab(original, cx);
            assert_eq!(app.composer.read(cx).text(), "Unrelated draft");
            assert_eq!(app.auto_send.as_deref(), Some("original pending request"));
            app.focus_tab(draft_tab, cx);
            assert!(app.auto_send.is_none());
            assert_eq!(app.composer.read(cx).text(), shared);
            // Legacy user-invoked new/ask links retain their existing contract.
            app.on_deep_link(ios_ext::parse("jcode://new?text=explicit+request").unwrap(), cx);
            assert_eq!(app.auto_send.as_deref(), Some("explicit request"));
        });
    }

    #[gpui::test]
    fn warm_links_reuse_active_and_parked_sessions_and_replace_pending_prompt(
        cx: &mut TestAppContext,
    ) {
        cx.update(init);
        let (view, cx) = cx.add_window_view(fixture_app);
        view.update(cx, |app, cx| {
            let first = app.active_tab;
            app.session.session_id = Some("fixture-one".into());
            app.composer
                .update(cx, |input, cx| input.set_text("saved original", cx));
            app.on_deep_link(ios_ext::parse("jcode://session/fixture-one").unwrap(), cx);
            assert_eq!(app.active_tab, first);
            assert!(app.parked.is_empty());
            app.on_deep_link(
                ios_ext::parse("jcode://ask?text=queued+prompt").unwrap(),
                cx,
            );
            let second = app.active_tab;
            assert_ne!(second, first);
            assert_eq!(app.auto_send.as_deref(), Some("queued prompt"));
            assert!(app.composer.read(cx).text().is_empty());
            assert!(
                app.connection.is_none(),
                "offline dispatch never starts a connection"
            );
            app.on_deep_link(ios_ext::parse("jcode://new").unwrap(), cx);
            assert!(
                app.auto_send.is_none(),
                "plain new must not inherit a previous prompt"
            );
            app.on_deep_link(ios_ext::parse("jcode://session/fixture-one").unwrap(), cx);
            assert_eq!(app.active_tab, first);
            assert_eq!(app.composer.read(cx).text(), "saved original");
            let count = app.tab_order.len();
            app.on_deep_link(ios_ext::parse("jcode://session/fixture-one").unwrap(), cx);
            assert_eq!(
                app.tab_order.len(),
                count,
                "warm repeated links must not duplicate tabs"
            );
            app.on_deep_link(ios_ext::parse("jcode://session/not-open").unwrap(), cx);
            assert_eq!(app.tab_order.len(), count + 1);
            assert!(app.connection.is_none());
        });
    }
}

impl MobileApp {
    pub(super) fn install_deep_links(&mut self, cx: &mut Context<Self>) {
        let mut rx = ios_ext::install();
        cx.spawn(async move |this, cx| {
            while let Some(link) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.on_deep_link(link, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn on_deep_link(&mut self, link: DeepLink, cx: &mut Context<Self>) {
        // External share contents and requested prompts can contain secrets.
        log::info!("deep link: {}", match &link {
            DeepLink::OpenSession { .. } => "session",
            DeepLink::NewSession { .. } => "new",
            DeepLink::NewDraft { .. } => "draft",
            DeepLink::Pair { .. } => "pair",
        });
        match link {
            DeepLink::Pair { payload } => {
                self.pair_gateway(payload, cx);
            }
            DeepLink::OpenSession { session_id } => self.open_external_session(session_id, None, cx),
            DeepLink::NewDraft { text } => {
                if self.account.is_none() { return; }
                self.new_tab(cx);
                // A share must never become a request merely by connecting.
                // Keep the original/parked tab's draft untouched.
                self.auto_send = None;
                self.composer.update(cx, |input, cx| input.set_text(text, cx));
                cx.notify();
            }
            DeepLink::NewSession { prompt } => {
                if self.account.is_none() {
                    return;
                }
                self.new_tab(cx);
                // A plain new-session link must not inherit a previous prompt.
                // pump sends it once the new session connects.
                self.auto_send = prompt;
            }
        }
    }

    #[cfg(any(test, target_os = "android"))]
    pub(super) fn turn_keepalive_busy(&self) -> bool {
        !self.offline && self.account.is_some()
            && (self.session.is_processing || self.parked.iter().any(|p| p.session.is_processing))
    }

    pub(super) fn sync_turn_keepalive(&self) {
        #[cfg(target_os = "android")]
        crate::notify::keep_alive(self.turn_keepalive_busy());
    }

    fn pair_gateway(&mut self, payload: jcode_mobile_core::PairPayload, cx: &mut Context<Self>) {
        let gateway = payload.gateway;
        let code = payload.code;
        let task = cx.background_spawn(async move {
            let response = jcode_mobile_core::gateway::pair(
                &gateway,
                &code,
                &jcode_mobile_core::credentials::device_id(),
                "iPhone",
            )
            .map_err(|e| e.to_string())?;
            let credential = jcode_mobile_core::ServerCredential {
                host: gateway.host.clone(),
                port: gateway.port,
                token: response.token,
                server_name: response.server_name,
                server_version: response.server_version,
                paired_at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
                working_dir: response.working_dir,
            };
            jcode_mobile_core::FileCredentialStore::default_location().save(credential.clone());
            Ok::<_, String>(credential)
        });
        cx.spawn(async move |this, cx| {
            match task.await {
                Ok(credential) => {
                    let _ = this.update(cx, |this, cx| {
                        this.account = None;
                        this.session = SessionState::default();
                        this.sign_in_error = None;
                        this.start_local_connection(credential, cx);
                        cx.notify();
                    });
                }
                Err(error) => {
                    log::warn!("gateway pairing failed: {error}");
                    let _ = this.update(cx, |this, cx| {
                        this.sign_in_error = Some(error);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Show every agent on the account in the single Live Activity: the
    /// Worker's account-wide view, corrected by this app's open tabs.
    pub(super) fn sync_live_activity(&self) {
        // This runs for both active and parked connection batches. Account-wide
        // discovery rows are never evidence that this process owns a busy turn.
        self.sync_turn_keepalive();
        let local: Vec<_> = std::iter::once(&self.session)
            .chain(self.parked.iter().map(|p| &p.session))
            .filter_map(ios_ext::local_agent)
            .collect();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or_default();
        let merged = jcode_mobile_core::agents::merge(self.agents_status.as_ref(), &local, now);
        ios_ext::sync_live(&merged);
    }
}
