#![no_std]
//! Fonte da Novel Mania (https://novelmania.com.br), de light novels e
//! webnovels em português.
//!
//! - Listas, busca, detalhes e capítulos vêm da API JSON em `/api`, a mesma
//!   que o site usa.
//! - O texto do capítulo vem do HTML da página do capítulo (a API do capítulo
//!   só responde ao próprio site) e é convertido em Markdown (ver `markdown`).
extern crate alloc;

use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, Listing, ListingProvider,
	Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, Source,
	alloc::{String, Vec, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::net::Request,
	prelude::*,
};
use serde::Deserialize;

mod home;
mod markdown;

const BASE_URL: &str = "https://novelmania.com.br";
const API_URL: &str = "https://novelmania.com.br/api";
const USER_AGENT: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
/// Máximo que a API devolve por página, tanto de novels quanto de capítulos.
const PAGE_SIZE: u32 = 50;
/// Ordens do filtro, na mesma ordem do `filters.json`.
const SORTS: [&str; 4] = [
	"title_asc",
	"chapters_count_desc",
	"views_count_desc",
	"created_at_desc",
];

fn get(url: &str) -> Result<Request> {
	Ok(Request::get(url)?
		.header("User-Agent", USER_AGENT)
		.header("Referer", "https://novelmania.com.br/"))
}

fn api(path: &str) -> Result<Request> {
	Ok(get(&format!("{API_URL}{path}"))?.header("Accept", "application/json"))
}

// ---------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Response<T> {
	data: T,
	meta: Option<Meta>,
}

#[derive(Deserialize)]
struct Meta {
	page: u32,
	pages: u32,
}

impl Meta {
	fn has_next(&self) -> bool {
		self.page < self.pages
	}
}

#[derive(Deserialize, Default)]
struct Cover {
	original: Option<String>,
	large: Option<String>,
	small: Option<String>,
}

#[derive(Deserialize)]
struct Category {
	name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Novel {
	title: String,
	slug: String,
	#[serde(default)]
	cover: Cover,
	status: Option<String>,
	author: Option<String>,
	#[serde(default)]
	adult_content: bool,
	category: Option<Category>,
	// Só nos detalhes:
	synopsis: Option<String>,
	#[serde(default)]
	categories: Vec<Category>,
	#[serde(default)]
	alternative_titles: Vec<String>,
	kind: Option<String>,
	nationality: Option<String>,
}

#[derive(Deserialize)]
struct LatestChapter {
	novel: Novel,
	chapter: Option<ApiChapter>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiChapter {
	title: String,
	slug: String,
	published_at: Option<String>,
	unity: Option<Unity>,
	#[serde(default)]
	translators: Vec<Person>,
}

#[derive(Deserialize)]
struct Unity {
	name: Option<String>,
}

#[derive(Deserialize)]
struct Person {
	username: Option<String>,
}

fn parse_status(status: &str) -> MangaStatus {
	match status.trim().to_lowercase().as_str() {
		"ativo" => MangaStatus::Ongoing,
		"completo" => MangaStatus::Completed,
		"pausado" | "parado" => MangaStatus::Hiatus,
		"cancelado" => MangaStatus::Cancelled,
		_ => MangaStatus::Unknown,
	}
}

impl Novel {
	fn tags(&self) -> Vec<String> {
		let mut tags: Vec<String> = Vec::new();
		for name in self
			.category
			.iter()
			.chain(self.categories.iter())
			.map(|c| c.name.trim())
		{
			if !name.is_empty() && !tags.iter().any(|t| t == name) {
				tags.push(name.into());
			}
		}
		tags
	}

	fn content_rating(&self, tags: &[String]) -> ContentRating {
		if self.adult_content || tags.iter().any(|t| t == "Erótico") {
			ContentRating::NSFW
		} else if tags.iter().any(|t| t == "Ecchi" || t == "Adulto") {
			ContentRating::Suggestive
		} else {
			ContentRating::Safe
		}
	}

