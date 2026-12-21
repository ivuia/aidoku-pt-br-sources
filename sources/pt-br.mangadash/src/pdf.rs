//! Leitor mínimo de PDF para extrair as imagens das páginas, na ordem de leitura.
//!
//! O MangaDash entrega cada capítulo como um PDF. O Aidoku não renderiza PDF, mas
//! exibe imagens: aqui lemos a árvore de páginas e devolvemos cada imagem já num
//! formato que o app abre.
//!
//! - JPEG (`DCTDecode`) e JPEG 2000 (`JPXDecode`): os bytes saem como estão.
//! - Pixels crus comprimidos (`FlateDecode`, RGB ou cinza de 8 bits): viram PNG,
//!   fatiado em pedaços de altura limitada, decodificando em fluxo para não montar
//!   a imagem inteira na memória (alguns capítulos são uma tira de 40 mil pixels).
use alloc::{
	collections::BTreeMap,
	format,
	string::{String, ToString},
	vec,
	vec::Vec,
};
use miniz_oxide::{
	DataFormat, MZFlush, MZStatus,
	deflate::compress_to_vec_zlib,
	inflate::{
		decompress_to_vec, decompress_to_vec_zlib,
		stream::{InflateState, inflate},
	},
};

/// Altura máxima, em linhas, de cada fatia PNG gerada a partir de pixels crus.
const SLICE_ROWS: usize = 2_000;
/// Limite de profundidade ao percorrer a árvore de páginas e formulários.
const MAX_DEPTH: usize = 32;

#[derive(Debug)]
pub enum PdfImage {
	/// Imagem já codificada (JPEG, JPEG 2000 ou PNG) pronta para o app.
	Encoded(Vec<u8>),
}

impl PdfImage {
	pub fn into_bytes(self) -> Vec<u8> {
		match self {
			PdfImage::Encoded(data) => data,
		}
	}
}

pub type PdfResult<T> = core::result::Result<T, String>;

/// Extrai as imagens de todas as páginas do PDF, na ordem das páginas.
pub fn extract_images(data: &[u8]) -> PdfResult<Vec<PdfImage>> {
	let doc = Document::parse(data)?;
	let mut images = Vec::new();
	for image_ref in doc.page_images()? {
		doc.convert_image(image_ref, &mut images)?;
	}
	if images.is_empty() {
		return Err("o PDF não tem imagens".into());
	}
	Ok(images)
}

// ---------------------------------------------------------------------------
// Objetos
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Obj {
	Null,
	Bool(bool),
	Int(i64),
	Real(f64),
	Name(String),
	Str,
	Array(Vec<Obj>),
	Dict(Dict),
	Ref(u32),
}

type Dict = Vec<(String, Obj)>;

fn dict_get<'a>(dict: &'a Dict, key: &str) -> Option<&'a Obj> {
	dict.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

impl Obj {
	fn as_int(&self) -> Option<i64> {
		match self {
			Obj::Int(n) => Some(*n),
			Obj::Real(n) => Some(*n as i64),
			_ => None,
		}
	}
	fn as_name(&self) -> Option<&str> {
		match self {
			Obj::Name(n) => Some(n),
			_ => None,
		}
	}
}

/// Um objeto lido: o valor e, se for um stream, onde estão os bytes dele.
#[derive(Debug, Clone)]
struct Loaded {
	value: Obj,
	stream: Option<StreamData>,
}

#[derive(Debug, Clone)]
enum StreamData {
	/// Trecho do arquivo original.
	Span(usize, usize),
}

// ---------------------------------------------------------------------------
// Analisador léxico
// ---------------------------------------------------------------------------

struct Lexer<'a> {
	data: &'a [u8],
	pos: usize,
}

