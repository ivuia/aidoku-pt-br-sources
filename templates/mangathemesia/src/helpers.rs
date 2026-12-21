//! Funções de apoio do template, sem estado: podem ser usadas pelas fontes.
use crate::Params;
use aidoku::{
	MangaStatus,
	alloc::{String, Vec, string::ToString},
	imports::{
		html::Element,
		net::{Request, RequestError},
		std::current_date,
	},
	prelude::*,
};

pub fn request(params: &Params, url: &str) -> core::result::Result<Request, RequestError> {
	Ok(Request::get(url)?
		.header("User-Agent", params.user_agent.as_ref())
		.header("Referer", params.base_url.as_ref()))
}

pub fn absolute_url(params: &Params, url: &str) -> String {
	let url = url.trim();
	if url.starts_with("//") {
		format!("https:{}", url)
	} else if url.starts_with('/') {
		format!("{}{}", params.base_url, url)
	} else {
		url.to_string()
	}
}

/// URL de uma imagem considerando lazy-load e espaços dentro do atributo.
pub fn image_url(params: &Params, el: &Element) -> Option<String> {
	for attr in ["data-src", "data-lazy-src", "data-cfsrc", "src"] {
		if let Some(value) = el.attr(attr) {
			let value = value.trim();
			if !value.is_empty() && !value.starts_with("data:") {
				return Some(absolute_url(params, value));
			}
		}
	}
	None
}

/// Último segmento do caminho: `https://x.com/manga/abc/?type=Manga` vira `abc`.
pub fn slug_from_url(url: &str) -> String {
	url.split(['?', '#'])
		.next()
		.unwrap_or_default()
		.trim_end_matches('/')
		.rsplit('/')
		.next()
		.unwrap_or_default()
		.to_string()
}

/// Status em inglês (o padrão do tema) ou em português.
pub fn parse_status(text: &str) -> MangaStatus {
	let s = text.trim().to_lowercase();
	if s.contains("complet") || s.contains("conclu") || s.contains("finaliz") {
		MangaStatus::Completed
	} else if s.contains("hiat") || s.contains("pausad") || s.contains("inativ") {
		MangaStatus::Hiatus
	} else if s.contains("cancel") || s.contains("dropped") {
		MangaStatus::Cancelled
	} else if s.contains("ongoing") || s.contains("andamento") || s.contains("lançamento") {
		MangaStatus::Ongoing
	} else {
		MangaStatus::Unknown
	}
}

/// Primeiro número (aceita `.` ou `,` decimal) encontrado no texto.
pub fn first_number(text: &str) -> Option<f32> {
	let mut num = String::new();
	for c in text.chars() {
		if c.is_ascii_digit() {
			num.push(c);
		} else if (c == '.' || c == ',') && !num.is_empty() && !num.contains('.') {
			num.push('.');
		} else if !num.is_empty() {
			break;
		}
	}
	num.trim_end_matches('.').parse::<f32>().ok()
}

/// Número logo depois de `prefix` (ex.: `vol.` em "vol. 02 – cap. 01").
pub fn number_after(text: &str, prefix: &str) -> Option<f32> {
	let pos = text.find(prefix)?;
	first_number(&text[pos + prefix.len()..])
}

/// Número do capítulo: prioriza o número logo após "capítulo"/"cap"/"chapter".
pub fn parse_chapter_number(text: &str) -> Option<f32> {
	let lower = text.to_lowercase();
	for key in ["capítulo", "capitulo", "cap.", "cap", "chapter", "ch."] {
		if let Some(n) = number_after(&lower, key) {
			return Some(n);
		}
	}
	first_number(&lower)
}

/// Tira o "Chapter " que o tema põe antes do texto do capítulo ("Chapter Cap. 29").
pub fn strip_chapter_prefix(text: &str) -> &str {
	let trimmed = text.trim();
	match trimmed.get(..8) {
		Some(head) if head.eq_ignore_ascii_case("chapter ") => {
			let rest = trimmed[8..].trim_start();
			// Só tira quando o resto não é só o número ("Chapter 12" fica como está).
			if rest.chars().next().is_some_and(|c| !c.is_ascii_digit()) {
				rest
			} else {
				trimmed
			}
		}
		_ => trimmed,
	}
}

const MONTHS: [(&str, i64); 19] = [
	("jan", 1),
	("fev", 2),
	("feb", 2),
	("mar", 3),
	("abr", 4),
	("apr", 4),
	("mai", 5),
	("may", 5),
	("jun", 6),
	("jul", 7),
	("ago", 8),
	("aug", 8),
	("set", 9),
	("sep", 9),
	("out", 10),
	("oct", 10),
	("nov", 11),
	("dez", 12),
	("dec", 12),
];

