#!/usr/bin/env python3
"""Gera uma fonte nova a partir do link de um site Madara ou MangaThemesia.

Passos:
  1. Descobre o tema com o detector (`detect_theme.py`); só segue com um tema que
     tem template testado (ver `THEMES`) e site em português.
  2. Testa o site pelo mesmo caminho do template: lista, obra, capítulos e imagens.
  3. Cria `sources/pt-br.<id>/` a partir da estrutura de uma fonte do mesmo tema.
  4. Acrescenta a fonte ao `.github/health-check.json` e ao README, como "em teste".

Uso:
    python .github/scripts/generate_source.py https://exemplo.com
        [--id exemplo] [--nome "Exemplo"] [--classificacao 0|1|2]
        [--icone URL_OU_ARQUIVO] [--resumo resumo.md] [--sem-teste]

Precisa do Pillow para o ícone (`pip install pillow`).

Saída (código): 0 fonte criada; 1 não deu para criar (o motivo vai no resumo).
"""

from __future__ import annotations

import argparse
import io
import json
import os
import re
import shutil
import sys
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import detect_theme  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SOURCES = ROOT / "sources"
HEALTH_CHECK = ROOT / ".github" / "health-check.json"
README = ROOT / "README.md"
ICON_SIZE = 128
TIMEOUT = 30
# Mesmo User-Agent dos templates.
USER_AGENT = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36"
)
# Sinais fortes de site adulto (18+) e gêneros que quase todo site lista no menu (17+).
ADULT_WORDS = re.compile(r"hentai|\+18\b|\b18\+|nsfw|pornô|porn\b", re.I)
SUGGESTIVE_WORDS = re.compile(r"ecchi|adulto|adult\b|smut|mature", re.I)
BADGE_TESTING = "![em teste](https://img.shields.io/badge/em%20teste-yellow)"


@dataclass(frozen=True)
class ThemeInfo:
    # Crate do template e o tipo que envolve a fonte (ex.: madara::Madara).
    crate: str
    wrapper: str
    # Fonte do mesmo tema de onde vêm o Cargo.toml, o Cargo.lock e o .cargo/config.toml.
    reference: str
    # Lista usada no teste e na verificação diária ({path} = caminho das obras).
    list_path: str
    # Trecho que a verificação diária espera na lista.
    marker: str


THEMES = {
    "madara": ThemeInfo(
        crate="madara",
        wrapper="Madara",
        reference="pt-br.mangalivre",
        list_path="/{path}/?m_orderby=latest",
        marker="page-item-detail",
    ),
    "mangathemesia": ThemeInfo(
        crate="mangathemesia",
        wrapper="MangaThemesia",
        reference="pt-br.tsundoku",
        list_path="/{path}/?order=update",
        marker='class="bsx"',
    ),
}


class Failure(Exception):
    """Motivo para não criar a fonte; vai para o resumo."""


@dataclass
class Report:
    lines: list[str] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)

    def step(self, ok: bool, text: str) -> None:
        self.lines.append(f"- {'✅' if ok else '❌'} {text}")
        print(f"[{'ok' if ok else 'falhou'}] {text}")

    def warn(self, text: str) -> None:
        self.warnings.append(text)
        print(f"[aviso] {text}")


# ---------------------------------------------------------------------------
# Rede
# ---------------------------------------------------------------------------


def http(url: str, *, data: bytes | None = None, referer: str | None = None,
         ajax: bool = False) -> tuple[int, bytes]:
    headers = {"User-Agent": USER_AGENT}
    if referer:
        headers["Referer"] = referer
    if ajax:
        headers["X-Requested-With"] = "XMLHttpRequest"
    if data is not None:
        headers["Content-Type"] = "application/x-www-form-urlencoded; charset=UTF-8"
    request = urllib.request.Request(url, data=data, headers=headers,
                                     method="POST" if data is not None else "GET")
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()
    except (urllib.error.URLError, TimeoutError, OSError) as error:
        raise Failure(f"{url} não respondeu ({getattr(error, 'reason', error)})") from error


def text(url: str, **kwargs) -> tuple[int, str]:
    status, body = http(url, **kwargs)
    return status, body.decode("utf-8", errors="replace")


# ---------------------------------------------------------------------------
# Teste rápido do site, imitando o template Madara
# ---------------------------------------------------------------------------