fn is_whitespace(c: u8) -> bool {
	matches!(c, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0')
}

fn is_delimiter(c: u8) -> bool {
	matches!(
		c,
		b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
	)
}

impl<'a> Lexer<'a> {
	fn new(data: &'a [u8], pos: usize) -> Self {
		Self { data, pos }
	}

	fn peek(&self) -> Option<u8> {
		self.data.get(self.pos).copied()
	}

	fn skip_ws(&mut self) {
		while let Some(c) = self.peek() {
			if is_whitespace(c) {
				self.pos += 1;
			} else if c == b'%' {
				while let Some(c) = self.peek() {
					if c == b'\r' || c == b'\n' {
						break;
					}
					self.pos += 1;
				}
			} else {
				break;
			}
		}
	}

	fn regular_token(&mut self) -> &'a [u8] {
		let start = self.pos;
		while let Some(c) = self.peek() {
			if is_whitespace(c) || is_delimiter(c) {
				break;
			}
			self.pos += 1;
		}
		&self.data[start..self.pos]
	}

	fn starts_with(&self, s: &[u8]) -> bool {
		self.data[self.pos.min(self.data.len())..].starts_with(s)
	}

	fn parse_value(&mut self, depth: usize) -> PdfResult<Obj> {
		if depth > MAX_DEPTH {
			return Err("objeto aninhado demais".into());
		}
		self.skip_ws();
		let Some(c) = self.peek() else {
			return Err("fim inesperado do PDF".into());
		};
		match c {
			b'/' => {
				self.pos += 1;
				let raw = self.regular_token();
				Ok(Obj::Name(decode_name(raw)))
			}
			b'<' if self.starts_with(b"<<") => {
				self.pos += 2;
				let mut dict = Dict::new();
				loop {
					self.skip_ws();
					if self.starts_with(b">>") {
						self.pos += 2;
						break;
					}
					let key = match self.parse_value(depth + 1)? {
						Obj::Name(n) => n,
						_ => return Err("chave de dicionário inválida".into()),
					};
					let value = self.parse_value_or_ref(depth + 1)?;
					dict.push((key, value));
				}
				Ok(Obj::Dict(dict))
			}
			b'<' => {
				while let Some(c) = self.peek() {
					self.pos += 1;
					if c == b'>' {
						break;
					}
				}
				Ok(Obj::Str)
			}
			b'(' => {
				self.pos += 1;
				let mut level = 1;
				while let Some(c) = self.peek() {
					self.pos += 1;
					match c {
						b'\\' => self.pos += 1,
						b'(' => level += 1,
						b')' => {
							level -= 1;
							if level == 0 {
								break;
							}
						}
						_ => {}
					}
				}
				Ok(Obj::Str)
			}
			b'[' => {
				self.pos += 1;
				let mut items = Vec::new();
				loop {
					self.skip_ws();
					match self.peek() {
						Some(b']') => {
							self.pos += 1;
							break;
						}
						None => return Err("array sem fim".into()),
						_ => items.push(self.parse_value_or_ref(depth + 1)?),
					}
				}
				Ok(Obj::Array(items))
			}
			_ => {
				let token = self.regular_token();
				if token.is_empty() {
					// Delimitador solto (ex.: `)` ou `}`): ignora para não travar.
					self.pos += 1;
					return Ok(Obj::Null);
				}
				Ok(match token {
					b"true" => Obj::Bool(true),
					b"false" => Obj::Bool(false),
					b"null" => Obj::Null,
					_ => parse_number(token).unwrap_or(Obj::Null),
				})
			}
		}
	}

	/// Lê um valor; se for `N G R`, devolve uma referência.
	fn parse_value_or_ref(&mut self, depth: usize) -> PdfResult<Obj> {
		let value = self.parse_value(depth)?;
		if let Obj::Int(num) = value {
			let save = self.pos;
			self.skip_ws();
			if self.peek().is_some_and(|c| c.is_ascii_digit()) {
				let generation = self.regular_token();
				if generation.iter().all(u8::is_ascii_digit) {
					self.skip_ws();
					if self.peek() == Some(b'R')
						&& self
							.data
							.get(self.pos + 1)
							.is_none_or(|c| is_whitespace(*c) || is_delimiter(*c))
					{
						self.pos += 1;
						return Ok(Obj::Ref(num as u32));
					}
				}
			}
			self.pos = save;
		}
		Ok(value)
	}
}

