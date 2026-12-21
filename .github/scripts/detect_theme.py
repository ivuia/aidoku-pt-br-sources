#!/usr/bin/env python3
"""Descobre qual tema (CMS) um site de mangá usa, a partir do link.

Baixa a página inicial, procura as marcas de cada tema conhecido e diz se
existe um template no repositório para gerar a fonte. Também sugere os dados
da fonte: nome, idioma, ícone e, no Madara, o caminho das obras.

Uso:
    python .github/scripts/detect_theme.py https://exemplo.com [--json]
    python .github/scripts/detect_theme.py --arquivo pagina.html --url https://exemplo.com

Saída (código):
    0  tema reconhecido e com template pronto
    1  tema reconhecido, mas sem template pronto
    2  tema não reconhecido
    3  o site não respondeu ou bloqueou o acesso
"""

from __future__ import annotations

import argparse
import html as htmllib
import json
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter
from dataclasses import dataclass, field

USER_AGENT = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)
TIMEOUT = 30
# Pontos mínimos para dar o tema como reconhecido.
THRESHOLD = 4


@dataclass
class Theme:
    id: str
    name: str
    # Pasta em templates/, ou None quando ainda não existe template.
    template: str | None
    # Se o template já é usado por alguma fonte (e, portanto, está testado).
    tested: bool
    # (expressão regular, pontos, descrição)
    signals: list[tuple[str, int, str]]
    note: str = ""


THEMES = [
    Theme(
        id="madara",
        name="Madara (WordPress)",
        template="madara",
        tested=True,
        signals=[
            (r"wp-content/themes/madara", 5, "pasta do tema madara"),
            (r"wp-content/plugins/madara-core", 5, "plugin madara-core"),
            (r"page-item-detail", 3, "cards .page-item-detail"),
            (r"c-tabs-item__content", 2, "cards .c-tabs-item__content"),
            (r"wp-manga", 2, "classes wp-manga"),
            (r"manga_get_chapters|ajax/chapters", 2, "carregamento de capítulos do Madara"),
            (r"m_orderby", 1, "parâmetro m_orderby"),
        ],
    ),
    Theme(
        id="mangathemesia",
        name="MangaThemesia / MangaReader (WordPress)",
        template="mangathemesia",
        tested=True,
        signals=[
            (r"wp-content/themes/(mangareader|mangastream|mangathemesia)", 5, "pasta do tema"),
            (r"ts_reader", 4, "leitor ts_reader"),
            (r'class="bsx"', 3, "cards .bsx"),
            (r'class="listupd', 2, "lista .listupd"),
            (r'class="bixbox', 2, "blocos .bixbox"),
            (r'class="utao|class="uta"', 1, "lista .utao"),
        ],
    ),
    Theme(
        id="madtheme",
        name="MadTheme",
        template="madtheme",
        tested=False,
        signals=[
            (r"book-detailed-item", 3, "cards .book-detailed-item"),
            (r'class="book-item', 2, "cards .book-item"),
            (r"chapter__content|show-more-chapters", 2, "página de capítulos do MadTheme"),
            (r"/api/manga/[^\"']*/chapters", 3, "API de capítulos do MadTheme"),
            (r"bookSlug|bookId", 2, "variáveis bookSlug/bookId"),
        ],
    ),
    Theme(
        id="wpcomics",
        name="WPComics",
        template="wpcomics",
        tested=False,
        signals=[
            (r"homepage_suggest", 3, "bloco .homepage_suggest"),
            (r"list_grid_out", 3, "lista .list_grid_out"),
            (r'figure class="clearfix"', 2, "cards figure.clearfix"),
            (r"list-chapter", 1, "lista .list-chapter"),
            (r"tim-kiem", 2, "busca tim-kiem"),
        ],
    ),
    Theme(
        id="libgroup",
        name="LibGroup (MangaLib e afins)",
        template="libgroup",
        tested=False,
        signals=[
            (r"cdnlibs\.org", 5, "API cdnlibs.org"),
            (r"lib\.social", 3, "domínio lib.social"),
            (r"imglib\.info", 3, "imagens imglib.info"),
        ],
    ),
]

# Primeiros segmentos de link que nunca são o caminho das obras.
NOT_SOURCE_PATHS = {
    "wp-content", "wp-includes", "wp-json", "wp-admin", "tag", "tags", "category",
    "categoria", "genero", "generos", "genre", "genres", "author", "autor", "page",
    "feed", "comments", "user", "users", "perfil", "login", "register", "cdn-cgi",
}


@dataclass
class Fetched:
    url: str
    status: int
    headers: dict[str, str]
    body: str