	fn into_manga(self) -> Manga {
		let tags = self.tags();
		let content_rating = self.content_rating(&tags);
		let cover = self
			.cover
			.large
			.or(self.cover.original)
			.or(self.cover.small);

		let mut parts: Vec<String> = Vec::new();
		if let Some(synopsis) = self
			.synopsis
			.as_deref()
			.map(markdown::html_to_markdown)
			.filter(|d| !d.is_empty())
		{
			parts.push(synopsis);
		}
		let extra: Vec<String> = [
			("Tipo", self.kind.as_deref()),
			("Origem", self.nationality.as_deref()),
		]
		.into_iter()
		.filter_map(|(label, value)| {
			value
				.map(str::trim)
				.filter(|v| !v.is_empty())
				.map(|v| format!("**{label}:** {v}"))
		})
		.chain(
			Some(self.alternative_titles.join(", "))
				.filter(|t| !t.is_empty())
				.map(|t| format!("**Outros títulos:** {t}")),
		)
		.collect();
		if !extra.is_empty() {
			parts.push(extra.join("  \n"));
		}
		let description = Some(parts.join("\n\n")).filter(|d| !d.is_empty());

		Manga {
			url: Some(format!("{BASE_URL}/novels/{}", self.slug)),
			key: self.slug,
			title: self.title.trim().into(),
			cover,
			authors: self
				.author
				.map(|a| a.trim().to_string())
				.filter(|a| !a.is_empty())
				.map(|a| vec![a]),
			description,
			status: self.status.as_deref().map(parse_status).unwrap_or_default(),
			content_rating,
			tags: Some(tags).filter(|t| !t.is_empty()),
			..Default::default()
		}
	}
}

/// Lê datas ISO 8601 como `2026-11-01T12:52:24.766-03:00` (em segundos
/// desde 1970). O `parse_date` do app não aceita o fuso com dois-pontos.
fn parse_iso_date(text: &str) -> Option<i64> {
	let text = text.trim();
	let num = |range: core::ops::Range<usize>| -> Option<i64> {
		let part = text.get(range)?;
		if part.bytes().all(|b| b.is_ascii_digit()) {
			part.parse().ok()
		} else {
			None
		}
	};
	let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
	let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);

	// Fuso: "Z", "+hh:mm" ou "-hh:mm", depois dos segundos e da fração.
	let tail = text.get(19..)?;
	let tail = tail.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
	let offset = match tail.chars().next() {
		None | Some('Z') => 0,
		Some(sign @ ('+' | '-')) => {
			let digits: String = tail[1..].chars().filter(char::is_ascii_digit).collect();
			let hours: i64 = digits.get(0..2)?.parse().ok()?;
			let minutes: i64 = digits.get(2..4).and_then(|m| m.parse().ok()).unwrap_or(0);
			let seconds = hours * 3600 + minutes * 60;
			if sign == '-' { -seconds } else { seconds }
		}
		_ => return None,
	};

	// Dias desde 1970-01-01 (algoritmo "days from civil" de Howard Hinnant).
	let y = if month <= 2 { year - 1 } else { year };
	let era = y.div_euclid(400);
	let yoe = y - era * 400;
	let mp = (month + 9) % 12;
	let doy = (153 * mp + 2) / 5 + day - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	let days = era * 146_097 + doe - 719_468;

	Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// Número depois de "Capítulo"/"Cap." no título, como em "Capítulo 51: Título".
fn chapter_number(title: &str) -> Option<f32> {
	let lower = title.to_lowercase();
	let start = ["capítulo", "capitulo", "cap."]
		.iter()
		.find_map(|w| lower.find(w).map(|i| i + w.len()))?;
	let rest = lower[start..].trim_start_matches([' ', '.', '#', '\u{a0}']);
	let number: String = rest
		.chars()
		.take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
		.collect();
	number
		.trim_end_matches(['.', ','])
		.replace(',', ".")
		.parse()
		.ok()
}

/// Primeiro número do nome do volume, como em "Livro 13" ou "Volume 4".
fn volume_number(name: &str) -> Option<f32> {
	let digits: String = name
		.chars()
		.skip_while(|c| !c.is_ascii_digit())
		.take_while(|c| c.is_ascii_digit())
		.collect();
	digits.parse().ok()
}

/// Título sem o "Capítulo N:" do começo, que o app já mostra pelo número.
fn chapter_title(title: &str) -> Option<String> {
	let trimmed = title.trim();
	let lower = trimmed.to_lowercase();
	let rest = if lower.starts_with("capítulo") || lower.starts_with("capitulo") {
		let after_word = trimmed
			.char_indices()
			.find(|(_, c)| c.is_whitespace() || c.is_ascii_digit())
			.map(|(i, _)| &trimmed[i..])
			.unwrap_or_default();
		after_word
			.trim_start()
			.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ',')
			.trim_start_matches([' ', ':', '-', '–', '—'])
	} else {
		trimmed
	};
	Some(rest.trim().to_string()).filter(|t| !t.is_empty())
}

impl ApiChapter {
	fn into_chapter(self, novel: &str) -> Chapter {
		let date = self.published_at.as_deref().and_then(parse_iso_date);
		let scanlators: Vec<String> = self
			.translators
			.into_iter()
			.filter_map(|t| t.username)
			.filter(|u| !u.trim().is_empty())
			.collect();
		Chapter {
			url: Some(format!("{BASE_URL}/novels/{novel}/capitulos/{}", self.slug)),
			chapter_number: chapter_number(&self.title),
			volume_number: self
				.unity
				.and_then(|u| u.name)
				.as_deref()
				.and_then(volume_number),
			title: chapter_title(&self.title),
			key: self.slug,
			date_uploaded: date,
			scanlators: Some(scanlators).filter(|s| !s.is_empty()),
			..Default::default()
		}
	}
}

// ---------------------------------------------------------------------------
// Fonte
// ---------------------------------------------------------------------------

struct NovelMania;

impl NovelMania {
	fn search(&self, page: i32, params: &[(&str, String)]) -> Result<MangaPageResult> {
		let mut url = format!("/novels?page={page}&items={PAGE_SIZE}");
		for (key, value) in params {
			url.push('&');
			url.push_str(key);
			url.push('=');
			url.push_str(&encode_uri_component(value));
		}
		let response: Response<Vec<Novel>> = api(&url)?.json_owned()?;
		Ok(MangaPageResult {
			has_next_page: response.meta.is_some_and(|m| m.has_next()),
			entries: response.data.into_iter().map(Novel::into_manga).collect(),
		})
	}

