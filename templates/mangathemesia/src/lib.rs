#![no_std]
//! Template para sites WordPress com o tema MangaThemesia (MangaReader).
//!
//! Uso numa fonte:
//! ```ignore
//! use mangathemesia::{Impl, MangaThemesia, Params};
//!
//! struct MinhaFonte;
//!
//! impl Impl for MinhaFonte {
//!     fn new() -> Self {
//!         Self
//!     }
//!
//!     fn params(&self) -> Params {
//!         Params {
//!             base_url: "https://exemplo.com".into(),
//!             ..Default::default()
//!         }
//!     }
//! }
//!
//! register_source!(MangaThemesia<MinhaFonte>, ListingProvider, DeepLinkHandler);
//! ```
//!
//! Qualquer método de [`Impl`] pode ser sobrescrito para tratar diferenças de um site.
use aidoku::{
	Chapter, DeepLinkHandler, DeepLinkResult, FilterValue, Listing, ListingProvider, Manga,
	MangaPageResult, Page, Result, Source,
	alloc::{String, Vec, borrow::Cow},
};

pub mod helpers;
mod imp;

pub use imp::Impl;

pub struct Params {
	/// URL base do site, sem barra final (ex.: `https://exemplo.com`).
	pub base_url: Cow<'static, str>,
	/// Caminho das obras no site; o padrão do tema é `manga`.
	pub source_path: Cow<'static, str>,
	/// User-Agent enviado em todas as requisições.
	pub user_agent: Cow<'static, str>,
}

impl Default for Params {
	fn default() -> Self {
		Self {
			base_url: "".into(),
			source_path: "manga".into(),
			user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36".into(),
		}
	}
}

pub struct MangaThemesia<T: Impl> {
	inner: T,
	params: Params,
}

impl<T: Impl> Source for MangaThemesia<T> {
	fn new() -> Self {
		let inner = T::new();
		let params = inner.params();
		Self { inner, params }
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		self.inner
			.get_search_manga_list(&self.params, query, page, filters)
	}

	fn get_manga_update(
		&self,
		manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		self.inner
			.get_manga_update(&self.params, manga, needs_details, needs_chapters)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		self.inner.get_page_list(&self.params, manga, chapter)
	}
}

impl<T: Impl> ListingProvider for MangaThemesia<T> {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		self.inner.get_manga_list(&self.params, listing, page)
	}
}

impl<T: Impl> DeepLinkHandler for MangaThemesia<T> {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		self.inner.handle_deep_link(&self.params, url)
	}
}

#[cfg(test)]
mod tests {
	use super::helpers::*;
	use aidoku::MangaStatus;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn reads_ts_reader_images() {
		let script = r#"ts_reader.run({"post_id":1,"noimagehtml":"<center>x<\/center>","sources":[{"source":"Server 1","images":["https:\/\/a.com\/01.jpg?x=1&y=2","https:\/\/a.com\/02.jpg"]},{"source":"Server 2","images":["https:\/\/b.com\/01.jpg"]}]});"#;
		assert_eq!(
			ts_reader_images(script),
			["https://a.com/01.jpg?x=1&y=2", "https://a.com/02.jpg"]
		);
		assert!(ts_reader_images("var x = 1;").is_empty());
	}

	#[aidoku_test]
	fn parses_dates() {
		// Conferido com `date -u -d "2026-10-09 12:00" +%s`.
		assert_eq!(parse_date_text("09/10/2026"), Some(1_791_547_200));
		assert_eq!(parse_date_text("2026-10-09"), Some(1_791_547_200));
		assert_eq!(parse_date_text("outubro 9, 2026"), Some(1_791_547_200));
		assert_eq!(parse_date_text("October 9, 2026"), Some(1_791_547_200));
	}

	#[aidoku_test]
	fn chapter_texts() {
		assert_eq!(strip_chapter_prefix("Chapter Cap. 29"), "Cap. 29");
		assert_eq!(strip_chapter_prefix("Chapter 12"), "Chapter 12");
		assert_eq!(parse_chapter_number("Capítulo 12.5 - Fim"), Some(12.5));
		assert_eq!(slug_from_url("https://x.com/manga/abc/?type=Novel"), "abc");
		assert_eq!(parse_status("Ongoing"), MangaStatus::Ongoing);
		assert_eq!(parse_status("Concluído"), MangaStatus::Completed);
	}
}
