//! Tela inicial, com as mesmas listas da página inicial do site.
use crate::{LatestChapter, Novel, NovelMania, Response, api};
use aidoku::{
	Home, HomeComponent, HomeComponentValue, HomeLayout, HomePartialResult, Link, Listing,
	ListingKind, Manga, MangaWithChapter, Result,
	alloc::{String, Vec},
	imports::{
		net::{self, Request, RequestError},
		std::send_partial_result,
	},
	prelude::*,
};
use serde::de::DeserializeOwned;

struct Section {
	title: &'static str,
	subtitle: Option<&'static str>,
	kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
	Featured,
	Chapters,
	Ranking,
	Scroller,
}

impl Kind {
	fn empty(self) -> HomeComponentValue {
		match self {
			Kind::Featured => HomeComponentValue::empty_big_scroller(),
			Kind::Chapters => HomeComponentValue::empty_manga_chapter_list(),
			Kind::Ranking => HomeComponentValue::empty_manga_list(),
			Kind::Scroller => HomeComponentValue::empty_scroller(),
		}
	}
}

const SECTIONS: [Section; 6] = [
	Section {
		title: "Destaques",
		subtitle: None,
		kind: Kind::Featured,
	},
	Section {
		title: "Últimas atualizações",
		subtitle: Some("Capítulos novos"),
		kind: Kind::Chapters,
	},
	Section {
		title: "Populares da semana",
		subtitle: None,
		kind: Kind::Ranking,
	},
	Section {
		title: "Em alta",
		subtitle: None,
		kind: Kind::Scroller,
	},
	Section {
		title: "Originais",
		subtitle: Some("Escritas por autores do site"),
		kind: Kind::Scroller,
	},
	Section {
		title: "Novidades",
		subtitle: Some("Novels adicionadas há pouco"),
		kind: Kind::Scroller,
	},
];

fn listing(id: &str, name: &str) -> Option<Listing> {
	Some(Listing {
		id: id.into(),
		name: name.into(),
		kind: ListingKind::Default,
	})
}

fn component(section: &Section, value: HomeComponentValue) -> HomeComponent {
	HomeComponent {
		title: Some(section.title.into()),
		subtitle: section.subtitle.map(String::from),
		value,
	}
}

fn links(novels: Vec<Novel>) -> Vec<Link> {
	novels
		.into_iter()
		.map(Novel::into_manga)
		.map(Link::from)
		.collect()
}

/// Uma novel por linha: o site agrupa vários capítulos da mesma novel, mas a
/// lista pode repetir a novel quando ela recebe capítulos em horários diferentes.
fn latest_chapters(items: Vec<LatestChapter>) -> Vec<MangaWithChapter> {
	let mut entries: Vec<MangaWithChapter> = Vec::new();
	for item in items {
		if entries.iter().any(|e| e.manga.key == item.novel.slug) {
			continue;
		}
		let manga: Manga = item.novel.into_manga();
		let Some(chapter) = item.chapter else {
			continue;
		};
		let chapter = chapter.into_chapter(&manga.key);
		entries.push(MangaWithChapter { manga, chapter });
	}
	entries
}

/// Lê uma resposta; uma lista que falha some da tela em vez de derrubar a tela toda.
fn parse<T: DeserializeOwned>(
	response: Option<core::result::Result<net::Response, RequestError>>,
) -> Option<T> {
	let response: Response<T> = response?.ok()?.get_json_owned().ok()?;
	Some(response.data)
}

impl Home for NovelMania {
	fn get_home(&self) -> Result<HomeLayout> {
		send_partial_result(&HomePartialResult::Layout(HomeLayout {
			components: SECTIONS
				.iter()
				.map(|s| component(s, s.kind.empty()))
				.collect(),
		}));

		let requests = [
			"/novels/featured",
			"/chapters/latest?limit=30",
			"/novels/popular?period=week",
			"/novels/hot",
			"/novels/original",
			"/novels/latest",
		]
		.into_iter()
		.map(api)
		.collect::<Result<Vec<_>>>()?;
		let mut responses = Request::send_all(requests).into_iter();
		let featured: Option<Vec<Novel>> = parse(responses.next());
		let latest: Option<Vec<LatestChapter>> = parse(responses.next());
		let popular: Option<Vec<Novel>> = parse(responses.next());
		let hot: Option<Vec<Novel>> = parse(responses.next());
		let original: Option<Vec<Novel>> = parse(responses.next());
		let newest: Option<Vec<Novel>> = parse(responses.next());

		let values = [
			featured.map(|novels| HomeComponentValue::BigScroller {
				entries: novels.into_iter().map(Novel::into_manga).collect(),
				auto_scroll_interval: Some(10.0),
			}),
			latest.map(|items| HomeComponentValue::MangaChapterList {
				page_size: Some(6),
				entries: latest_chapters(items),
				listing: listing("atualizadas", "Últimas atualizações"),
			}),
			popular.map(|novels| HomeComponentValue::MangaList {
				ranking: true,
				page_size: Some(4),
				entries: links(novels),
				listing: listing("populares", "Mais populares"),
			}),
			hot.map(|novels| HomeComponentValue::Scroller {
				entries: links(novels),
				listing: None,
			}),
			original.map(|novels| HomeComponentValue::Scroller {
				entries: links(novels),
				listing: None,
			}),
			newest.map(|novels| HomeComponentValue::Scroller {
				entries: links(novels),
				listing: listing("novidades", "Novidades"),
			}),
		];

		let components: Vec<HomeComponent> = SECTIONS
			.iter()
			.zip(values)
			.filter_map(|(section, value)| value.map(|v| component(section, v)))
			.collect();
		if components.is_empty() {
			bail!("Não foi possível carregar a tela inicial da Novel Mania.");
		}
		Ok(HomeLayout { components })
	}
}
