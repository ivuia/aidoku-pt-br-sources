//! Converte o HTML do texto de um capítulo em Markdown, que é o que o leitor
//! de novels do Aidoku mostra (`PageContent::Text`).
//!
//! Cobre o que o editor do site produz: parágrafos, negrito, itálico, quebras
//! de linha, títulos, listas, citações, linhas horizontais e imagens. Outras
//! tags são descartadas e só o texto delas fica.
use aidoku::alloc::{String, Vec, string::ToString};

pub fn html_to_markdown(html: &str) -> String {
	let mut out = String::new();
	let mut rest = html;
	// Prefixo de cada item de lista aberto ("- " ou "1. ").
	let mut lists: Vec<Option<u32>> = Vec::new();
	let mut quote = false;

	while !rest.is_empty() {
		let Some(start) = rest.find('<') else {
			push_text(&mut out, rest, quote);
			break;
		};
		push_text(&mut out, &rest[..start], quote);
		rest = &rest[start..];
		let Some(end) = rest.find('>') else {
			// `<` solto, sem fechar: é texto.
			push_text(&mut out, rest, quote);
			break;
		};
		let tag = &rest[1..end];
		rest = &rest[end + 1..];

		let closing = tag.starts_with('/');
		let name: String = tag
			.trim_start_matches('/')
			.chars()
			.take_while(|c| c.is_ascii_alphanumeric())
			.collect::<String>()
			.to_ascii_lowercase();

		match (name.as_str(), closing) {
			("p" | "div", _) => block_break(&mut out),
			("br", _) => out.push_str(if quote { "\n> " } else { "  \n" }),
			("strong" | "b", _) => out.push_str("**"),
			("em" | "i", _) => out.push('*'),
			("s" | "del" | "strike", _) => out.push_str("~~"),
			("hr", _) => {
				block_break(&mut out);
				out.push_str("---");
				block_break(&mut out);
			}
			("h1" | "h2" | "h3" | "h4" | "h5" | "h6", false) => {
				block_break(&mut out);
				let level = name[1..].parse::<usize>().unwrap_or(3).clamp(1, 6);
				for _ in 0..level {
					out.push('#');
				}
				out.push(' ');
			}
			("h1" | "h2" | "h3" | "h4" | "h5" | "h6", true) => block_break(&mut out),
			("blockquote", false) => {
				block_break(&mut out);
				quote = true;
				out.push_str("> ");
			}
			("blockquote", true) => {
				quote = false;
				block_break(&mut out);
			}
			("ul", false) => lists.push(None),
			("ol", false) => lists.push(Some(0)),
			("ul" | "ol", true) => {
				lists.pop();
				block_break(&mut out);
			}
			("li", false) => {
				line_break(&mut out);
				for _ in 1..lists.len() {
					out.push_str("  ");
				}
				match lists.last_mut() {
					Some(Some(n)) => {
						*n += 1;
						out.push_str(&n.to_string());
						out.push_str(". ");
					}
					_ => out.push_str("- "),
				}
			}
			("img", false) => {
				if let Some(src) = attr(tag, "src") {
					block_break(&mut out);
					out.push_str("![](");
					out.push_str(&src);
					out.push(')');
					block_break(&mut out);
				}
			}
			_ => {}
		}
	}

	clean(&out)
}

fn push_text(out: &mut String, text: &str, quote: bool) {
	let text = decode_entities(text);
	for (i, line) in text.split('\n').enumerate() {
		if i > 0 {
			// Quebra de linha no código-fonte do HTML vale como espaço.
			out.push(' ');
		}
		let mut collapsed = collapse_spaces(line);
		if out.is_empty() || out.ends_with('\n') {
			// Começo de linha: o espaço só atrapalharia (e viraria código no Markdown).
			collapsed = collapsed.trim_start().into();
		}
		if collapsed.is_empty() {
			continue;
		}
		if quote && out.ends_with('\n') {
			out.push_str("> ");
		}
		out.push_str(&collapsed);
	}
}

fn collapse_spaces(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut space = false;
	for c in text.chars() {
		if c.is_whitespace() {
			if !space {
				out.push(' ');
			}
			space = true;
		} else {
			out.push(c);
			space = false;
		}
	}
	out
}

fn line_break(out: &mut String) {
	let trimmed = out.trim_end_matches([' ', '\t']).len();
	out.truncate(trimmed);
	if !out.is_empty() && !out.ends_with('\n') {
		out.push('\n');
	}
}

fn block_break(out: &mut String) {
	line_break(out);
	if !out.is_empty() && !out.ends_with("\n\n") {
		out.push('\n');
	}
}

