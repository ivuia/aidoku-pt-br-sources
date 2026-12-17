#![no_std]
use aidoku::{Source, prelude::*};
use madara::{Impl, Madara, Params};

struct MangaLivre;

impl Impl for MangaLivre {
	fn new() -> Self {
		Self
	}

	fn params(&self) -> Params {
		Params {
			base_url: "https://mangalivre.to".into(),
			..Default::default()
		}
	}
}

register_source!(Madara<MangaLivre>, ListingProvider, DeepLinkHandler);
