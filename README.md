# Aidoku PT-BR Sources

Fontes em português brasileiro para o [Aidoku](https://aidoku.app/), compiladas para WebAssembly.

## Sources

| ID                  | Nome         | Versão | Idioma | Status                                                         |
| ------------------- | ------------ | ------ | ------ | -------------------------------------------------------------- |
| `pt-br.mangaflix`   | MangaFlix    | v5     | pt-BR  | ![estável](https://img.shields.io/badge/estável-green)         |
| `pt-br.tsundoku`    | Tsundoku     | v12    | pt-BR  | ![instável](https://img.shields.io/badge/instável-orange)      |
| `pt-br.ninjacomics` | Ninja Comics | v4     | pt-BR  | ![indisponível](https://img.shields.io/badge/indisponível-red) |
| `pt-br.lermangas`   | Ler Mangas   | v4     | pt-BR  | ![indisponível](https://img.shields.io/badge/indisponível-red) |
| `pt-br.mangalivre`  | Manga Livre  | v3     | pt-BR  | ![estável](https://img.shields.io/badge/estável-green)         |
| `pt-br.mangafire`   | MangaFire    | v1     | pt-BR  | ![estável](https://img.shields.io/badge/estável-green)         |
| `pt-br.mangadash`   | MangáDash    | v3     | pt-BR  | ![estável](https://img.shields.io/badge/estável-green)         |
| `pt-br.novelmania`  | Novel Mania  | v2     | pt-BR  | ![estável](https://img.shields.io/badge/estável-green)         |

- **estável**: funcionando e testada no app.
- **em teste**: corrigida e verificada contra o site, aguardando teste no app.
- **instável**: funciona parcialmente.
- **indisponível**: site fora do ar ou fonte não funcional (Ler Mangas: servidor do site retornando erro 522/523; Ninja Comics: hospedagem bloqueando o acesso).

## Como usar

Em um dispositivo com o Aidoku (0.7+) instalado, acesse a settings e, na página source lists adicione `https://ivuia.github.io/aidoku-pt-br-sources/index.min.json`.

## Pedir um site novo

1. Abra uma issue pelo formulário [**Pedir uma fonte nova**](https://github.com/ivuia/aidoku-pt-br-sources/issues/new?template=nova-fonte.yml).
2. Cole o link do site e envie.
3. Em alguns minutos, a resposta aparece nos comentários da issue.

Se o site usar um tema que já conhecemos (Madara ou MangaThemesia, comuns em sites WordPress), a fonte é criada e testada automaticamente. Depois de revisada, ela entra na lista do app.

Se o site usar outro tema, o pedido fica aberto para a fonte ser feita à mão.

## Disclaimer

This project does not have any affiliation with the content providers nor the Aidoku application.

If you own either a content provider or content that is hosted on one of the content providers that a source is offered for and wish not to have the source be made available on this repo, please contact us or [create a new issue](https://github.com/ivuia/aidoku-pt-br-sources/issues) to let us know and we will remove it.