def first_href(html: str, pattern: str) -> str | None:
    match = re.search(pattern, html, re.S)
    return match.group(1).strip() if match else None


def absolute(base_url: str, href: str) -> str:
    return urllib.parse.urljoin(base_url + "/", href)


def smoke_madara(base_url: str, source_path: str, report: Report) -> None:
    listing = f"{base_url}/{source_path}/?m_orderby=latest"
    status, html = text(listing, referer=base_url)
    cards = len(re.findall(r'class="[^"]*\b(page-item-detail|c-tabs-item__content)\b', html))
    if status != 200 or not cards:
        report.step(False, f"Lista `{listing}`: HTTP {status}, {cards} obras")
        raise Failure("a lista de obras não carregou; o caminho das obras pode ser outro (use --caminho)")
    report.step(True, f"Lista `{listing}`: {cards} obras")

    manga = first_href(html, r'post-title[^>]*>\s*(?:<h\d[^>]*>\s*)?<a[^>]+href="([^"]+)"')
    if not manga:
        report.step(False, "Nenhum link de obra na lista")
        raise Failure("não achei o link das obras na lista")
    manga = absolute(base_url, manga)
    status, page = text(manga, referer=listing)
    if status != 200:
        report.step(False, f"Obra `{manga}`: HTTP {status}")
        raise Failure("a página da obra não abriu")

    chapters_html, how = page, "na página"
    if "wp-manga-chapter" not in page or "<li" not in page:
        how = "AJAX novo"
        _, chapters_html = text(manga.rstrip("/") + "/ajax/chapters/", data=b"",
                                referer=manga, ajax=True)
        if "wp-manga-chapter" not in chapters_html:
            how = "AJAX antigo"
            manga_id = first_href(page, r'id="manga-chapters-holder"[^>]*data-id="(\d+)"') or \
                first_href(page, r'class="rating-post-id"[^>]*value="(\d+)"')
            chapters_html = ""
            if manga_id:
                _, chapters_html = text(
                    f"{base_url}/wp-admin/admin-ajax.php",
                    data=f"action=manga_get_chapters&manga={manga_id}".encode(),
                    referer=manga, ajax=True)
    count = len(re.findall(r'class="[^"]*\bwp-manga-chapter\b', chapters_html))
    if not count:
        report.step(False, f"Obra `{manga}`: nenhum capítulo")
        raise Failure("a obra abriu, mas os capítulos não carregaram")
    report.step(True, f"Obra `{manga}`: {count} capítulos ({how})")

    chapter = first_href(chapters_html, r'wp-manga-chapter[^"]*"[^>]*>\s*<a[^>]+href="([^"]+)"')
    if not chapter:
        report.warn("Não achei o link do primeiro capítulo para testar as imagens.")
        return
    chapter = absolute(base_url, chapter)
    status, reader = text(chapter, referer=manga)
    images = len(re.findall(r'wp-manga-chapter-img|class="page-break', reader))
    if status != 200 or not images:
        report.step(False, f"Capítulo `{chapter}`: HTTP {status}, {images} imagens")
        report.warn("O capítulo não trouxe imagens: o site pode usar leitor próprio ou "
                    "exigir login. Teste no app antes de aprovar.")
        return
    report.step(True, f"Capítulo `{chapter}`: {images} imagens")


