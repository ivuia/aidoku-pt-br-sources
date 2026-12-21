#![no_std]
//! Fonte do MangáDash (https://mangadash.net).
//!
//! - Listas e busca vêm da API JSON `/api/mangas/list`.
//! - Detalhes e capítulos vêm do HTML da obra (`/manga/{id}-{slug}`).
//! - Cada capítulo é um PDF: o `pdf` extrai as imagens das páginas.
//! - Antes do primeiro capítulo da sessão o site pede um Turnstile (ver `turnstile`).
//!
//! Baseado na extensão MangaDash de keiyoushi/extensions-source (Apache-2.0).
extern crate alloc;

use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, HashMap, Listing,
	ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, Source,
	WebLoginHandler,
	alloc::{String, Vec, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		canvas::ImageRef,
		html::{Document, Element},
		net::Request,
		std::parse_date,
	},
	prelude::*,
};
use serde::Deserialize;

mod home;
mod pdf;
mod turnstile;

const BASE_URL: &str = "https://mangadash.net";
const USER_AGENT: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
const TURNSTILE_FORM: &str = "form#chapter-turnstile-form";
const SORTS: [&str; 4] = ["recentes", "populares", "alfabetica", "nota"];

fn get(url: &str) -> Result<Request> {
	Ok(Request::get(url)?
		.header("User-Agent", USER_AGENT)
		.header("Referer", "https://mangadash.net/"))
}

// ---------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ListResponse {
	items: Vec<ListItem>,
	pagination: Pagination,
}

#[derive(Deserialize)]
struct Pagination {
	has_next: bool,
}

#[derive(Deserialize)]
struct ListItem {
	id: i64,
	slug: Option<String>,
	nome: String,
	capa: Option<String>,
	#[serde(rename = "isPlus18", default)]
	is_plus18: bool,
}

impl From<ListItem> for Manga {
	fn from(item: ListItem) -> Self {
		let key = match item.slug.as_deref().filter(|s| !s.is_empty()) {
			Some(slug) => format!("{}-{slug}", item.id),
			None => item.id.to_string(),
		};
		Manga {
			url: Some(format!("{BASE_URL}/manga/{key}")),
			key,
			title: item.nome,
			cover: item
				.capa
				.as_deref()
				.and_then(|c| resolve_url("/static/covers/", c)),
			content_rating: if item.is_plus18 {
				ContentRating::NSFW
			} else {
				ContentRating::Unknown
			},
			..Default::default()
		}
	}
}

/// Dados do leitor, no `script#chapterViewerData` da página do capítulo.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewerData {
	pdf_url: Option<String>,
	pdf_url_fallback: Option<String>,
	#[serde(default)]
	is_user_logged_in: bool,
}

/// Resolve `href` como o navegador faria numa página cujo diretório é `base_dir`
/// (ex.: `../images/x.webp` em `/static/covers/` vira `/static/images/x.webp`).
fn resolve_url(base_dir: &str, href: &str) -> Option<String> {
	let href = href.trim();
	if href.is_empty() {
		return None;
	}
	if href.starts_with("http://") || href.starts_with("https://") {
		return Some(href.into());
	}
	if let Some(rest) = href.strip_prefix("//") {
		return Some(format!("https://{rest}"));
	}
	let joined = if href.starts_with('/') {
		String::from(href)
	} else {
		format!("{base_dir}{href}")
	};
	let mut segments: Vec<&str> = Vec::new();
	for segment in joined.split('/') {
		match segment {
			"" | "." => {}
			".." => {
				segments.pop();
			}
			s => segments.push(s),
		}
	}
	Some(format!("{BASE_URL}/{}", segments.join("/")))
}

// ---------------------------------------------------------------------------
// Fonte
// ---------------------------------------------------------------------------

struct MangaDash;

impl MangaDash {
	fn list(&self, page: i32, params: &[(&str, String)]) -> Result<MangaPageResult> {
		let mut url = format!("{BASE_URL}/api/mangas/list?page={page}");
		for (key, value) in params {
			url.push('&');
			url.push_str(key);
			url.push('=');
			url.push_str(&encode_uri_component(value));
		}
		let response: ListResponse = get(&url)?
			.header("Accept", "application/json")
			.json_owned()?;
		Ok(MangaPageResult {
			entries: response.items.into_iter().map(Manga::from).collect(),
			has_next_page: response.pagination.has_next,
		})
	}

