"""Verificação diária das fontes.

Para cada fonte de .github/health-check.json, baixa uma página ou API do site e
confere se o conteúdo esperado está lá. Para cada fonte que falha, abre (ou
atualiza) uma issue. Quando a fonte volta a responder, comenta na issue e a
fecha.

As fontes marcadas como "indisponivel" em public/status.json não abrem issues
de falha. Se uma delas voltar a responder, o script abre uma issue avisando
que dá para tirar o aviso do site.

Uso:
    python .github/scripts/health_check.py            # só mostra o resultado
    python .github/scripts/health_check.py --issues   # também mexe nas issues
                                                      # (precisa de GITHUB_TOKEN
                                                      #  e GITHUB_REPOSITORY)
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CONFIG = ROOT / ".github" / "health-check.json"
STATUS = ROOT / "public" / "status.json"

USER_AGENT = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)
TIMEOUT = 30
ATTEMPTS = 3
LABEL = "verificacao-diaria"
ISSUE_PREFIX = "[Verificação diária]"

OK = "ok"
FAIL = "falha"
BLOCKED = "bloqueado"  # desafio do Cloudflare: não dá para saber daqui


def fetch(url: str) -> tuple[int, dict[str, str], str]:
    request = urllib.request.Request(
        url,
        headers={
            "User-Agent": USER_AGENT,
            "Accept": "text/html,application/json;q=0.9,*/*;q=0.8",
            "Accept-Language": "pt-BR,pt;q=0.9",
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
            body = response.read().decode("utf-8", "replace")
            return response.status, dict(response.headers), body
    except urllib.error.HTTPError as error:
        body = error.read().decode("utf-8", "replace")
        return error.code, dict(error.headers), body


def json_path(data, path: str):
    for key in path.split("."):
        if not isinstance(data, dict):
            return None
        data = data.get(key)
    return data


def check_once(check: dict) -> tuple[str, str]:
    try:
        status, headers, body = fetch(check["url"])
    except Exception as error:  # timeout, DNS, TLS...
        return FAIL, f"sem resposta ({type(error).__name__}: {error})"

    lower_headers = {k.lower(): v for k, v in headers.items()}
    if status in (403, 503) and (
        "cf-mitigated" in lower_headers or "Just a moment" in body
    ):
        return BLOCKED, f"HTTP {status} com desafio do Cloudflare"
    if status != 200:
        return FAIL, f"HTTP {status}"

    if "html" in check and check["html"] not in body:
        return FAIL, f"a página não tem `{check['html']}`"
    if "json" in check:
        try:
            value = json_path(json.loads(body), check["json"])
        except ValueError:
            return FAIL, "a resposta não é JSON"
        if not value:
            return FAIL, f"`{check['json']}` veio vazio"
    return OK, "HTTP 200"


def check_source(check: dict) -> tuple[str, str]:
    result = (FAIL, "")
    for attempt in range(ATTEMPTS):
        result = check_once(check)
        if result[0] != FAIL:
            break
        if attempt + 1 < ATTEMPTS:
            time.sleep(10)
    return result


class GitHub:
    def __init__(self, token: str, repo: str):
        self.token = token
        self.repo = repo

    def request(self, method: str, path: str, data=None):
        request = urllib.request.Request(
            f"https://api.github.com/repos/{self.repo}{path}",
            method=method,
            data=json.dumps(data).encode() if data is not None else None,
            headers={
                "Authorization": f"Bearer {self.token}",
                "Accept": "application/vnd.github+json",
                "X-GitHub-Api-Version": "2022-11-28",
                "User-Agent": "aidoku-health-check",
            },
        )
        with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
            return json.loads(response.read() or b"null")

    def ensure_label(self):
        try:
            self.request("GET", f"/labels/{LABEL}")
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise
            self.request(
                "POST",
                "/labels",
                {
                    "name": LABEL,
                    "color": "d93f0b",
                    "description": "Aberta pela verificação diária das fontes",
                },
            )

    def open_issues(self) -> dict[str, dict]:
        issues = self.request(
            "GET", f"/issues?state=open&labels={LABEL}&per_page=100"
        )
        return {issue["title"]: issue for issue in issues}

    def create(self, title: str, body: str):
        self.request(
            "POST", "/issues", {"title": title, "body": body, "labels": [LABEL]}
        )

    def comment(self, number: int, body: str):
        self.request("POST", f"/issues/{number}/comments", {"body": body})

    def close(self, number: int):
        self.request("PATCH", f"/issues/{number}", {"state": "closed"})


def sync_issues(github: GitHub, results: list[dict], run_url: str):
    github.ensure_label()
    open_issues = github.open_issues()
    footer = f"\n\n[Execução da verificação]({run_url})" if run_url else ""

    for r in results:
        down_title = f"{ISSUE_PREFIX} {r['name']} não está respondendo"
        back_title = f"{ISSUE_PREFIX} {r['name']} voltou a responder"
        down = open_issues.get(down_title)
        back = open_issues.get(back_title)

        if r["state"] == FAIL and not r["unavailable"]:
            message = (
                f"`{r['id']}` falhou na verificação diária.\n\n"
                f"- Endereço: {r['url']}\n- Motivo: {r['detail']}"
            )
            if down:
                github.comment(down["number"], f"Ainda falhando: {r['detail']}{footer}")
            else:
                github.create(
                    down_title,
                    message
                    + "\n\nSe o site acabou de vez, marque a fonte como "
                    '`"indisponivel"` em `public/status.json`.'
                    + footer,
                )
        elif r["state"] == OK:
            if down:
                github.comment(down["number"], f"A fonte voltou a responder.{footer}")
                github.close(down["number"])
            if r["unavailable"] and not back:
                github.create(
                    back_title,
                    f"`{r['id']}` está marcada como indisponível em "
                    "`public/status.json`, mas o site voltou a responder.\n\n"
                    "Teste a fonte no app e, se funcionar, tire o aviso do site."
                    + footer,
                )
        if r["state"] == FAIL and back:
            github.comment(back["number"], f"O site parou de responder de novo.{footer}")
            github.close(back["number"])


def write_summary(results: list[dict]):
    icons = {OK: "✅", FAIL: "❌", BLOCKED: "⚠️"}
    lines = [
        "## Verificação diária das fontes",
        "",
        "| Fonte | Resultado | Detalhe |",
        "|---|---|---|",
    ]
    for r in results:
        note = " (marcada como indisponível)" if r["unavailable"] else ""
        lines.append(
            f"| {r['name']}{note} | {icons[r['state']]} {r['state']} | {r['detail']} |"
        )
    text = "\n".join(lines) + "\n"
    print(text)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as file:
            file.write(text)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--issues", action="store_true", help="abre e fecha issues")
    args = parser.parse_args()

    config = json.loads(CONFIG.read_text(encoding="utf-8"))
    status = json.loads(STATUS.read_text(encoding="utf-8")) if STATUS.exists() else {}

    results = []
    for source_id, check in config.items():
        state, detail = check_source(check)
        results.append(
            {
                "id": source_id,
                "name": check["name"],
                "url": check["url"],
                "state": state,
                "detail": detail,
                "unavailable": status.get(source_id, {}).get("status") == "indisponivel",
            }
        )

    write_summary(results)

    if args.issues:
        token = os.environ["GITHUB_TOKEN"]
        repo = os.environ["GITHUB_REPOSITORY"]
        run_url = ""
        if os.environ.get("GITHUB_RUN_ID"):
            server = os.environ.get("GITHUB_SERVER_URL", "https://github.com")
            run_url = f"{server}/{repo}/actions/runs/{os.environ['GITHUB_RUN_ID']}"
        sync_issues(GitHub(token, repo), results, run_url)

    return 0


if __name__ == "__main__":
    sys.exit(main())