fn parse_number(token: &[u8]) -> Option<Obj> {
	let s = core::str::from_utf8(token).ok()?;
	if let Ok(n) = s.parse::<i64>() {
		return Some(Obj::Int(n));
	}
	s.parse::<f64>().ok().map(Obj::Real)
}

fn decode_name(raw: &[u8]) -> String {
	let mut out = Vec::with_capacity(raw.len());
	let mut i = 0;
	while i < raw.len() {
		if raw[i] == b'#'
			&& i + 2 < raw.len()
			&& let Ok(hex) = core::str::from_utf8(&raw[i + 1..i + 3])
			&& let Ok(byte) = u8::from_str_radix(hex, 16)
		{
			out.push(byte);
			i += 3;
			continue;
		}
		out.push(raw[i]);
		i += 1;
	}
	String::from_utf8_lossy(&out).to_string()
}

// ---------------------------------------------------------------------------
// Documento
// ---------------------------------------------------------------------------

struct Document<'a> {
	data: &'a [u8],
	/// Objetos soltos no arquivo: número -> posição de `N G obj`.
	offsets: BTreeMap<u32, usize>,
	/// Objetos dentro de object streams, já lidos.
	compressed: BTreeMap<u32, Obj>,
}

impl<'a> Document<'a> {
	fn parse(data: &'a [u8]) -> PdfResult<Self> {
		if !data.starts_with(b"%PDF") {
			return Err("o arquivo não é um PDF".into());
		}
		let mut doc = Document {
			data,
			offsets: scan_objects(data),
			compressed: BTreeMap::new(),
		};
		if doc.offsets.is_empty() {
			return Err("PDF sem objetos".into());
		}
		doc.load_object_streams();
		Ok(doc)
	}

	/// Lê um objeto solto pela posição de `N G obj`.
	fn load_at(&self, offset: usize) -> PdfResult<Loaded> {
		let mut lx = Lexer::new(self.data, offset);
		lx.regular_token(); // N
		lx.skip_ws();
		lx.regular_token(); // G
		lx.skip_ws();
		if !lx.starts_with(b"obj") {
			return Err("objeto malformado".into());
		}
		lx.pos += 3;
		let value = lx.parse_value_or_ref(0)?;
		lx.skip_ws();
		let mut stream = None;
		if lx.starts_with(b"stream") {
			let mut start = lx.pos + 6;
			if self.data.get(start) == Some(&b'\r') {
				start += 1;
			}
			if self.data.get(start) == Some(&b'\n') {
				start += 1;
			}
			let declared = match &value {
				Obj::Dict(d) => dict_get(d, "Length").and_then(|l| self.resolve_int(l)),
				_ => None,
			};
			// Confia no /Length só se logo depois vier `endstream`; senão procura o marcador.
			let end = declared
				.and_then(|len| usize::try_from(len).ok())
				.map(|len| start + len)
				.filter(|&end| {
					end <= self.data.len() && {
						let mut after = Lexer::new(self.data, end);
						after.skip_ws();
						after.starts_with(b"endstream")
					}
				})
				.or_else(|| {
					find(&self.data[start..], b"endstream")
						.map(|p| trim_eol(self.data, start, start + p))
				})
				.ok_or("stream sem fim")?;
			stream = Some(StreamData::Span(start, end));
		}
		Ok(Loaded { value, stream })
	}

	fn load(&self, num: u32) -> PdfResult<Loaded> {
		if let Some(&offset) = self.offsets.get(&num) {
			return self.load_at(offset);
		}
		if let Some(value) = self.compressed.get(&num) {
			return Ok(Loaded {
				value: value.clone(),
				stream: None,
			});
		}
		Err(format!("objeto {num} não encontrado"))
	}

