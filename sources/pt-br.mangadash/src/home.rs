//! Tela inicial, montada a partir das seções da página inicial do site.
use crate::{BASE_URL, MangaDash, get, resolve_url};
use aidoku::{
	Chapter, ContentRating, Home, HomeComponent, HomeComponentValue, HomeLayout, HomePartialResult,
	Link, Listing, ListingKind, Manga, MangaWithChapter, Result,
	alloc::{String, Vec, string::ToString, vec},
	imports::{
		html::{Document, Element},
		std::send_partial_result,
	},
	prelude::*,
};

const DESTAQUES: &str = "Destaques";
const ATUALIZACOES: &str = "Atualizações";
const TOP10: &str = "Mais vistos";
const RECENTES: &str = "Mangás recentes";

/// Monta a obra a partir de um card: o link dá a chave e o título, a imagem dá a capa.
fn card(element: &Element, link: &str, title: Option<&str>) -> Option<Manga> {
	let anchor = element.select_first(link)?;
	let href = anchor.attr("href")?;
	let key = href
		.split(['?', '#'])
		.next()?
		.strip_prefix("/manga/")?
		.trim_matches('/');
	if key.is_empty() {
		return None;
	}
	let title = title
		.and_then(|sel| element.select_first(sel))
		.and_then(|e| e.text())
		.or_else(|| anchor.text())
		.or_else(|| element.select_first("img").and_then(|e| e.attr("alt")))
		.map(|t| String::from(t.trim()))
		.filter(|t| !t.is_empty())?;
	Some(Manga {
		key: key.into(),
		url: Some(format!("{BASE_URL}/manga/{key}")),
		title,
		cover: element
			.select_first("img")
			.and_then(|e| e.attr("src"))
			.and_then(|src| resolve_url("/", &src)),
		content_rating: if element.has_class("is-plus18")
			|| element.select_first(".badge-plus18").is_some()
		{
			ContentRating::NSFW
		} else {
			ContentRating::Unknown
		},
		..Default::default()
	})
}

fn cards(html: &Document, selector: &str, link: &str, title: Option<&str>) -> Vec<Manga> {
	html.select(selector)
		.map(|items| items.filter_map(|e| card(&e, link, title)).collect())
		.unwrap_or_default()
}

/// Card de "Atualizações": a obra e o capítulo mais recente dela.
fn update(element: &Element) -> Option<MangaWithChapter> {
	let manga = card(element, ".update-title a", None)?;
	let entry = element.select_first("a.chapter-entry")?;
	let key = entry.attr("href")?.split(['?', '#']).next()?.to_string();
	if !key.starts_with("/capitulo/") {
		return None;
	}
	// "Cap. 61": o número também é o fim do link (/capitulo/231-x/61).
	let chapter_number = entry
		.select_first(".chapter-num")
		.and_then(|e| e.text())
		.and_then(|t| {
			t.trim()
				.trim_start_matches(|c: char| !c.is_ascii_digit())
				.replace(',', ".")
				.parse::<f32>()
				.ok()
		})
		.or_else(|| key.rsplit('/').next().and_then(|n| n.parse().ok()));
	Some(MangaWithChapter {
		manga,
		chapter: Chapter {
			url: Some(format!("{BASE_URL}{key}")),
			key,
			chapter_number,
			language: Some("pt-BR".into()),
			..Default::default()
		},
	})
}

fn listing(id: &str, name: &str) -> Option<Listing> {
	Some(Listing {
		id: id.into(),
		name: name.into(),
		kind: ListingKind::Default,
	})
}

fn component(title: &str, subtitle: Option<&str>, value: HomeComponentValue) -> HomeComponent {
	HomeComponent {
		title: Some(title.into()),
		subtitle: subtitle.map(String::from),
		value,
	}
}

fn links(entries: Vec<Manga>) -> Vec<Link> {
	entries.into_iter().map(Link::from).collect()
}

impl Home for MangaDash {
	fn get_home(&self) -> Result<HomeLayout> {
		send_partial_result(&HomePartialResult::Layout(HomeLayout {
			components: vec![
				component(DESTAQUES, None, HomeComponentValue::empty_scroller()),
				component(
					ATUALIZACOES,
					Some("Capítulos novos"),
					HomeComponentValue::empty_manga_chapter_list(),
				),
				component(TOP10, None, HomeComponentValue::empty_manga_list()),
				component(RECENTES, None, HomeComponentValue::empty_scroller()),
			],
		}));

		let html = get(BASE_URL)?.html()?;

		let featured = cards(
			&html,
			".hero-item-3d",
			"a.hero-btn-v2",
			Some(".hero-title-v2"),
		);
		let updates: Vec<MangaWithChapter> = html
			.select("#updates article.update-card")
			.map(|items| items.filter_map(|e| update(&e)).collect())
			.unwrap_or_default();
		let mut top = cards(
			&html,
			"#top10 .top10-spotlight",
			".top10-spotlight__title a",
			None,
		);
		top.extend(cards(
			&html,
			"#top10 .top10-strip__item",
			".top10-strip__title a",
			None,
		));
		let recent = cards(
			&html,
			"#mangas article.card--manga-recent",
			".card__title a",
			None,
		);

		let mut components = Vec::new();
		if !featured.is_empty() {
			components.push(component(
				DESTAQUES,
				None,
				HomeComponentValue::Scroller {
					entries: links(featured),
					listing: None,
				},
			));
		}
		if !updates.is_empty() {
			components.push(component(
				ATUALIZACOES,
				Some("Capítulos novos"),
				HomeComponentValue::MangaChapterList {
					page_size: Some(6),
					entries: updates,
					listing: None,
				},
			));
		}
		if !top.is_empty() {
			components.push(component(
				TOP10,
				None,
				HomeComponentValue::MangaList {
					ranking: true,
					page_size: Some(5),
					entries: links(top),
					listing: listing("populares", "Mais vistos"),
				},
			));
		}
		if !recent.is_empty() {
			components.push(component(
				RECENTES,
				None,
				HomeComponentValue::Scroller {
					entries: links(recent),
					listing: listing("recentes", "Mais recentes"),
				},
			));
		}
		if components.is_empty() {
			bail!("Não foi possível ler a página inicial do MangáDash.");
		}
		Ok(HomeLayout { components })
	}
}