	fn parse_details(&self, html: &Document, manga: &mut Manga) {
		if let Some(title) = html.select_first(".neon-title").and_then(|e| e.text()) {
			manga.title = title.trim().into();
		}
		if let Some(cover) = html
			.select_first(".cover-3d img")
			.and_then(|e| e.attr("src"))
			.and_then(|src| resolve_url("/manga/", &src))
		{
			manga.cover = Some(cover);
		}
		if let Some(author) = html
			.select_first(".manga-tags .tag-author")
			.and_then(|e| e.text())
		{
			manga.authors = Some(vec![author.trim().into()]);
		}
		if let Some(tags) = html.select(".manga-tags a.tag") {
			let tags: Vec<String> = tags
				.filter(|e| !e.has_class("tag-author"))
				.filter_map(|e| e.text())
				.map(|t| t.trim().into())
				.filter(|t: &String| !t.is_empty())
				.collect();
			if !tags.is_empty() {
				manga.tags = Some(tags);
			}
		}
		if let Some(stats) = html.select(".stats-row .stat-item") {
			for stat in stats {
				if stat.attr("title").as_deref() == Some("Status") {
					let value = stat
						.select_first("span")
						.and_then(|e| e.text())
						.unwrap_or_default();
					manga.status = parse_status(&value);
				}
			}
		}

		let mut description = html
			.select_first(".manga-description")
			.and_then(|e| e.text())
			.map(|d| String::from(d.trim()))
			.unwrap_or_default();
		let alt_titles: Vec<String> = html
			.select_first(".alt-title")
			.and_then(|e| e.text())
			.unwrap_or_default()
			.split(" | ")
			.map(|t| String::from(t.trim()))
			.filter(|t| !t.is_empty() && t != "None" && *t != manga.title)
			.collect();
		if !alt_titles.is_empty() {
			if !description.is_empty() {
				description.push_str("\n\n");
			}
			description.push_str("**Títulos alternativos:** ");
			description.push_str(&alt_titles.join(", "));
		}
		if !description.is_empty() {
			manga.description = Some(description);
		}
	}

	fn parse_chapters(&self, html: &Document) -> Vec<Chapter> {
		let Some(rows) = html.select("a.chapter-row") else {
			return Vec::new();
		};
		rows.filter_map(|row| parse_chapter(&row)).collect()
	}

	/// Página do capítulo, passando pelo Turnstile quando o site pede.
	fn chapter_document(&self, url: &str) -> Result<Document> {
		let html = get(url)?.html()?;
		let Some(form) = html.select_first(TURNSTILE_FORM) else {
			return Ok(html);
		};

		let action = form
			.attr("action")
			.and_then(|a| resolve_url("/", &a))
			.unwrap_or_else(|| url.into());
		let csrf = form
			.select_first("input[name=csrf_token]")
			.and_then(|e| e.attr("value"))
			.unwrap_or_default();
		let widget = form
			.select_first(".cf-turnstile")
			.ok_or(error!("Verificação do MangáDash sem o widget do Turnstile"))?;
		let site_key = widget.attr("data-sitekey").unwrap_or_default();
		let token = turnstile::token(url, &site_key, widget.attr("data-action").as_deref())?;

		let body = format!(
			"csrf_token={}&cf-turnstile-response={}",
			encode_uri_component(csrf),
			encode_uri_component(token)
		);
		let verified = Request::post(&action)?
			.header("User-Agent", USER_AGENT)
			.header("Referer", url)
			.header("Origin", BASE_URL)
			.header("Content-Type", "application/x-www-form-urlencoded")
			.body(body.as_bytes())
			.html()?;
		if verified.select_first(TURNSTILE_FORM).is_some() {
			bail!("A verificação do MangáDash não passou. Tente de novo.");
		}
		Ok(verified)
	}