	fn resolve(&self, obj: &Obj) -> PdfResult<Obj> {
		let mut current = obj.clone();
		for _ in 0..MAX_DEPTH {
			match current {
				Obj::Ref(num) => current = self.load(num)?.value,
				other => return Ok(other),
			}
		}
		Err("referência circular".into())
	}

	fn resolve_int(&self, obj: &Obj) -> Option<i64> {
		self.resolve(obj).ok()?.as_int()
	}

	fn resolve_dict(&self, obj: &Obj) -> Option<Dict> {
		match self.resolve(obj).ok()? {
			Obj::Dict(d) => Some(d),
			_ => None,
		}
	}

	fn stream_bytes(&self, stream: &StreamData) -> &'a [u8] {
		match stream {
			StreamData::Span(start, end) => &self.data[*start..*end],
		}
	}

	/// Bytes de um stream com os filtros de compressão aplicados (só Flate).
	fn decoded_stream(&self, dict: &Dict, stream: &StreamData) -> PdfResult<Vec<u8>> {
		let raw = self.stream_bytes(stream);
		let filters = filter_names(
			dict_get(dict, "Filter")
				.map(|f| self.resolve(f))
				.transpose()?,
		);
		match filters.as_slice() {
			[] => Ok(raw.to_vec()),
			[f] if f == "FlateDecode" => inflate_all(raw),
			_ => Err(format!("filtro não suportado: {filters:?}")),
		}
	}

	/// Abre os object streams (`/Type /ObjStm`) e guarda os objetos de dentro deles.
	fn load_object_streams(&mut self) {
		let offsets: Vec<usize> = self.offsets.values().copied().collect();
		for offset in offsets {
			let Ok(Loaded {
				value: Obj::Dict(dict),
				stream: Some(stream),
			}) = self.load_at(offset)
			else {
				continue;
			};
			if dict_get(&dict, "Type").and_then(Obj::as_name) != Some("ObjStm") {
				continue;
			}
			let (Some(n), Some(first)) = (
				dict_get(&dict, "N").and_then(|v| self.resolve_int(v)),
				dict_get(&dict, "First").and_then(|v| self.resolve_int(v)),
			) else {
				continue;
			};
			let Ok(content) = self.decoded_stream(&dict, &stream) else {
				continue;
			};
			let mut header = Lexer::new(&content, 0);
			let mut entries = Vec::new();
			for _ in 0..n {
				let (Ok(Obj::Int(num)), Ok(Obj::Int(off))) =
					(header.parse_value(0), header.parse_value(0))
				else {
					break;
				};
				entries.push((num as u32, first as usize + off as usize));
			}
			for (num, off) in entries {
				if self.offsets.contains_key(&num) {
					continue; // a versão solta (mais nova) tem prioridade
				}
				if let Ok(value) = Lexer::new(&content, off).parse_value_or_ref(0) {
					self.compressed.insert(num, value);
				}
			}
		}
	}

	fn catalog(&self) -> PdfResult<Dict> {
		// O catálogo é o último objeto `/Type /Catalog` (atualizações incrementais vêm depois).
		let mut found = None;
		for (&num, _) in self.offsets.iter() {
			if let Ok(Loaded {
				value: Obj::Dict(d),
				..
			}) = self.load(num)
				&& dict_get(&d, "Type").and_then(Obj::as_name) == Some("Catalog")
			{
				found = Some(d);
			}
		}
		if found.is_none() {
			for value in self.compressed.values() {
				if let Obj::Dict(d) = value
					&& dict_get(d, "Type").and_then(Obj::as_name) == Some("Catalog")
				{
					found = Some(d.clone());
				}
			}
		}
		found.ok_or_else(|| "catálogo do PDF não encontrado".into())
	}

	/// Referências das imagens de cada página, na ordem de leitura.
	fn page_images(&self) -> PdfResult<Vec<u32>> {
		let catalog = self.catalog()?;
		let pages = dict_get(&catalog, "Pages").ok_or("PDF sem páginas")?;
		let mut out = Vec::new();
		self.walk_pages(pages, None, 0, &mut out)?;
		Ok(out)
	}

	fn walk_pages(
		&self,
		node: &Obj,
		inherited_resources: Option<&Obj>,
		depth: usize,
		out: &mut Vec<u32>,
	) -> PdfResult<()> {
		if depth > MAX_DEPTH {
			return Err("árvore de páginas profunda demais".into());
		}
		let dict = self.resolve_dict(node).ok_or("nó de página inválido")?;
		let resources = dict_get(&dict, "Resources").or(inherited_resources);
		match dict_get(&dict, "Type").and_then(Obj::as_name) {
			Some("Pages") => {
				if let Some(Obj::Array(kids)) = dict_get(&dict, "Kids")
					.map(|k| self.resolve(k))
					.transpose()?
				{
					for kid in &kids {
						self.walk_pages(kid, resources, depth + 1, out)?;
					}
				}
			}
			_ => {
				let order = self.content_draw_order(&dict);
				if let Some(resources) = resources {
					self.collect_images(resources, &order, depth + 1, out);
				}
			}
		}
		Ok(())
	}

	/// Nomes de XObjects na ordem em que o conteúdo da página os desenha (`/Nome Do`).
	fn content_draw_order(&self, page: &Dict) -> Vec<String> {
		let mut contents = Vec::new();
		match dict_get(page, "Contents").map(|c| self.resolve(c)) {
			Some(Ok(Obj::Array(items))) => contents.extend(items),
			Some(Ok(_)) => contents.extend(dict_get(page, "Contents").cloned()),
			_ => {}
		}
		let mut names = Vec::new();
		for item in contents {
			let Obj::Ref(num) = item else { continue };
			let Ok(Loaded {
				value: Obj::Dict(dict),
				stream: Some(stream),
			}) = self.load(num)
			else {
				continue;
			};
			let Ok(bytes) = self.decoded_stream(&dict, &stream) else {
				continue;
			};
			// Operandos vêm antes do operador: guarda o último nome e o usa no `Do`.
			let mut lx = Lexer::new(&bytes, 0);
			let mut last_name: Option<String> = None;
			loop {
				lx.skip_ws();
				let Some(c) = lx.peek() else { break };
				match c {
					b'/' => match lx.parse_value(0) {
						Ok(Obj::Name(n)) => last_name = Some(n),
						_ => break,
					},
					b'(' | b'[' | b'<' => {
						if lx.parse_value(0).is_err() {
							break;
						}
					}
					c if is_delimiter(c) => lx.pos += 1,
					_ => {
						let token = lx.regular_token();
						if token == b"Do" {
							names.extend(last_name.take());
						} else if token == b"BI" {
							// imagem embutida: pula os dados binários até `EI`
							match find(&bytes[lx.pos..], b"EI") {
								Some(p) => lx.pos += p + 2,
								None => break,
							}
						}
					}
				}
			}
		}
		names
	}

	fn collect_images(&self, resources: &Obj, order: &[String], depth: usize, out: &mut Vec<u32>) {
		if depth > MAX_DEPTH {
			return;
		}
		let Some(resources) = self.resolve_dict(resources) else {
			return;
		};
		let Some(xobjects) = dict_get(&resources, "XObject").and_then(|x| self.resolve_dict(x))
		else {
			return;
		};

		// Primeiro na ordem desenhada; depois o que sobrou, na ordem do dicionário.
		let mut names: Vec<&String> = order
			.iter()
			.filter(|n| xobjects.iter().any(|(k, _)| k == *n))
			.collect();
		for (k, _) in &xobjects {
			if !names.contains(&k) {
				names.push(k);
			}
		}
		let mut seen = Vec::new();
		for name in names {
			if seen.contains(&name) {
				continue;
			}
			seen.push(name);
			let Some(Obj::Ref(num)) = dict_get(&xobjects, name).cloned() else {
				continue;
			};
			let Ok(Loaded {
				value: Obj::Dict(dict),
				..
			}) = self.load(num)
			else {
				continue;
			};
			match dict_get(&dict, "Subtype").and_then(Obj::as_name) {
				Some("Image") => out.push(num),
				Some("Form") => {
					if let Some(inner) = dict_get(&dict, "Resources") {
						let inner_order = Vec::new();
						self.collect_images(inner, &inner_order, depth + 1, out);
					}
				}
				_ => {}
			}
		}
	}

	/// Converte uma imagem do PDF para bytes que o app sabe abrir.
	fn convert_image(&self, num: u32, out: &mut Vec<PdfImage>) -> PdfResult<()> {
		let Loaded {
			value: Obj::Dict(dict),
			stream: Some(stream),
		} = self.load(num)?
		else {
			return Err("imagem sem dados".into());
		};
		let filters = filter_names(
			dict_get(&dict, "Filter")
				.map(|f| self.resolve(f))
				.transpose()?,
		);
		let raw = self.stream_bytes(&stream);
		let names: Vec<&str> = filters.iter().map(String::as_str).collect();
		match names.as_slice() {
			["DCTDecode"] | ["JPXDecode"] => out.push(PdfImage::Encoded(raw.to_vec())),
			["FlateDecode", "DCTDecode"] | ["FlateDecode", "JPXDecode"] => {
				out.push(PdfImage::Encoded(inflate_all(raw)?))
			}
			["FlateDecode"] => self.raw_to_png(&dict, raw, out)?,
			_ => return Err(format!("imagem em formato não suportado: {filters:?}")),
		}
		Ok(())
	}

	/// Pixels crus comprimidos com Flate -> fatias PNG.
	fn raw_to_png(&self, dict: &Dict, raw: &[u8], out: &mut Vec<PdfImage>) -> PdfResult<()> {
		let int = |key: &str| dict_get(dict, key).and_then(|v| self.resolve_int(v));
		let width = int("Width").ok_or("imagem sem largura")? as usize;
		let height = int("Height").ok_or("imagem sem altura")? as usize;
		let bits = int("BitsPerComponent").unwrap_or(8);
		if bits != 8 {
			return Err(format!("imagem com {bits} bits por cor não suportada"));
		}
		let components = self.color_components(dict_get(dict, "ColorSpace"))?;

		let params = dict_get(dict, "DecodeParms").and_then(|p| match self.resolve(p).ok()? {
			Obj::Array(items) => items.first().and_then(|i| self.resolve_dict(i)),
			Obj::Dict(d) => Some(d),
			_ => None,
		});
		let predictor = params
			.as_ref()
			.and_then(|p| dict_get(p, "Predictor"))
			.and_then(|v| self.resolve_int(v))
			.unwrap_or(1);
		let png_rows = match predictor {
			1 => false,
			10..=15 => true,
			other => return Err(format!("preditor {other} não suportado")),
		};

		let row_len = width * components;
		let input_row = row_len + usize::from(png_rows);
		let color_type = if components == 3 { 2 } else { 0 };

		let mut inflater = InflateState::new_boxed(DataFormat::Zlib);
		let mut pending: Vec<u8> = Vec::new();
		let mut chunk = vec![0u8; 64 * 1024];
		let mut consumed = 0;
		let mut prev = vec![0u8; row_len];
		let mut row = vec![0u8; row_len];
		let mut rows_done = 0;
		let mut slice: Vec<u8> = Vec::new();
		let mut slice_rows = 0;
		let mut finished = false;

		while rows_done < height {
			// Junta bytes descomprimidos até ter pelo menos uma linha.
			while pending.len() < input_row && !finished {
				let result = inflate(&mut inflater, &raw[consumed..], &mut chunk, MZFlush::None);
				consumed += result.bytes_consumed;
				pending.extend_from_slice(&chunk[..result.bytes_written]);
				match result.status {
					Ok(MZStatus::StreamEnd) => finished = true,
					Ok(_) if result.bytes_consumed == 0 && result.bytes_written == 0 => {
						finished = true
					}
					Ok(_) => {}
					Err(_) => return Err("falha ao descomprimir a imagem".into()),
				}
			}
			if pending.len() < input_row {
				break; // dados acabaram antes da altura declarada
			}

			let mut taken = 0;
			while rows_done < height && pending.len() - taken >= input_row {
				let line = &pending[taken..taken + input_row];
				if png_rows {
					unfilter_row(line[0], &line[1..], &prev, &mut row, components)?;
				} else {
					row.copy_from_slice(line);
				}
				slice.push(0); // filtro PNG "None"
				slice.extend_from_slice(&row);
				core::mem::swap(&mut prev, &mut row);
				taken += input_row;
				rows_done += 1;
				slice_rows += 1;
				if slice_rows == SLICE_ROWS {
					out.push(PdfImage::Encoded(encode_png(
						width, slice_rows, color_type, &slice,
					)));
					slice.clear();
					slice_rows = 0;
				}
			}
			pending.drain(..taken);
		}
		if slice_rows > 0 {
			out.push(PdfImage::Encoded(encode_png(
				width, slice_rows, color_type, &slice,
			)));
		}
		if rows_done == 0 {
			return Err("imagem vazia".into());
		}
		Ok(())
	}

	fn color_components(&self, space: Option<&Obj>) -> PdfResult<usize> {
		let space = match space {
			Some(s) => self.resolve(s)?,
			None => return Ok(3),
		};
		match &space {
			Obj::Name(n) => match n.as_str() {
				"DeviceRGB" | "CalRGB" => Ok(3),
				"DeviceGray" | "CalGray" => Ok(1),
				other => Err(format!("espaço de cor {other} não suportado")),
			},
			Obj::Array(items) => match items.first().and_then(Obj::as_name) {
				Some("ICCBased") => {
					let n = match items.get(1) {
						Some(Obj::Ref(num)) => match self.load(*num)?.value {
							Obj::Dict(d) => dict_get(&d, "N").and_then(|v| self.resolve_int(v)),
							_ => None,
						},
						_ => None,
					};
					match n {
						Some(3) => Ok(3),
						Some(1) => Ok(1),
						other => Err(format!(
							"perfil de cor com {other:?} componentes não suportado"
						)),
					}
				}
				Some("CalRGB") => Ok(3),
				Some("CalGray") => Ok(1),
				other => Err(format!("espaço de cor {other:?} não suportado")),
			},
			_ => Err("espaço de cor inválido".into()),
		}
	}
}

