//! Verificação Cloudflare Turnstile que o MangaDash pede antes do primeiro capítulo
//! de cada sessão.
//!
//! Carrega o widget oficial do Turnstile num WebView do app, com a origem do site, e
//! espera a Cloudflare liberar o token. O WebView do Aidoku não aparece para o
//! usuário: quando a Cloudflare exige interação, a verificação não passa e a fonte
//! pede para abrir o capítulo no navegador do app.
//!
//! Mesma abordagem do `getTurnstileToken` de keiyoushi/extensions-source (Apache-2.0).
use aidoku::{
	Result,
	alloc::{String, format},
	imports::{js::WebView, std::sleep},
	prelude::*,
};

/// Segundos de espera pelo token.
const TIMEOUT_SECONDS: i32 = 30;

const MANUAL_HINT: &str = "O MangáDash pediu uma verificação de segurança que precisa de interação. \
	Abra o capítulo no navegador do app, conclua a verificação e tente de novo.";

/// Gera um token Turnstile para `page_url` com a `site_key` e a `action` do formulário do site.
pub fn token(page_url: &str, site_key: &str, action: Option<&str>) -> Result<String> {
	if !is_safe(site_key) || !action.is_none_or(is_safe) {
		bail!("Verificação do MangáDash com parâmetros inesperados");
	}
	let action = action
		.map(|a| format!("action: '{a}',"))
		.unwrap_or_default();

	let html = format!(
		r#"<!DOCTYPE html>
<html>
<head><meta name="viewport" content="width=device-width, initial-scale=1"></head>
<body>
<div id="challenge"></div>
<script>
window.__aidokuTurnstile = 'pending';
function onTurnstileLoad() {{
	try {{
		turnstile.render('#challenge', {{
			sitekey: '{site_key}',
			{action}
			callback: function (t) {{ window.__aidokuTurnstile = 'token:' + t; }},
			'before-interactive-callback': function () {{ window.__aidokuTurnstile = 'interactive'; }},
			'error-callback': function (e) {{ window.__aidokuTurnstile = 'error:' + e; }},
			'expired-callback': function () {{ window.__aidokuTurnstile = 'error:expired'; }},
			'timeout-callback': function () {{ window.__aidokuTurnstile = 'error:timeout'; }},
		}});
	}} catch (e) {{
		window.__aidokuTurnstile = 'error:' + e;
	}}
}}
</script>
<script src="https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit&onload=onTurnstileLoad"
	onerror="window.__aidokuTurnstile = 'error:script'"></script>
</body>
</html>"#
	);

	let view = WebView::new();
	view.load_html_blocking(&html, Some(page_url))
		.map_err(|_| error!("Não foi possível iniciar a verificação do MangáDash"))?;

	for _ in 0..TIMEOUT_SECONDS {
		let state = view
			.eval("window.__aidokuTurnstile ?? 'pending'")
			.unwrap_or_default();
		if let Some(token) = state.strip_prefix("token:") {
			return Ok(token.into());
		}
		if state.starts_with("error:") {
			bail!("{MANUAL_HINT} ({state})");
		}
		sleep(1);
	}
	bail!("{MANUAL_HINT}")
}

/// A chave e a ação entram no script: aceita só o que esses campos costumam ter.
fn is_safe(value: &str) -> bool {
	!value.is_empty()
		&& value
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}
