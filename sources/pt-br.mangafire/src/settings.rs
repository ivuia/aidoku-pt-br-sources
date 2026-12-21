use aidoku::{
	Result,
	alloc::{string::String, vec, vec::Vec},
};

/// Código de idioma da API do MangaFire para português do Brasil.
pub const LANGUAGE: &str = "pt-br";

/// Esta fonte é só pt-BR: o idioma é fixo, sem ler a configuração do app.
pub fn get_languages() -> Result<Vec<String>> {
	Ok(vec![LANGUAGE.into()])
}