/// Posições de todos os `N G obj` do arquivo; a última ocorrência de cada número vence.
fn scan_objects(data: &[u8]) -> BTreeMap<u32, usize> {
	let mut map = BTreeMap::new();
	let mut i = 0;
	while let Some(p) = find(&data[i..], b"obj") {
		let at = i + p;
		i = at + 3;
		// precisa de "N G " antes e não pode ser "endobj"
		if at >= 4 && &data[at - 3..at] == b"end" {
			continue;
		}
		if !data
			.get(at + 3)
			.is_none_or(|c| is_whitespace(*c) || is_delimiter(*c))
		{
			continue;
		}
		let mut j = at;
		let skip_ws_back = |j: &mut usize| {
			while *j > 0 && is_whitespace(data[*j - 1]) {
				*j -= 1;
			}
		};
		let read_int_back = |j: &mut usize| -> Option<u32> {
			let end = *j;
			while *j > 0 && data[*j - 1].is_ascii_digit() {
				*j -= 1;
			}
			if *j == end {
				return None;
			}
			core::str::from_utf8(&data[*j..end]).ok()?.parse().ok()
		};
		skip_ws_back(&mut j);
		if read_int_back(&mut j).is_none() {
			continue;
		}
		skip_ws_back(&mut j);
		let Some(num) = read_int_back(&mut j) else {
			continue;
		};
		if j > 0 && !is_whitespace(data[j - 1]) && !is_delimiter(data[j - 1]) {
			continue;
		}
		map.insert(num, j);
	}
	map
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
	if needle.is_empty() || haystack.len() < needle.len() {
		return None;
	}
	haystack.windows(needle.len()).position(|w| w == needle)
}