	fn download_pdf(&self, url: &str, referer: &str) -> Result<Vec<u8>> {
		let response = Request::get(url)?
			.header("User-Agent", USER_AGENT)
			.header("Referer", referer)
			.send()?;
		let status = response.status_code();
		if !(200..300).contains(&status) {
			bail!("O servidor do MangáDash devolveu HTTP {status} para o capítulo");
		}
		Ok(response.get_data()?)
	}
}

fn parse_status(text: &str) -> MangaStatus {
	let s = text.trim().to_lowercase();
	if s.contains("lançamento") || s.contains("andamento") {
		MangaStatus::Ongoing
	} else if s.contains("conclu") || s.contains("finaliz") {
		MangaStatus::Completed
	} else if s.contains("hiato") {
		MangaStatus::Hiatus
	} else if s.contains("cancel") {
		MangaStatus::Cancelled
	} else {
		MangaStatus::Unknown
	}
}

fn parse_chapter(row: &Element) -> Option<Chapter> {
	let href = row.attr("href")?;
	let key = href.split(['?', '#']).next()?.to_string();
	if !key.starts_with("/capitulo/") {
		return None;
	}
	let number = row
		.attr("data-chapter-number")
		.and_then(|n| n.trim().replace(',', ".").parse::<f32>().ok());
	let title = row
		.select_first(".chapter-title-group h4")
		.and_then(|e| e.text())
		.map(|t| String::from(t.trim()))
		// "Capítulo 25" só repete o número: o app já mostra.
		.filter(|t| !t.is_empty() && !is_plain_chapter_title(t, number));
	let date_uploaded = row.select("div.chapter-meta-info").and_then(|items| {
		items
			.filter(|item| item.select_first("i.fa-calendar").is_some())
			.find_map(|item| item.text())
			.and_then(|date| parse_date(date.trim(), "dd/MM/yyyy"))
	});
	Some(Chapter {
		url: Some(format!("{BASE_URL}{key}")),
		key,
		title,
		chapter_number: number,
		date_uploaded,
		language: Some("pt-BR".into()),
		..Default::default()
	})
}

fn is_plain_chapter_title(title: &str, number: Option<f32>) -> bool {
	let lower = title.to_lowercase();
	let rest = lower
		.strip_prefix("capítulo")
		.or_else(|| lower.strip_prefix("capitulo"))
		.or_else(|| lower.strip_prefix("cap."))
		.map(str::trim);
	match (rest, number) {
		(Some(rest), Some(n)) => rest.replace(',', ".").parse::<f32>().ok() == Some(n),
		(Some(rest), None) => rest.is_empty(),
		_ => false,
	}
}