/// Junta o resultado: tira os blocos vazios, inclusive os que só têm
/// marcadores de ênfase (`****`) de tags sem texto.
fn clean(text: &str) -> String {
	text.split("\n\n")
		.map(|block| block.trim_matches(['\n', ' ']).replace("****", ""))
		// `***` escrito no texto (separador de cena) fica; só some o que é
		// marcador de tag vazia, como `<em></em>`.
		.filter(|block| !matches!(block.trim(), "" | "**" | "~~~~" | ">"))
		.collect::<Vec<_>>()
		.join("\n\n")
}

fn attr(tag: &str, name: &str) -> Option<String> {
	let lower = tag.to_ascii_lowercase();
	let needle = [" ", name, "="].concat();
	let pos = lower.find(&needle)? + needle.len();
	let value = &tag[pos..];
	let (quote, value) = match value.chars().next()? {
		q @ ('"' | '\'') => (Some(q), &value[1..]),
		_ => (None, value),
	};
	let end = match quote {
		Some(q) => value.find(q)?,
		None => value.find([' ', '/', '>']).unwrap_or(value.len()),
	};
	Some(decode_entities(&value[..end]))
}

/// Nomes das entidades de U+00A0 a U+00FF (acentos do português e afins).
const LATIN1: [&str; 96] = [
	"nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf",
	"laquo", "not", "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro",
	"para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest",
	"Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute",
	"Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute",
	"Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute",
	"THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil",
	"egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde",
	"ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc",
	"uuml", "yacute", "thorn", "yuml",
];

pub fn decode_entities(text: &str) -> String {
	if !text.contains('&') {
		return text.into();
	}
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while let Some(pos) = rest.find('&') {
		out.push_str(&rest[..pos]);
		rest = &rest[pos..];
		let end = rest.find(';').filter(|e| *e <= 10);
		let decoded = end.and_then(|end| {
			let entity = &rest[1..end];
			let c = match entity {
				"amp" => Some('&'),
				"lt" => Some('<'),
				"gt" => Some('>'),
				"quot" => Some('"'),
				"apos" => Some('\''),
				"nbsp" => Some(' '),
				"hellip" => Some('…'),
				"mdash" => Some('—'),
				"ndash" => Some('–'),
				"ldquo" => Some('“'),
				"rdquo" => Some('”'),
				"lsquo" => Some('‘'),
				"rsquo" => Some('’'),
				_ if !entity.starts_with('#') => LATIN1
					.iter()
					.position(|n| *n == entity)
					.and_then(|i| char::from_u32(0xA0 + i as u32)),
				_ => {
					let code = if let Some(hex) = entity
						.strip_prefix("#x")
						.or_else(|| entity.strip_prefix("#X"))
					{
						u32::from_str_radix(hex, 16).ok()
					} else {
						entity.strip_prefix('#').and_then(|d| d.parse().ok())
					};
					code.and_then(char::from_u32)
				}
			};
			c.map(|c| (c, end))
		});
		match decoded {
			Some((c, end)) => {
				out.push(c);
				rest = &rest[end + 1..];
			}
			None => {
				out.push('&');
				rest = &rest[1..];
			}
		}
	}
	out.push_str(rest);
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn paragraphs_and_emphasis() {
		let html = "<p>— Olá, <strong>Wang Lin</strong>!</p>\n<p><em>Imortais?</em>&nbsp;</p>";
		assert_eq!(
			html_to_markdown(html),
			"— Olá, **Wang Lin**!\n\n*Imortais?*"
		);
	}

	#[aidoku_test]
	fn breaks_rules_images_and_headings() {
		let html = "<p>linha 1<br>linha 2</p><hr><h6 style=\"text-align: center;\">Fim</h6>\
			<p><img src=\"https://x/a.jpg?a=1&amp;b=2\" alt=\"\"></p><p><strong></strong></p>";
		assert_eq!(
			html_to_markdown(html),
			"linha 1  \nlinha 2\n\n---\n\n###### Fim\n\n![](https://x/a.jpg?a=1&b=2)"
		);
	}

	#[aidoku_test]
	fn keeps_scene_separators() {
		let html = "<p>antes</p><p>***</p><p><em></em></p><p>depois</p>";
		assert_eq!(html_to_markdown(html), "antes\n\n***\n\ndepois");
	}

	#[aidoku_test]
	fn lists() {
		let html = "<ul><li>um</li><li>dois</li></ul><ol><li>a</li><li>b</li></ol>";
		assert_eq!(html_to_markdown(html), "- um\n- dois\n\n1. a\n2. b");
	}

	#[aidoku_test]
	fn entities() {
		assert_eq!(
			decode_entities("a &amp; b &#233; &#xE9; &foo; &"),
			"a & b é é &foo; &"
		);
	}
}