def smoke_mangathemesia(base_url: str, source_path: str, report: Report) -> None:
    listing = f"{base_url}/{source_path}/?order=update"
    status, html = text(listing, referer=base_url)
    cards = len(re.findall(r'class="bsx"', html))
    if status != 200 or not cards:
        report.step(False, f"Lista `{listing}`: HTTP {status}, {cards} obras")
        raise Failure("a lista de obras não carregou; o caminho das obras pode ser outro (use --caminho)")
    report.step(True, f"Lista `{listing}`: {cards} obras")

    manga = first_href(html, r'class="bsx"[^>]*>\s*<a[^>]+href="([^"]+)"')
    if not manga:
        report.step(False, "Nenhum link de obra na lista")
        raise Failure("não achei o link das obras na lista")
    manga = absolute(base_url, manga)
    status, page = text(manga, referer=listing)
    if status != 200:
        report.step(False, f"Obra `{manga}`: HTTP {status}")
        raise Failure("a página da obra não abriu")
    chapters_html = page[page.find('id="chapterlist"'):] if 'id="chapterlist"' in page else ""
    count = len(re.findall(r"<li\b", chapters_html.split("</ul>")[0])) if chapters_html else 0
    if not count:
        report.step(False, f"Obra `{manga}`: nenhum capítulo")
        raise Failure("a obra abriu, mas os capítulos não foram encontrados")
    report.step(True, f"Obra `{manga}`: {count} capítulos")

    chapter = first_href(chapters_html, r'<a[^>]+href="([^"]+)"')
    if not chapter:
        report.warn("Não achei o link do primeiro capítulo para testar as imagens.")
        return
    chapter = absolute(base_url, chapter)
    status, reader = text(chapter, referer=manga)
    script = reader[reader.find("ts_reader.run"):] if "ts_reader.run" in reader else ""
    images = len(re.findall(r'"https?:\\?/\\?/[^"]+"', script.split("]", 1)[0])) if script else 0
    is_novel = re.search(r'id="readerarea"[^>]*novelarea', reader) is not None
    if status == 200 and is_novel:
        report.step(True, f"Capítulo `{chapter}`: novel (texto)")
        return
    if not images:
        images = len(re.findall(r"<img", reader[reader.find('id="readerarea"'):][:200_000])) \
            if 'id="readerarea"' in reader else 0
    if status != 200 or not images:
        report.step(False, f"Capítulo `{chapter}`: HTTP {status}, {images} imagens")
        report.warn("O capítulo não trouxe imagens: o site pode usar leitor próprio ou "
                    "exigir login. Teste no app antes de aprovar.")
        return
    report.step(True, f"Capítulo `{chapter}`: {images} imagens")


SMOKE_TESTS = {"madara": smoke_madara, "mangathemesia": smoke_mangathemesia}


# ---------------------------------------------------------------------------
# Arquivos da fonte
# ---------------------------------------------------------------------------


def slugify(name: str) -> str:
    ascii_name = unicodedata.normalize("NFKD", name).encode("ascii", "ignore").decode()
    return re.sub(r"[^a-z0-9]", "", ascii_name.lower())


def struct_name(name: str) -> str:
    ascii_name = unicodedata.normalize("NFKD", name).encode("ascii", "ignore").decode()
    words = re.findall(r"[A-Za-z0-9]+", ascii_name)
    result = "".join(w[:1].upper() + w[1:] for w in words) or "Fonte"
    return result if result[0].isalpha() else "Fonte" + result