@dataclass
class Result:
    url: str
    final_url: str = ""
    status: str = "ok"  # ok, bloqueado, erro
    error: str = ""
    theme: str | None = None
    theme_name: str | None = None
    template: str | None = None
    template_tested: bool = False
    note: str = ""
    scores: dict[str, int] = field(default_factory=dict)
    signals: list[str] = field(default_factory=list)
    suggestion: dict[str, object] = field(default_factory=dict)

    @property
    def exit_code(self) -> int:
        if self.status != "ok":
            return 3
        if not self.theme:
            return 2
        return 0 if self.template else 1


def fetch(url: str) -> Fetched:
    request = urllib.request.Request(
        url,
        headers={
            "User-Agent": USER_AGENT,
            "Accept": "text/html,application/xhtml+xml",
            "Accept-Language": "pt-BR,pt;q=0.9,en;q=0.8",
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
            body = response.read()
            return Fetched(
                response.geturl(),
                response.status,
                {k.lower(): v for k, v in response.headers.items()},
                body.decode("utf-8", errors="replace"),
            )
    except urllib.error.HTTPError as error:
        body = error.read().decode("utf-8", errors="replace")
        return Fetched(
            url, error.code, {k.lower(): v for k, v in error.headers.items()}, body
        )


def is_blocked(page: Fetched) -> bool:
    return page.status in (403, 429, 503) and (
        "cf-mitigated" in page.headers
        or "Just a moment" in page.body
        or "challenge-platform" in page.body
    )


def normalize_url(url: str) -> str:
    url = url.strip()
    if not re.match(r"^https?://", url, re.I):
        url = "https://" + url
    parts = urllib.parse.urlsplit(url)
    return f"{parts.scheme.lower()}://{parts.netloc.lower()}"


def meta(body: str, pattern: str) -> str | None:
    match = re.search(pattern, body, re.I | re.S)
    if not match:
        return None
    value = htmllib.unescape(re.sub(r"\s+", " ", match.group(1))).strip()
    return value or None


def site_name(body: str, base_url: str) -> str:
    def pieces(text: str) -> list[str]:
        return [p.strip() for p in re.split(r"\s[|\-–—:]\s", text) if p.strip()]

    og = meta(body, r'<meta[^>]+property="og:site_name"[^>]+content="([^"]+)"') or meta(
        body, r'<meta[^>]+content="([^"]+)"[^>]+property="og:site_name"'
    )
    # "Manga Livre - Leia Mangás Grátis" → o nome vem antes do slogan.
    name = pieces(og)[0] if og and pieces(og) else None
    if not name:
        # No <title> o nome pode vir antes ou depois: a parte mais curta costuma ser ele.
        parts = pieces(meta(body, r"<title[^>]*>(.*?)</title>") or "")
        name = min(parts, key=len) if parts else None
    if not name:
        name = urllib.parse.urlsplit(base_url).netloc.removeprefix("www.").split(".")[0]
    return name


def icon_url(body: str, base_url: str) -> str:
    best = None
    for tag in re.findall(r"<link[^>]+>", body, re.I):
        rel = (meta(tag, r'rel="([^"]+)"') or "").lower()
        href = meta(tag, r'href="([^"]+)"')
        if not href or "icon" not in rel:
            continue
        # Prefere o ícone grande do iOS, depois o maior; a fonte usa 128x128.
        sizes = re.findall(r"(\d+)x\d+", meta(tag, r'sizes="([^"]+)"') or "")
        size = max((int(n) for n in sizes), default=0)
        rank = 10_000 if "apple-touch-icon" in rel else size
        if best is None or rank > best[0]:
            best = (rank, href)
    href = best[1] if best else "/favicon.ico"
    return urllib.parse.urljoin(base_url + "/", href)


def language(body: str) -> str | None:
    return meta(body, r"<html[^>]*\slang=\"([^\"]+)\"")


# Onde fica o link da obra nos cards de cada tema.
CARD_LINKS = {
    "madara": r'post-title[^>]*>\s*(?:<h\d[^>]*>\s*)?<a[^>]+href="([^"]+)"',
    "mangathemesia": r'class="bsx"[^>]*>\s*<a[^>]+href="([^"]+)"',
}


def source_path(body: str, base_url: str, theme: str) -> str:
    """Caminho das obras: o primeiro segmento dos links dos cards (ex.: manga, obra)."""
    host = re.escape(urllib.parse.urlsplit(base_url).netloc)
    counter: Counter[str] = Counter()
    for match in re.finditer(CARD_LINKS[theme], body):
        href = match.group(1)
        found = re.match(rf"^(?:https?://{host})?/([^/?#\"]+)/[^/?#\"]+/?$", href)
        if found and found.group(1).lower() not in NOT_SOURCE_PATHS:
            counter[found.group(1)] += 1
    if not counter:
        # Sem cards na página inicial: olha todos os links do site com dois segmentos.
        for href in re.findall(rf'href="(?:https?://{host})?/([^/?#"]+)/[^/?#"]+/"', body):
            if href.lower() not in NOT_SOURCE_PATHS:
                counter[href] += 1
    return counter.most_common(1)[0][0] if counter else "manga"


def detect_html(body: str, base_url: str) -> Result:
    result = Result(url=base_url, final_url=base_url)
    best: tuple[int, Theme] | None = None
    for theme in THEMES:
        score = 0
        for pattern, points, description in theme.signals:
            if re.search(pattern, body, re.I):
                score += points
                result.signals.append(f"{theme.id}: {description} (+{points})")
        result.scores[theme.id] = score
        if score and (best is None or score > best[0]):
            best = (score, theme)

    suggestion: dict[str, object] = {
        "nome": site_name(body, base_url),
        "url": base_url,
        "idioma": language(body),
        "icone": icon_url(body, base_url),
    }
    if best and best[0] >= THRESHOLD:
        theme = best[1]
        result.theme = theme.id
        result.theme_name = theme.name
        result.template = theme.template
        result.template_tested = theme.tested
        result.note = theme.note
        if theme.id in CARD_LINKS:
            suggestion["source_path"] = source_path(body, base_url, theme.id)
    result.suggestion = suggestion
    return result


def detect(url: str) -> Result:
    base_url = normalize_url(url)
    try:
        page = fetch(base_url)
    except (urllib.error.URLError, TimeoutError, OSError) as error:
        reason = getattr(error, "reason", error)
        return Result(url=base_url, status="erro", error=f"não respondeu ({reason})")

    if is_blocked(page):
        return Result(
            url=base_url,
            final_url=page.url,
            status="bloqueado",
            error=f"bloqueado pela Cloudflare (HTTP {page.status})",
        )
    if page.status >= 400:
        return Result(
            url=base_url, final_url=page.url, status="erro", error=f"HTTP {page.status}"
        )

    # Se o site redirecionou para outro domínio, a fonte deve usar o novo.
    final_base = normalize_url(page.url)
    result = detect_html(page.body, final_base)
    result.url = base_url
    result.final_url = page.url
    return result


def print_report(result: Result) -> None:
    print(f"Site: {result.url}")
    if result.final_url and normalize_url(result.final_url) != result.url:
        print(f"Redireciona para: {result.final_url}")
    if result.status != "ok":
        print(f"Não deu para analisar: {result.error}")
        return

    if result.theme:
        print(f"Tema: {result.theme_name}")
        if result.template:
            state = "já usado por outras fontes" if result.template_tested else "ainda sem fonte usando"
            print(f"Template: templates/{result.template} ({state})")
        else:
            print("Template: nenhum ainda")
        if result.note:
            print(f"Obs.: {result.note}")
    else:
        print("Tema: não reconhecido (a fonte teria que ser feita à mão)")

    print("\nSugestão para a fonte:")
    for key, value in result.suggestion.items():
        print(f"  {key}: {value if value is not None else '-'}")

    print("\nPontos por tema:")
    for theme, score in sorted(result.scores.items(), key=lambda kv: -kv[1]):
        print(f"  {theme}: {score}")
    if result.signals:
        print("\nMarcas encontradas:")
        for signal in result.signals:
            print(f"  {signal}")


def main() -> int:
    parser = argparse.ArgumentParser(description="Descobre o tema de um site de mangá.")
    parser.add_argument("url", nargs="?", help="link do site")
    parser.add_argument("--json", action="store_true", help="saída em JSON")
    parser.add_argument("--arquivo", help="analisa um HTML salvo em vez de baixar")
    parser.add_argument("--url", dest="url_opt", help="link do site, com --arquivo")
    args = parser.parse_args()

    url = args.url or args.url_opt
    if not url:
        parser.error("informe o link do site")

    if args.arquivo:
        with open(args.arquivo, encoding="utf-8", errors="replace") as file:
            result = detect_html(file.read(), normalize_url(url))
    else:
        result = detect(url)

    if args.json:
        data = dict(result.__dict__)
        data["exit_code"] = result.exit_code
        print(json.dumps(data, ensure_ascii=False, indent=2))
    else:
        print_report(result)
    return result.exit_code


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