fn trim_eol(data: &[u8], start: usize, mut end: usize) -> usize {
	while end > start && (data[end - 1] == b'\n' || data[end - 1] == b'\r') {
		end -= 1;
	}
	end
}

fn filter_names(filter: Option<Obj>) -> Vec<String> {
	match filter {
		Some(Obj::Name(n)) => vec![n],
		Some(Obj::Array(items)) => items
			.into_iter()
			.filter_map(|i| i.as_name().map(String::from))
			.collect(),
		_ => Vec::new(),
	}
}

fn inflate_all(raw: &[u8]) -> PdfResult<Vec<u8>> {
	decompress_to_vec_zlib(raw)
		.or_else(|_| decompress_to_vec(raw))
		.map_err(|_| "falha ao descomprimir o PDF".into())
}

/// Desfaz um filtro de linha PNG (preditores 10–15 do PDF).
fn unfilter_row(filter: u8, line: &[u8], prev: &[u8], out: &mut [u8], bpp: usize) -> PdfResult<()> {
	for i in 0..line.len() {
		let a = if i >= bpp { out[i - bpp] } else { 0 };
		let b = prev[i];
		let c = if i >= bpp { prev[i - bpp] } else { 0 };
		let x = line[i];
		out[i] = match filter {
			0 => x,
			1 => x.wrapping_add(a),
			2 => x.wrapping_add(b),
			3 => x.wrapping_add(((a as u16 + b as u16) / 2) as u8),
			4 => x.wrapping_add(paeth(a, b, c)),
			other => return Err(format!("filtro PNG {other} inválido")),
		};
	}
	Ok(())
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
	let p = a as i16 + b as i16 - c as i16;
	let pa = (p - a as i16).abs();
	let pb = (p - b as i16).abs();
	let pc = (p - c as i16).abs();
	if pa <= pb && pa <= pc {
		a
	} else if pb <= pc {
		b
	} else {
		c
	}
}