def make_icon(source: str, destination: Path) -> tuple[int, int]:
    try:
        from PIL import Image
    except ImportError as error:
        raise Failure("o Pillow não está instalado (pip install pillow)") from error

    if re.match(r"^https?://", source):
        status, data = http(source)
        if status != 200 or not data:
            raise Failure(f"não consegui baixar o ícone ({source}, HTTP {status})")
    else:
        data = Path(source).read_bytes()
    try:
        image = Image.open(io.BytesIO(data))
        # Arquivos .ico trazem vários tamanhos: usa o maior.
        if getattr(image, "format", "") == "ICO" and hasattr(image, "ico"):
            biggest = max(image.ico.sizes())
            image = image.ico.getimage(biggest)
        image = image.convert("RGBA")
    except Exception as error:  # noqa: BLE001 - qualquer formato inválido
        raise Failure(f"o ícone não é uma imagem válida ({source})") from error

    # Ícone opaco: o fundo transparente vira branco.
    background = Image.new("RGBA", image.size, (255, 255, 255, 255))
    background.alpha_composite(image)
    # Centraliza num quadrado antes de reduzir, sem distorcer.
    side = max(background.size)
    square = Image.new("RGBA", (side, side), (255, 255, 255, 255))
    square.paste(background, ((side - background.width) // 2, (side - background.height) // 2))
    square.convert("RGB").resize((ICON_SIZE, ICON_SIZE), Image.LANCZOS).save(destination, "PNG")
    return image.size


def write_source(folder: Path, *, theme: ThemeInfo, crate: str, struct: str, source_id: str,
                 name: str, base_url: str, source_path: str, rating: int) -> None:
    reference = SOURCES / theme.reference
    (folder / ".cargo").mkdir(parents=True)
    (folder / "res").mkdir()
    (folder / "src").mkdir()

    shutil.copy(reference / ".cargo" / "config.toml", folder / ".cargo" / "config.toml")
    cargo = (reference / "Cargo.toml").read_text(encoding="utf-8")
    cargo = re.sub(r'^name = ".*"$', f'name = "{crate}"', cargo, count=1, flags=re.M)
    (folder / "Cargo.toml").write_text(cargo, encoding="utf-8", newline="\n")
    lock = (reference / "Cargo.lock").read_text(encoding="utf-8")
    reference_crate = re.search(r'^name = "(.*)"$', (reference / "Cargo.toml").read_text(
        encoding="utf-8"), re.M).group(1)
    lock = lock.replace(f'name = "{reference_crate}"', f'name = "{crate}"')
    (folder / "Cargo.lock").write_text(lock, encoding="utf-8", newline="\n")

    source_json = {
        "info": {
            "id": source_id,
            "name": name,
            "version": 1,
            "url": base_url,
            "contentRating": rating,
            "languages": ["pt-BR"],
            "minAppVersion": "0.7.1",
        },
        "listings": [
            {"id": "latest", "name": "Últimos"},
            {"id": "popular", "name": "Populares"},
            {"id": "new", "name": "Novos"},
        ],
    }
    info = json.dumps(source_json["info"], ensure_ascii=False, indent="\t")
    info = info.replace('[\n\t\t"pt-BR"\n\t]', '["pt-BR"]').replace("\n", "\n\t")
    listings = ",\n".join(
        "\t\t" + json.dumps(item, ensure_ascii=False).replace("{", "{ ", 1)[:-1] + " }"
        for item in source_json["listings"]
    )
    (folder / "res" / "source.json").write_text(
        f'{{\n\t"info": {info},\n\t"listings": [\n{listings}\n\t]\n}}\n',
        encoding="utf-8", newline="\n")
    # Confere que o JSON escrito à mão continua válido.
    json.loads((folder / "res" / "source.json").read_text(encoding="utf-8"))

    path_line = "" if source_path == "manga" else f'\t\t\tsource_path: "{source_path}".into(),\n'
    lib = (
        "#![no_std]\n"
        f"//! Fonte gerada automaticamente para {base_url} (tema {theme.wrapper}).\n"
        "use aidoku::{Source, prelude::*};\n"
        f"use {theme.crate}::{{Impl, {theme.wrapper}, Params}};\n"
        "\n"
        f"struct {struct};\n"
        "\n"
        f"impl Impl for {struct} {{\n"
        "\tfn new() -> Self {\n"
        "\t\tSelf\n"
        "\t}\n"
        "\n"
        "\tfn params(&self) -> Params {\n"
        "\t\tParams {\n"
        f'\t\t\tbase_url: "{base_url}".into(),\n'
        f"{path_line}"
        "\t\t\t..Default::default()\n"
        "\t\t}\n"
        "\t}\n"
        "}\n"
        "\n"
        f"register_source!({theme.wrapper}<{struct}>, ListingProvider, DeepLinkHandler);\n"
    )
    (folder / "src" / "lib.rs").write_text(lib, encoding="utf-8", newline="\n")


def add_health_check(theme: ThemeInfo, source_id: str, name: str, base_url: str,
                     source_path: str) -> None:
    data = json.loads(HEALTH_CHECK.read_text(encoding="utf-8"))
    data[source_id] = {
        "name": name,
        "url": base_url + theme.list_path.format(path=source_path),
        "html": theme.marker,
    }
    data = dict(sorted(data.items()))
    HEALTH_CHECK.write_text(json.dumps(data, ensure_ascii=False, indent="\t") + "\n",
                            encoding="utf-8", newline="\n")


def add_readme_row(source_id: str, name: str) -> None:
    lines = README.read_text(encoding="utf-8").split("\n")
    start = next(i for i, line in enumerate(lines) if line.startswith("| ID"))
    end = start
    while end < len(lines) and lines[end].startswith("|"):
        end += 1

    rows = [[cell.strip() for cell in line.strip("|").split("|")]
            for i, line in enumerate(lines[start:end]) if i != 1]
    rows.append([f"`{source_id}`", name.replace("|", "-"), "v1", "pt-BR", BADGE_TESTING])
    widths = [max(len(row[col]) for row in rows) for col in range(len(rows[0]))]

    def render(cells: list[str]) -> str:
        return "| " + " | ".join(c.ljust(w) for c, w in zip(cells, widths)) + " |"

    table = [render(rows[0]), "| " + " | ".join("-" * w for w in widths) + " |"]
    table += [render(row) for row in rows[1:]]
    lines[start:end] = table
    README.write_text("\n".join(lines), encoding="utf-8", newline="\n")


# ---------------------------------------------------------------------------


def generate(args: argparse.Namespace, report: Report) -> dict[str, object]:
    detected = detect_theme.detect(args.url)
    if detected.status != "ok":
        raise Failure(f"o site não pôde ser analisado: {detected.error}")
    if detected.theme not in THEMES:
        if detected.theme_name:
            supported = " e ".join(sorted(THEMES))
            raise Failure(f"o gerador só cria fontes {supported}, e o site usa {detected.theme_name}")
        raise Failure("o site não usa nenhum tema conhecido; a fonte teria que ser feita à mão")
    theme = THEMES[detected.theme]
    report.step(True, f"Tema {detected.theme_name} reconhecido "
                      f"({detected.scores[detected.theme]} pontos)")

    suggestion = detected.suggestion
    base_url = str(suggestion["url"])
    lang = str(suggestion.get("idioma") or "")
    if lang and not re.match(r"pt|portug", lang, re.I) and not args.forcar_idioma:
        raise Failure(f"o site está em `{lang}`, e o repositório é só de fontes em português "
                      "(use --forcar-idioma se o idioma declarado estiver errado)")

    name = (args.nome or str(suggestion["nome"])).strip()
    crate = slugify(args.id or name)
    if not crate:
        raise Failure("não deu para montar o id a partir do nome; informe --id")
    if crate[0].isdigit():
        crate = "s" + crate
    source_id = f"pt-br.{crate}"
    folder = SOURCES / source_id
    if folder.exists():
        raise Failure(f"já existe uma fonte `{source_id}`")
    for existing in SOURCES.glob("*/res/source.json"):
        info = json.loads(existing.read_text(encoding="utf-8"))["info"]
        if normalize_host(info.get("url", "")) == normalize_host(base_url):
            raise Failure(f"o site já está no repositório como `{info['id']}`")

    source_path = args.caminho or str(suggestion.get("source_path") or "manga")
    if not re.fullmatch(r"[A-Za-z0-9_-]+", source_path):
        raise Failure(f"caminho das obras inválido: {source_path}")

    if not args.sem_teste:
        SMOKE_TESTS[detected.theme](base_url, source_path, report)

    if args.classificacao is not None:
        rating = args.classificacao
    else:
        _, home = text(base_url)
        if ADULT_WORDS.search(home):
            rating = 2
            report.warn("A página inicial menciona conteúdo adulto: classificação 18+ (NSFW). "
                        "Confira antes de aprovar.")
        elif SUGGESTIVE_WORDS.search(home):
            rating = 1
            report.warn("O site tem gêneros como Ecchi ou Adulto: classificação 17+. "
                        "Confira antes de aprovar.")
        else:
            rating = 0

    icon_source = args.icone or str(suggestion["icone"])
    folder.mkdir(parents=True)
    try:
        write_source(folder, theme=theme, crate=crate, struct=struct_name(name), source_id=source_id,
                     name=name, base_url=base_url, source_path=source_path, rating=rating)
        original = make_icon(icon_source, folder / "res" / "icon.png")
    except BaseException:
        shutil.rmtree(folder, ignore_errors=True)
        raise
    if original and min(original) < ICON_SIZE:
        report.warn(f"O ícone do site tem só {original[0]}x{original[1]} e foi ampliado; "
                    "pode ficar borrado.")
    report.step(True, f"Ícone gerado a partir de {icon_source}")

    add_health_check(theme, source_id, name, base_url, source_path)
    add_readme_row(source_id, name)
    report.step(True, f"Fonte criada em `sources/{source_id}`")
    return {
        "id": source_id,
        "nome": name,
        "url": base_url,
        "caminho": source_path,
        "tema": detected.theme_name,
        "classificacao": rating,
        "pasta": f"sources/{source_id}",
    }


def normalize_host(url: str) -> str:
    return urllib.parse.urlsplit(detect_theme.normalize_url(url)).netloc.removeprefix("www.")


RATINGS = {0: "livre", 1: "sugestivo (17+)", 2: "adulto (18+, NSFW)"}


def summary(url: str, result: dict[str, object] | None, error: str | None,
            report: Report) -> str:
    lines = [f"## Nova fonte: {url}", ""]
    if result:
        lines += [
            "| | |",
            "|---|---|",
            f"| ID | `{result['id']}` |",
            f"| Nome | {result['nome']} |",
            f"| Site | {result['url']} |",
            f"| Tema | {result['tema']} |",
            f"| Caminho das obras | `{result['caminho']}` |",
            f"| Classificação | {RATINGS[int(result['classificacao'])]} |",
            "",
        ]
    else:
        lines += [f"**Não foi possível criar a fonte:** {error}.", ""]
    if report.lines:
        lines += ["### Verificações", *report.lines, ""]
    if report.warnings:
        lines += ["### Avisos", *[f"- ⚠️ {w}" for w in report.warnings], ""]
    return "\n".join(lines)


def parse_issue(body: str) -> tuple[str | None, str | None]:
    """Lê o link e o nome do formulário de issue (.github/ISSUE_TEMPLATE/nova-fonte.yml)."""
    fields: dict[str, str] = {}
    for match in re.finditer(r"^###\s+(.+?)\s*$\n(.*?)(?=^###\s|\Z)", body, re.M | re.S):
        value = match.group(2).strip()
        if value and value != "_No response_":
            fields[match.group(1).strip().lower()] = value
    url = next((v for k, v in fields.items() if k.startswith("link")), None)
    if not url:
        # Issue escrita à mão: o primeiro link do texto.
        found = re.search(r"https?://[^\s)>\]]+", body)
        url = found.group(0) if found else None
    if url:
        url = url.split()[0]
    name = next((v.splitlines()[0].strip() for k, v in fields.items() if k.startswith("nome")),
                None)
    return url, name


def main() -> int:
    parser = argparse.ArgumentParser(description="Gera uma fonte a partir do link do site.")
    parser.add_argument("url", nargs="?", help="link do site")
    parser.add_argument("--issue-env", action="store_true",
                        help="lê o link e o nome do texto da issue na variável ISSUE_BODY")
    parser.add_argument("--id", help="id da fonte, sem o pt-br. (padrão: a partir do nome)")
    parser.add_argument("--nome", help="nome da fonte (padrão: o nome do site)")
    parser.add_argument("--caminho", help="caminho das obras no site (padrão: detectado)")
    parser.add_argument("--classificacao", type=int, choices=[0, 1, 2],
                        help="0 livre, 1 sugestivo, 2 adulto (padrão: detectado)")
    parser.add_argument("--icone", help="URL ou arquivo do ícone (padrão: o do site)")
    parser.add_argument("--resumo", help="grava o resumo em Markdown neste arquivo")
    parser.add_argument("--json", help="grava o resultado em JSON neste arquivo")
    parser.add_argument("--sem-teste", action="store_true", help="pula o teste do site")
    parser.add_argument("--forcar-idioma", action="store_true",
                        help="aceita site que não declara português")
    args = parser.parse_args()

    if args.issue_env:
        url, name = parse_issue(os.environ.get("ISSUE_BODY", ""))
        args.url = args.url or url
        args.nome = args.nome or name
    if not args.url or not re.match(r"^(https?://)?[a-z0-9.-]+\.[a-z]{2,}(/\S*)?$", args.url, re.I):
        message = "não encontrei um link de site válido" + (f": {args.url}" if args.url else "")
        print(message)
        if args.resumo:
            Path(args.resumo).write_text(f"**Não foi possível criar a fonte:** {message}.\n",
                                         encoding="utf-8")
        if args.json:
            Path(args.json).write_text(json.dumps({"ok": False, "erro": message}), encoding="utf-8")
        return 1
    if args.nome and (len(args.nome) > 40 or re.search(r'[<>"`|\\{}]', args.nome)):
        args.nome = None

    report = Report()
    result, error = None, None
    try:
        result = generate(args, report)
    except Failure as failure:
        error = str(failure)
        print(f"\nNão foi possível criar a fonte: {error}")

    text_summary = summary(args.url, result, error, report)
    if args.resumo:
        Path(args.resumo).write_text(text_summary, encoding="utf-8")
    if args.json:
        Path(args.json).write_text(
            json.dumps({"ok": result is not None, "erro": error, **(result or {})},
                       ensure_ascii=False, indent=2), encoding="utf-8")
    if result:
        print(f"\nFonte criada: {result['pasta']}")
    return 0 if result else 1


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
