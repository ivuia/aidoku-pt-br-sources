use crate::{
	Params,
	helpers::{
		absolute_url, image_url, parse_chapter_number, parse_date_text, parse_status, request,
		slug_from_url, strip_chapter_prefix, ts_reader_images,
	},
};
use aidoku::{
	AidokuError, Chapter, DeepLinkResult, FilterValue, Listing, Manga, MangaPageResult, Page,
	PageContent, Result,
	alloc::{String, Vec, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::html::{Document, Element},
	prelude::*,
};

/// Comportamento de uma fonte MangaThemesia. Todos os métodos têm implementação
/// padrão; sobrescreva apenas o que for diferente no site.
pub trait Impl {
	fn new() -> Self;

	fn params(&self) -> Params;

	// -----------------------------------------------------------------------
	// URLs
	// -----------------------------------------------------------------------

	fn manga_url(&self, params: &Params, slug: &str) -> String {
		format!("{}/{}/{}/", params.base_url, params.source_path, slug)
	}

	fn search_url(&self, params: &Params, query: &str, page: i32) -> String {
		let page_path = if page > 1 {
			format!("/page/{}", page)
		} else {
			String::new()
		};
		format!(
			"{}{}/?s={}",
			params.base_url,
			page_path,
			encode_uri_component(query)
		)
	}

	/// Lista de todas as obras numa ordem do tema (`update`, `popular`, `latest`, `title`).
	fn list_url(&self, params: &Params, order: &str, page: i32) -> String {
		format!(
			"{}/{}/?order={}&page={}",
			params.base_url, params.source_path, order, page
		)
	}

	/// Ordem usada por cada listing declarado no `source.json`.
	fn listing_order(&self, listing_id: &str) -> &'static str {
		match listing_id {
			"popular" => "popular",
			"new" => "latest",
			"alphabet" => "title",
			_ => "update",
		}
	}

	// -----------------------------------------------------------------------
	// Listas
	// -----------------------------------------------------------------------

	/// Cards das listas e da busca (`.listupd .bs`).
	fn parse_manga_list(&self, params: &Params, html: &Document) -> Vec<Manga> {
		let mut entries: Vec<Manga> = Vec::new();
		let Some(cards) = html.select(".listupd .bs") else {
			return entries;
		};
		for card in cards {
			let Some(href) = card.select_first(".bsx a").and_then(|e| e.attr("href")) else {
				continue;
			};
			let slug = slug_from_url(&href);
			if slug.is_empty() || entries.iter().any(|m| m.key == slug) {
				continue;
			}
			let title = card
				.select_first(".bigor .tt")
				.and_then(|e| e.text())
				.or_else(|| card.select_first(".bsx a").and_then(|e| e.attr("title")))
				.map(|t| t.trim().to_string())
				.unwrap_or_default();
			let manga_type = card
				.select_first(".limit .typename, .limit .novelabel, .limit .type")
				.and_then(|e| e.text())
				.map(|t| t.trim().to_string())
				.unwrap_or_default();
			// O card só mostra o status quando a obra terminou; o resto vem dos detalhes.
			let status = card
				.select_first(".limit .status")
				.and_then(|e| e.text())
				.map(|s| parse_status(&s))
				.unwrap_or_default();
			entries.push(Manga {
				url: Some(self.manga_url_with_type(params, &slug, &manga_type)),
				cover: card
					.select_first(".limit img")
					.and_then(|e| image_url(params, &e)),
				key: slug,
				title,
				status,
				..Default::default()
			});
		}
		entries
	}

	/// URL da obra com o tipo (`?type=Novel`): o `get_page_list` usa para saber
	/// se a obra é novel antes de abrir o capítulo.
	fn manga_url_with_type(&self, params: &Params, slug: &str, manga_type: &str) -> String {
		let url = self.manga_url(params, slug);
		if manga_type.is_empty() {
			url
		} else {
			format!("{}?type={}", url, encode_uri_component(manga_type))
		}
	}

	fn has_next_page(&self, _params: &Params, html: &Document) -> bool {
		html.select_first(".hpage a.r, .pagination a.next, a.next.page-numbers")
			.is_some()
	}

	fn fetch_manga_list(&self, params: &Params, url: &str, page: i32) -> Result<MangaPageResult> {
		let html = match request(params, url)?.html() {
			Ok(html) => html,
			// Depois da última página alguns sites respondem 404: fim da lista.
			Err(_) if page > 1 => {
				return Ok(MangaPageResult {
					entries: Vec::new(),
					has_next_page: false,
				});
			}
			Err(e) => return Err(e.into()),
		};
		let entries = self.parse_manga_list(params, &html);
		let has_next_page = !entries.is_empty() && self.has_next_page(params, &html);
		Ok(MangaPageResult {
			entries,
			has_next_page,
		})
	}

	fn get_search_manga_list(
		&self,
		params: &Params,
		query: Option<String>,
		page: i32,
		_filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let url = match query.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
			Some(q) => self.search_url(params, q, page),
			// Busca vazia: todas as obras, das atualizadas mais recentemente.
			None => self.list_url(params, "update", page),
		};
		self.fetch_manga_list(params, &url, page)
	}

	fn get_manga_list(
		&self,
		params: &Params,
		listing: Listing,
		page: i32,
	) -> Result<MangaPageResult> {
		let url = self.list_url(params, self.listing_order(&listing.id), page);
		self.fetch_manga_list(params, &url, page)
	}

	// -----------------------------------------------------------------------
	// Detalhes
	// -----------------------------------------------------------------------

	/// Valor de um item do quadro de informações (`.tsinfo .imptdt`), procurado
	/// pelos rótulos em inglês ou português (ex.: `["Type", "Tipo"]`).
	fn info_value(&self, html: &Document, labels: &[&str]) -> Option<String> {
		let items = html.select(".tsinfo .imptdt, .fmed")?;
		for item in items {
			let text = item.text().unwrap_or_default();
			let label = text.trim().to_lowercase();
			if labels.iter().any(|l| label.starts_with(&l.to_lowercase())) {
				let value = item
					.select_first("i, a, span")
					.and_then(|e| e.text())
					.map(|v| v.trim().to_string())
					.filter(|v| !v.is_empty() && v != "-");
				if value.is_some() {
					return value;
				}
			}
		}
		None
	}

	/// Tipo da obra (Mangá, Manhwa, Novel...).
	fn parse_manga_type(&self, html: &Document) -> Option<String> {
		self.info_value(html, &["Type", "Tipo"])
	}

	fn parse_details(&self, params: &Params, html: &Document, manga: &mut Manga) {
		if let Some(title) = html.select_first("h1.entry-title").and_then(|e| e.text()) {
			manga.title = title.trim().into();
		}
		if let Some(cover) = html
			.select_first("div.thumb img")
			.and_then(|e| image_url(params, &e))
		{
			manga.cover = Some(cover);
		}
		if let Some(desc) = html
			.select_first("div[itemprop=\"description\"], .entry-content-single")
			.and_then(|e| e.text())
			.map(|d| d.trim().to_string())
			.filter(|d| !d.is_empty())
		{
			manga.description = Some(desc);
		}
		if let Some(status) = self.info_value(html, &["Status"]) {
			manga.status = parse_status(&status);
		}
		let names = |value: Option<String>| {
			value
				.map(|v| {
					v.split(',')
						.map(|n| n.trim().to_string())
						.filter(|n| !n.is_empty())
						.collect::<Vec<_>>()
				})
				.filter(|v| !v.is_empty())
		};
		if let Some(authors) = names(self.info_value(html, &["Author", "Autor"])) {
			manga.authors = Some(authors);
		}
		if let Some(artists) = names(self.info_value(html, &["Artist", "Artista"])) {
			manga.artists = Some(artists);
		}
		if let Some(genres) = html.select("span.mgen a") {
			let tags: Vec<String> = genres
				.filter_map(|e| e.text())
				.map(|t| t.trim().to_string())
				.filter(|t| !t.is_empty())
				.collect();
			if !tags.is_empty() {
				manga.tags = Some(tags);
			}
		}
	}

	// -----------------------------------------------------------------------
	// Capítulos
	// -----------------------------------------------------------------------

	/// Volume, número e título a partir do texto do capítulo (`span.chapternum`).
	/// `None` pula o capítulo.
	fn parse_chapter_text(&self, text: &str) -> Option<(Option<f32>, Option<f32>, Option<String>)> {
		let text = strip_chapter_prefix(text);
		if text.is_empty() {
			return None;
		}
		let lower = text.to_lowercase();
		let volume = crate::helpers::number_after(&lower, "vol.");
		let number = parse_chapter_number(text);
		// "Capítulo 12" só repete o número; o app já mostra. Outros textos viram título.
		let plain = lower
			.trim_start_matches(|c: char| c.is_alphabetic() || c == '.' || c == ' ')
			.chars()
			.all(|c| c.is_ascii_digit() || c == '.' || c == ',');
		let title = if plain { None } else { Some(text.to_string()) };
		Some((volume, number, title))
	}

	/// Capítulos extras gerados a partir de um capítulo do site. Por padrão, nenhum.
	fn extra_chapters(&self, _chapter: &Chapter, _text: &str, _is_novel: bool) -> Vec<Chapter> {
		Vec::new()
	}

	/// Ordena os capítulos; por padrão mantém a ordem do site (mais novo primeiro).
	fn sort_chapters(&self, _chapters: &mut Vec<Chapter>) {}

	fn parse_chapter(&self, params: &Params, item: &Element) -> Option<(Chapter, String)> {
		let href = item.select_first("a").and_then(|e| e.attr("href"))?;
		let text = item
			.select_first("span.chapternum")
			.and_then(|e| e.text())
			.map(|t| t.trim().to_string())
			.filter(|t| !t.is_empty())
			.or_else(|| item.attr("data-num"))?;
		let (volume_number, chapter_number, title) = self.parse_chapter_text(&text)?;
		let date_uploaded = item
			.select_first("span.chapterdate")
			.and_then(|e| e.text())
			.and_then(|d| parse_date_text(&d));
		let url = absolute_url(params, &href);
		Some((
			Chapter {
				key: url.clone(),
				url: Some(url),
				volume_number,
				chapter_number,
				title,
				date_uploaded,
				..Default::default()
			},
			text,
		))
	}

	fn parse_chapters(&self, params: &Params, html: &Document, is_novel: bool) -> Vec<Chapter> {
		let mut chapters: Vec<Chapter> = Vec::new();
		if let Some(items) = html.select("#chapterlist li") {
			for item in items {
				if let Some((chapter, text)) = self.parse_chapter(params, &item) {
					let extra = self.extra_chapters(&chapter, &text, is_novel);
					chapters.push(chapter);
					chapters.extend(extra);
				}
			}
		}
		self.sort_chapters(&mut chapters);
		chapters
	}

	fn get_manga_update(
		&self,
		params: &Params,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let slug = if manga.key.is_empty() {
			manga.url.as_deref().map(slug_from_url).unwrap_or_default()
		} else {
			manga.key.clone()
		};
		if slug.is_empty() {
			return Err(AidokuError::message("Obra sem identificador"));
		}

		let html = request(params, &self.manga_url(params, &slug))?.html()?;
		// O tipo vai sempre na URL: o `get_page_list` usa para saber se é novel.
		let manga_type = self.parse_manga_type(&html).unwrap_or_default();
		let is_novel = manga_type.to_lowercase().contains("novel");
		manga.url = Some(self.manga_url_with_type(params, &slug, &manga_type));

		if needs_details {
			self.parse_details(params, &html, &mut manga);
		}
		if needs_chapters {
			manga.chapters = Some(self.parse_chapters(params, &html, is_novel));
		}
		Ok(manga)
	}

	// -----------------------------------------------------------------------
	// Páginas
	// -----------------------------------------------------------------------

	/// Filtra imagens que não são do capítulo (ícones, banners).
	fn is_content_image(&self, src: &str) -> bool {
		let path = src.split(['?', '#']).next().unwrap_or_default();
		!path.is_empty() && !path.ends_with(".svg") && !path.contains("readerarea")
	}

	/// Imagens do capítulo: o JSON do `ts_reader.run` e, sem ele, as `img` do leitor.
	fn image_pages(&self, params: &Params, html: &Document) -> Vec<Page> {
		let script = html
			.select("script")
			.map(|scripts| {
				scripts
					// O conteúdo do <script> vem pelo `html()`; o `data()` pode vir vazio.
					.filter_map(|s| s.data().filter(|d| !d.is_empty()).or_else(|| s.html()))
					.find(|s| s.contains("ts_reader.run"))
					.unwrap_or_default()
			})
			.unwrap_or_default();
		let mut urls: Vec<String> = ts_reader_images(&script)
			.into_iter()
			// O `html()` do script escapa o `&` das URLs.
			.map(|u| absolute_url(params, &u.replace("&amp;", "&")))
			.collect();
		if urls.is_empty()
			&& let Some(imgs) = html.select("#readerarea img")
		{
			urls = imgs.filter_map(|img| image_url(params, &img)).collect();
		}
		urls.into_iter()
			.filter(|u| self.is_content_image(u))
			.map(|u| Page {
				content: PageContent::Url(u, None),
				..Default::default()
			})
			.collect()
	}

	/// Para no parágrafo que encerra o texto (ex.: agradecimentos). Por padrão, nenhum.
	fn is_novel_end(&self, _paragraph: &str) -> bool {
		false
	}

	/// Texto de um capítulo de novel, um parágrafo por `<p>`.
	fn novel_text(&self, html: &Document) -> Option<String> {
		let mut paragraphs: Vec<String> = Vec::new();
		if let Some(items) = html.select("#readerarea p") {
			for p in items {
				let text = p.text().unwrap_or_default();
				let text = text.trim();
				if text.is_empty() {
					continue;
				}
				if self.is_novel_end(text) {
					break;
				}
				paragraphs.push(text.to_string());
			}
		}
		let content = paragraphs.join("\n\n");
		// Poucas letras: é um capítulo de imagens com legenda, não texto.
		(content.chars().count() > 50).then_some(content)
	}

	/// O leitor de novels do tema usa `#readerarea.novelarea`.
	fn is_novel_chapter(&self, html: &Document, manga: &Manga) -> bool {
		html.select_first("#readerarea.novelarea").is_some()
			|| manga.url.as_deref().is_some_and(|u| {
				u.to_lowercase().contains("type=") && u.to_lowercase().contains("novel")
			})
	}

	fn get_page_list(&self, params: &Params, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		// Capítulo de ilustrações gerado de um capítulo de novel: só as imagens.
		if let Some(url) = chapter.key.strip_suffix("#images") {
			let pages = self.image_pages(params, &request(params, url)?.html()?);
			if pages.is_empty() {
				bail!("Nenhuma ilustração neste capítulo");
			}
			return Ok(pages);
		}

		let html = request(params, &chapter.key)?.html()?;
		let text = || {
			self.novel_text(&html).map(|t| {
				vec![Page {
					content: PageContent::Text(t),
					..Default::default()
				}]
			})
		};
		let pages = if self.is_novel_chapter(&html, &manga) {
			text().unwrap_or_else(|| self.image_pages(params, &html))
		} else {
			let images = self.image_pages(params, &html);
			if images.is_empty() {
				text().unwrap_or_default()
			} else {
				images
			}
		};
		if pages.is_empty() {
			bail!("Nenhuma página encontrada neste capítulo");
		}
		Ok(pages)
	}

	// -----------------------------------------------------------------------
	// Links
	// -----------------------------------------------------------------------

	fn handle_deep_link(&self, params: &Params, url: String) -> Result<Option<DeepLinkResult>> {
		let marker = format!("/{}/", params.source_path);
		let Some(pos) = url.find(&marker) else {
			return Ok(None);
		};
		let slug = slug_from_url(&url[pos..]);
		if slug.is_empty() || slug == params.source_path {
			return Ok(None);
		}
		Ok(Some(DeepLinkResult::Manga { key: slug }))
	}
}