/// Segundos desde 1970 para o meio-dia (UTC) da data: o dia aparece certo em
/// qualquer fuso das Américas à Ásia. Algoritmo "days from civil" de Howard Hinnant.
pub fn timestamp(year: i64, month: i64, day: i64) -> Option<i64> {
	if !(1..=12).contains(&month) || !(1..=31).contains(&day) || year < 1970 {
		return None;
	}
	let y = if month <= 2 { year - 1 } else { year };
	let era = y.div_euclid(400);
	let yoe = y - era * 400;
	let mp = (month + 9) % 12;
	let doy = (153 * mp + 2) / 5 + day - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	let days = era * 146_097 + doe - 719_468;
	Some(days * 86_400 + 12 * 3_600)
}

/// Datas absolutas: "janeiro 6, 2026", "6 de janeiro de 2026", "06/01/2026", "2026-01-06".
fn parse_absolute_date(s: &str) -> Option<i64> {
	let mut month: Option<i64> = None;
	let mut numbers: Vec<&str> = Vec::new();
	for token in s
		.split(|c: char| !c.is_alphanumeric())
		.filter(|t| !t.is_empty())
	{
		if token.chars().all(|c| c.is_ascii_digit()) {
			numbers.push(token);
		} else if month.is_none() {
			month = MONTHS
				.iter()
				.find(|(prefix, _)| token.starts_with(prefix))
				.map(|(_, m)| *m);
		}
	}

	let num = |s: &str| s.parse::<i64>().ok();
	let (y, m, d) = if let Some(m) = month {
		let year = numbers.iter().find(|n| n.len() == 4)?;
		let day = numbers.iter().find(|n| n.len() <= 2)?;
		(num(year)?, m, num(day)?)
	} else if numbers.len() >= 3 {
		if numbers[0].len() == 4 {
			(num(numbers[0])?, num(numbers[1])?, num(numbers[2])?)
		} else if numbers[2].len() == 4 {
			// Dia/mês/ano, como nos sites em português.
			(num(numbers[2])?, num(numbers[1])?, num(numbers[0])?)
		} else {
			return None;
		}
	} else {
		return None;
	};
	timestamp(y, m, d)
}

/// Datas relativas: "há 2 dias", "3 horas atrás", "ontem", "2 days ago".
fn parse_relative_date(s: &str) -> Option<i64> {
	let now = current_date();
	if s.contains("hoje") || s.contains("agora") || s.contains("today") || s.contains("just now") {
		return Some(now);
	}
	if s.contains("ontem") || s.contains("yesterday") {
		return Some(now - 86_400);
	}
	let amount: i64 = match first_number(s) {
		Some(n) => n as i64,
		None if s.contains(" um ")
			|| s.contains(" uma ")
			|| s.starts_with("um ")
			|| s.starts_with("uma ")
			|| s.contains(" an ")
			|| s.contains(" a ") =>
		{
			1
		}
		None => return None,
	};
	let unit: i64 = if s.contains("seg") || s.contains("sec") {
		1
	} else if s.contains("min") {
		60
	} else if s.contains("hora") || s.contains("hour") {
		3_600
	} else if s.contains("dia") || s.contains("day") {
		86_400
	} else if s.contains("semana") || s.contains("week") {
		604_800
	} else if s.contains("mês") || s.contains("mes") || s.contains("month") {
		2_592_000
	} else if s.contains("ano") || s.contains("year") {
		31_536_000
	} else {
		return None;
	};
	Some(now - amount * unit)
}

pub fn parse_date_text(text: &str) -> Option<i64> {
	let s = text.trim().to_lowercase();
	if s.is_empty() {
		return None;
	}
	parse_absolute_date(&s).or_else(|| parse_relative_date(&s))
}

/// Imagens do `ts_reader.run({...})`, que o tema usa para montar o leitor:
/// `"sources":[{"images":["https:\/\/..."]}]`. Lê só o primeiro servidor.
pub fn ts_reader_images(script: &str) -> Vec<String> {
	let Some(start) = script.find("ts_reader.run") else {
		return Vec::new();
	};
	let script = &script[start..];
	let Some(images) = script.find("\"images\"") else {
		return Vec::new();
	};
	let rest = &script[images + 8..];
	let Some(open) = rest.find('[') else {
		return Vec::new();
	};

	let mut urls = Vec::new();
	let mut current: Option<String> = None;
	let mut chars = rest[open + 1..].chars();
	while let Some(c) = chars.next() {
		match (c, current.as_mut()) {
			(']', None) => break,
			('"', None) => current = Some(String::new()),
			('"', Some(_)) => urls.extend(current.take()),
			('\\', Some(url)) => match chars.next() {
				Some('u') => {
					let hex: String = chars.by_ref().take(4).collect();
					if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
						url.push(c);
					}
				}
				Some(escaped) => url.push(escaped),
				None => break,
			},
			(c, Some(url)) => url.push(c),
			_ => {}
		}
	}
	urls.retain(|u| !u.trim().is_empty());
	urls
}
