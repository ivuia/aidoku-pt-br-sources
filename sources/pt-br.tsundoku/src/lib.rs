#![no_std]
//! Fonte da Tsundoku Traduções (https://tsundoku.com.br), no tema MangaThemesia.
//!
//! O que é só da Tsundoku:
//! - as listas por categoria (Mangás, Novels, Manhwas, Manhuas);
//! - capítulos de novel no formato "Vol. 02 – Cap. 01", com um capítulo extra
//!   "(Ilust.)" por capítulo, só com as ilustrações;
//! - o logo e o banner de apoio, que o site põe nas páginas dos capítulos.
use aidoku::{
	AidokuError, Chapter, Listing, Manga, MangaPageResult, Result, Source,
	alloc::{String, Vec, string::ToString, vec},
	prelude::*,
};
use mangathemesia::{
	Impl, MangaThemesia, Params,
	helpers::{number_after, parse_chapter_number, strip_chapter_prefix},
};

const BASE_URL: &str = "https://tsundoku.com.br";
const CATEGORIES: &[(&str, &str)] = &[
	("mangas", "/mangas/"),
	("novels", "/novels/"),
	("manhwas", "/manhwas/"),
	("manhuas", "/manhuas/"),
];

struct Tsundoku;

/// Volume, número e título de "Vol. 02 – Cap. 01", "Cap. 29" ou "Prólogo".
/// Posfácios ficam de fora; ilustrações ficam logo depois do capítulo do volume.
fn chapter_metadata(text: &str) -> Option<(Option<f32>, Option<f32>, Option<String>)> {
	let text = strip_chapter_prefix(text);
	if text.is_empty() {
		return None;
	}
	let lower = text.to_lowercase();
	if lower.contains("posfácio") || lower.contains("posf.") {
		return None;
	}
	if lower.contains("vol.") {
		let volume = number_after(&lower, "vol.");
		let chapter = number_after(&lower, "cap.").unwrap_or(0.0);
		let chapter = if lower.contains("ilust") {
			chapter + 0.0001
		} else {
			chapter
		};
		Some((volume, Some(chapter), Some(text.to_string())))
	} else if lower.contains("cap.") {
		let chapter = number_after(&lower, "cap.")?;
		Some((None, Some(chapter), Some(format!("Cap. {}", chapter))))
	} else {
		let number = parse_chapter_number(text)?;
		Some((None, Some(number), Some(text.to_string())))
	}
}

impl Impl for Tsundoku {
	fn new() -> Self {
		Self
	}

	fn params(&self) -> Params {
		Params {
			base_url: BASE_URL.into(),
			..Default::default()
		}
	}

	fn get_manga_list(
		&self,
		params: &Params,
		listing: Listing,
		page: i32,
	) -> Result<MangaPageResult> {
		let paths: Vec<&str> = if listing.id == "todos" {
			CATEGORIES.iter().map(|(_, path)| *path).collect()
		} else {
			vec![
				CATEGORIES
					.iter()
					.find(|(id, _)| *id == listing.id)
					.map(|(_, path)| *path)
					.unwrap_or("/mangas/"),
			]
		};

		let mut entries: Vec<Manga> = Vec::new();
		let mut has_next_page = false;
		let mut last_error: Option<AidokuError> = None;
		let mut any_ok = false;
		for path in paths {
			let url = if page > 1 {
				format!("{BASE_URL}{path}page/{page}/")
			} else {
				format!("{BASE_URL}{path}")
			};
			match self.fetch_manga_list(params, &url, page) {
				Ok(result) => {
					any_ok = true;
					has_next_page |= result.has_next_page;
					for manga in result.entries {
						if !entries.iter().any(|m| m.key == manga.key) {
							entries.push(manga);
						}
					}
				}
				Err(e) => last_error = Some(e),
			}
		}

		// Só propaga o erro (ex.: Cloudflare) se nenhuma categoria carregou.
		if !any_ok && let Some(e) = last_error {
			return Err(e);
		}
		Ok(MangaPageResult {
			has_next_page: has_next_page && !entries.is_empty(),
			entries,
		})
	}

	fn parse_chapter_text(&self, text: &str) -> Option<(Option<f32>, Option<f32>, Option<String>)> {
		chapter_metadata(text)
	}

	/// Cada capítulo de volume de novel ganha um "(Ilust.)" com só as imagens.
	fn extra_chapters(&self, chapter: &Chapter, text: &str, is_novel: bool) -> Vec<Chapter> {
		let lower = text.to_lowercase();
		if !is_novel || !lower.contains("vol.") || lower.contains("ilust") {
			return Vec::new();
		}
		vec![Chapter {
			key: format!("{}#images", chapter.key),
			chapter_number: chapter.chapter_number.map(|n| n + 0.00005),
			title: chapter.title.as_ref().map(|t| format!("{t} (Ilust.)")),
			..chapter.clone()
		}]
	}

	/// Volumes do mais novo ao mais antigo; dentro do volume, por número.
	fn sort_chapters(&self, chapters: &mut Vec<Chapter>) {
		chapters.sort_by(|a, b| {
			let a_vol = a.volume_number.unwrap_or(f32::MAX);
			let b_vol = b.volume_number.unwrap_or(f32::MAX);
			b_vol
				.partial_cmp(&a_vol)
				.unwrap_or(core::cmp::Ordering::Equal)
				.then_with(|| {
					b.chapter_number
						.unwrap_or(0.0)
						.partial_cmp(&a.chapter_number.unwrap_or(0.0))
						.unwrap_or(core::cmp::Ordering::Equal)
				})
		});
	}

	fn is_content_image(&self, src: &str) -> bool {
		let path = src.split(['?', '#']).next().unwrap_or_default();
		!path.is_empty()
			&& !path.ends_with(".svg")
			&& !path.contains("readerarea")
			&& !path.contains("apoiar")
			&& !path.contains("Apoio_")
			&& !path.contains("Logo-Tsundoku")
	}

	fn is_novel_end(&self, paragraph: &str) -> bool {
		paragraph.starts_with("Agradecimentos") || paragraph.starts_with("Tags:")
	}
}

register_source!(MangaThemesia<Tsundoku>, ListingProvider, DeepLinkHandler);

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn chapter_texts() {
		assert_eq!(
			chapter_metadata("Chapter Cap. 29"),
			Some((None, Some(29.0), Some("Cap. 29".into())))
		);
		assert_eq!(
			chapter_metadata("Chapter Vol. 02 – Cap. 02.2"),
			Some((Some(2.0), Some(2.2), Some("Vol. 02 – Cap. 02.2".into())))
		);
		assert_eq!(
			chapter_metadata("Vol. 02 – Ilust."),
			Some((Some(2.0), Some(0.0001), Some("Vol. 02 – Ilust.".into())))
		);
		assert_eq!(chapter_metadata("Chapter Vol. 03 – Posfácio"), None);
	}

	#[aidoku_test]
	fn images_without_banners() {
		let s = Tsundoku;
		assert!(s.is_content_image("https://i0.wp.com/x/2026/11/Healer_V2_C2.jpg?resize=1"));
		assert!(!s.is_content_image(
			"https://i0.wp.com/x/2021/01/Logo-Tsundoku-Traducoes.png?resize=100"
		));
		assert!(!s.is_content_image("https://i0.wp.com/x/2024/07/Apoio_Apoiase.png"));
	}
}