	fn latest(&self) -> Result<MangaPageResult> {
		let response: Response<Vec<LatestChapter>> =
			api(&format!("/chapters/latest?limit={PAGE_SIZE}"))?.json_owned()?;
		let mut entries: Vec<Manga> = Vec::new();
		for item in response.data {
			if !entries.iter().any(|m| m.key == item.novel.slug) {
				entries.push(item.novel.into_manga());
			}
		}
		// A API não pagina essa lista.
		Ok(MangaPageResult {
			entries,
			has_next_page: false,
		})
	}

	fn chapters(&self, novel: &str) -> Result<Vec<Chapter>> {
		let path = |page: u32| {
			format!(
				"/novels/{}/chapters?page={page}&items={PAGE_SIZE}&sort=desc",
				encode_uri_component(novel)
			)
		};
		let first: Response<Vec<ApiChapter>> = api(&path(1))?.json_owned()?;
		let pages = first.meta.as_ref().map(|m| m.pages).unwrap_or(1);
		let mut chapters: Vec<Chapter> = first
			.data
			.into_iter()
			.map(|c| c.into_chapter(novel))
			.collect();

		// Novels longas passam de 2000 capítulos (40+ páginas): busca as páginas
		// restantes em lotes, em paralelo.
		let rest: Vec<u32> = (2..=pages).collect();
		for batch in rest.chunks(8) {
			let requests = batch
				.iter()
				.map(|page| api(&path(*page)))
				.collect::<Result<Vec<_>>>()?;
			for response in Request::send_all(requests) {
				let page: Response<Vec<ApiChapter>> = response?.get_json_owned()?;
				chapters.extend(page.data.into_iter().map(|c| c.into_chapter(novel)));
			}
		}
		Ok(chapters)
	}
}

impl Source for NovelMania {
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
		let mut sort = SORTS[3];
		for filter in filters {
			match filter {
				FilterValue::Sort { index, .. } => {
					sort = SORTS.get(index as usize).copied().unwrap_or(SORTS[3]);
				}
				FilterValue::MultiSelect { id, included, .. } => {
					let key = match id.as_str() {
						"categories" => "categories[]",
						"statuses" => "statuses[]",
						"nationalities" => "nationalities[]",
						_ => continue,
					};
					params.extend(included.into_iter().map(|v| (key, v)));
				}
				_ => {}
			}
		}
		if let Some(q) = query.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
			params.push(("q", q.into()));
		}
		params.push(("sort", sort.into()));
		self.search(page, &params)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		if needs_details {
			let response: Response<Novel> =
				api(&format!("/novels/{}", encode_uri_component(&manga.key)))?.json_owned()?;
			let chapters = manga.chapters.take();
			manga = response.data.into_manga();
			manga.chapters = chapters;
		}
		if needs_chapters {
			manga.chapters = Some(self.chapters(&manga.key)?);
		}
		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let url = chapter.url.unwrap_or_else(|| {
			format!("{BASE_URL}/novels/{}/capitulos/{}", manga.key, chapter.key)
		});
		let html = get(&url)?.html()?;
		let body = html
			.select_first(".rich-text-content")
			.and_then(|e| e.html())
			.ok_or(error!("Não foi possível encontrar o texto do capítulo."))?;
		let text = markdown::html_to_markdown(&body);
		if text.is_empty() {
			bail!("O capítulo está vazio.");
		}
		Ok(vec![Page {
			content: PageContent::Text(text),
			..Default::default()
		}])
	}
}