/// Monta um PNG a partir de linhas já com o byte de filtro.
fn encode_png(width: usize, height: usize, color_type: u8, filtered_rows: &[u8]) -> Vec<u8> {
	let compressed = compress_to_vec_zlib(filtered_rows, 1);
	let mut png = Vec::with_capacity(compressed.len() + 64);
	png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

	let mut ihdr = Vec::with_capacity(13);
	ihdr.extend_from_slice(&(width as u32).to_be_bytes());
	ihdr.extend_from_slice(&(height as u32).to_be_bytes());
	ihdr.extend_from_slice(&[8, color_type, 0, 0, 0]);
	write_chunk(&mut png, b"IHDR", &ihdr);
	write_chunk(&mut png, b"IDAT", &compressed);
	write_chunk(&mut png, b"IEND", &[]);
	png
}

fn write_chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
	png.extend_from_slice(&(data.len() as u32).to_be_bytes());
	png.extend_from_slice(kind);
	png.extend_from_slice(data);
	let mut crc = crc32_update(0xFFFF_FFFF, kind);
	crc = crc32_update(crc, data);
	png.extend_from_slice(&(crc ^ 0xFFFF_FFFF).to_be_bytes());
}

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
	for &byte in data {
		crc ^= byte as u32;
		for _ in 0..8 {
			crc = if crc & 1 != 0 {
				0xEDB8_8320 ^ (crc >> 1)
			} else {
				crc >> 1
			};
		}
	}
	crc
}