impl Source for MangaDash {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let mut params: Vec<(&str, String)> = Vec::new();
		let mut sort = SORTS[0];
		for filter in filters {
			match filter {
				FilterValue::Sort { index, .. } => {
					sort = SORTS.get(index as usize).copied().unwrap_or(SORTS[0]);
				}
				FilterValue::Select { id, value } if !value.is_empty() => match id.as_str() {
					"categoria" => params.push(("categoria", value)),
					"status" => params.push(("status", value)),
					"ano" => params.push(("ano", value)),
					_ => {}
				},
				FilterValue::Check { id, value } if id == "plus18" && value == 1 => {
					params.push(("plus18", "true".into()));
				}
				_ => {}
			}
		}
		if let Some(q) = query.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
			params.push(("q", q.into()));
		}
		params.push(("sort", sort.into()));
		self.list(page, &params)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{BASE_URL}/manga/{}", manga.key);
		let html = get(&url)?.html()?;
		manga.url = Some(url);
		if needs_details {
			self.parse_details(&html, &mut manga);
		}
		if needs_chapters {
			manga.chapters = Some(self.parse_chapters(&html));
		}
		Ok(manga)
	}

	fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let url = format!("{BASE_URL}{}", chapter.key);
		let html = self.chapter_document(&url)?;

		let viewer: ViewerData = html
			.select_first("script#chapterViewerData")
			.and_then(|e| e.data())
			.and_then(|json| serde_json::from_str(&json).ok())
			.ok_or(error!("Dados do capítulo não encontrados"))?;

		let Some(pdf_url) = viewer.pdf_url.filter(|u| !u.is_empty()) else {
			if html.select_first(".adult-content-blocked").is_some() {
				if viewer.is_user_logged_in {
					bail!(
						"Capítulo +18: ative \"Conteúdo Adulto (+18)\" em Perfil > Configurações > Preferências no site."
					);
				}
				bail!("Capítulo +18: entre na sua conta nas configurações da fonte.");
			}
			bail!("Capítulo sem arquivo para leitura");
		};

		// Como o leitor do site: tenta o servidor reserva uma vez se o principal falhar.
		let data = match self.download_pdf(&pdf_url, &url) {
			Ok(data) => data,
			Err(error) => match viewer
				.pdf_url_fallback
				.filter(|f| !f.is_empty() && *f != pdf_url)
			{
				Some(fallback) => self.download_pdf(&fallback, &url)?,
				None => return Err(error),
			},
		};

		let images = pdf::extract_images(&data).map_err(|e| error!("PDF do capítulo: {e}"))?;
		Ok(images
			.into_iter()
			.map(|image| Page {
				content: PageContent::image(ImageRef::new(&image.into_bytes())),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for MangaDash {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let sort = SORTS
			.iter()
			.find(|s| **s == listing.id)
			.copied()
			.unwrap_or(SORTS[0]);
		self.list(page, &[("sort", sort.into())])
	}
}

impl DeepLinkHandler for MangaDash {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		let path = url
			.strip_prefix(BASE_URL)
			.or_else(|| url.strip_prefix("https://www.mangadash.net"))
			.unwrap_or_default();
		let path = path.split(['?', '#']).next().unwrap_or_default();
		let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
		Ok(match segments.as_slice() {
			["manga", key, ..] => Some(DeepLinkResult::Manga { key: (*key).into() }),
			["capitulo", manga_key, number, ..] => Some(DeepLinkResult::Chapter {
				manga_key: (*manga_key).into(),
				key: format!("/capitulo/{manga_key}/{number}"),
			}),
			_ => None,
		})
	}
}

impl WebLoginHandler for MangaDash {
	/// Chamado quando os cookies do login mudam: confere se o site reconhece a sessão.
	fn handle_web_login(&self, _key: String, cookies: HashMap<String, String>) -> Result<bool> {
		if cookies.is_empty() {
			return Ok(false);
		}
		let cookie = cookies
			.iter()
			.map(|(k, v)| format!("{k}={v}"))
			.collect::<Vec<_>>()
			.join("; ");
		let response = get(BASE_URL)?.header("Cookie", &cookie).send()?;
		if response.status_code() != 200 {
			return Ok(false);
		}
		// Sem sessão a página traz o link de login; com sessão, não.
		Ok(!response.get_string()?.contains("href=\"/auth/login"))
	}
}

register_source!(
	MangaDash,
	Home,
	ListingProvider,
	DeepLinkHandler,
	WebLoginHandler
);

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn resolves_cover_paths() {
		assert_eq!(
			resolve_url("/static/covers/", "../images/covers/x_capa.webp").as_deref(),
			Some("https://mangadash.net/static/images/covers/x_capa.webp")
		);
		assert_eq!(
			resolve_url("/static/covers/", "https://s4.anilist.co/a.jpg").as_deref(),
			Some("https://s4.anilist.co/a.jpg")
		);
	}

	#[aidoku_test]
	fn deep_links() {
		let link = |url: &str| MangaDash.handle_deep_link(url.into()).unwrap();
		assert_eq!(
			link("https://mangadash.net/manga/35-jujutsu-kaisen-modulo"),
			Some(DeepLinkResult::Manga {
				key: "35-jujutsu-kaisen-modulo".into()
			})
		);
		assert_eq!(
			link("https://mangadash.net/capitulo/35-jujutsu-kaisen-modulo/25"),
			Some(DeepLinkResult::Chapter {
				manga_key: "35-jujutsu-kaisen-modulo".into(),
				key: "/capitulo/35-jujutsu-kaisen-modulo/25".into()
			})
		);
	}
}