impl ListingProvider for NovelMania {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"atualizadas" => self.latest(),
			"populares" => self.search(page, &[("sort", SORTS[2].into())]),
			_ => self.search(page, &[("sort", SORTS[3].into())]),
		}
	}
}

impl DeepLinkHandler for NovelMania {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		let path = url
			.strip_prefix(BASE_URL)
			.or_else(|| url.strip_prefix("https://www.novelmania.com.br"))
			.unwrap_or_default();
		let path = path.split(['?', '#']).next().unwrap_or_default();
		let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
		Ok(match segments.as_slice() {
			["novels", novel, "capitulos", chapter, ..] => Some(DeepLinkResult::Chapter {
				manga_key: (*novel).into(),
				key: (*chapter).into(),
			}),
			["novels", novel, ..] => Some(DeepLinkResult::Manga {
				key: (*novel).into(),
			}),
			_ => None,
		})
	}
}

register_source!(NovelMania, Home, ListingProvider, DeepLinkHandler);

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn chapter_numbers() {
		assert_eq!(
			chapter_number("Capítulo 51: Entrando no Estádio (1)"),
			Some(51.0)
		);
		assert_eq!(chapter_number("✠ Capítulo 01 - O princípio ✠"), Some(1.0));
		assert_eq!(chapter_number("Cap. 12.5"), Some(12.5));
		assert_eq!(chapter_number("Prólogo"), None);
		assert_eq!(volume_number("Livro 13"), Some(13.0));
		assert_eq!(volume_number("WebNovel"), None);
	}

	#[aidoku_test]
	fn iso_dates() {
		// Conferido com `date -d "2026-11-01T12:52:24.766-03:00" +%s`.
		assert_eq!(
			parse_iso_date("2026-11-01T12:52:24.766-03:00"),
			Some(1_793_548_344)
		);
		assert_eq!(parse_iso_date("1970-01-01T00:00:00Z"), Some(0));
		assert_eq!(
			parse_iso_date("2018-12-25T22:28:00.000-02:00"),
			Some(1_545_784_080)
		);
		assert_eq!(parse_iso_date("ontem"), None);
	}

	#[aidoku_test]
	fn chapter_titles() {
		assert_eq!(
			chapter_title("Capítulo 51: Entrando no Estádio (1)").as_deref(),
			Some("Entrando no Estádio (1)")
		);
		assert_eq!(chapter_title("Capítulo 2049").as_deref(), None);
		assert_eq!(chapter_title("Posfácio").as_deref(), Some("Posfácio"));
	}

	#[aidoku_test]
	fn deep_links() {
		let link = |url: &str| NovelMania.handle_deep_link(url.into()).unwrap();
		assert_eq!(
			link("https://novelmania.com.br/novels/metamorfose"),
			Some(DeepLinkResult::Manga {
				key: "metamorfose".into()
			})
		);
		assert_eq!(
			link("https://novelmania.com.br/novels/metamorfose/capitulos/volume-1-prologo?x=1"),
			Some(DeepLinkResult::Chapter {
				manga_key: "metamorfose".into(),
				key: "volume-1-prologo".into()
			})
		);
		assert_eq!(link("https://novelmania.com.br/noticias"), None);
	}

	#[aidoku_test]
	fn status() {
		assert_eq!(parse_status("Ativo"), MangaStatus::Ongoing);
		assert_eq!(parse_status("Completo"), MangaStatus::Completed);
		assert_eq!(parse_status("Parado"), MangaStatus::Hiatus);
	}
}
