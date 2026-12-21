// A lista de fontes é montada a partir do index.min.json que o build publica,
// então versões, ícones e links de download nunca ficam desatualizados.

// Selos por classificação do source.json (contentRating): 0 livre, 1 sugestivo, 2 adulto.
const BADGES = {
  1: [{ text: "17+", className: "badge-17" }],
  2: [
    { text: "18+", className: "badge-18" },
    { text: "NSFW", className: "badge-nsfw" },
  ],
};

// Status escritos à mão em status.json (ex.: site fora do ar).
const STATUS_LABELS = {
  indisponivel: { text: "Indisponível", className: "badge-off" },
  instavel: { text: "Instável", className: "badge-warn" },
};

function updateCount(n) {
  document.querySelector(".source-count").textContent = n;
}

function showMessage(text) {
  const empty = document.getElementById("empty");
  empty.querySelector("p").textContent = text;
  empty.style.display = text ? "flex" : "none";
}

function element(tag, className, text) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text !== undefined) el.textContent = text;
  return el;
}

function renderSource(source, status) {
  const li = document.createElement("li");
  if (status?.status === "indisponivel") li.classList.add("unavailable");

  const icon = element("img");
  icon.src = source.iconURL;
  icon.alt = source.name;
  icon.loading = "lazy";
  li.append(icon);

  const info = document.createElement("div");
  const name = element("span", "source-name", source.name + " ");
  name.append(element("span", "source-version", "v" + source.version));
  for (const badge of BADGES[source.contentRating] || []) {
    name.append(" ", element("span", "badge " + badge.className, badge.text));
  }
  const label = status && STATUS_LABELS[status.status];
  if (label) {
    const statusBadge = element("span", "badge " + label.className, label.text);
    if (status.nota) statusBadge.title = status.nota;
    name.append(" ", statusBadge);
  }
  info.append(name);

  if (source.baseURL) {
    const link = element("a", "source-url", source.baseURL);
    link.href = source.baseURL;
    link.target = "_blank";
    link.rel = "noopener";
    info.append(link);
  }
  li.append(info);

  const fileName = source.name + "-v" + source.version + ".aix";
  const download = element("a", "download-btn");
  download.href = source.downloadURL;
  download.setAttribute("download", "");
  download.setAttribute("aria-label", "Download " + fileName);
  download.title = "Download " + fileName;
  const downloadIcon = document.createElement("i");
  downloadIcon.dataset.lucide = "download";
  download.append(downloadIcon);
  li.append(download);

  return li;
}

function filterSources() {
  const query = document.getElementById("search").value.trim().toLowerCase();
  const items = document.querySelectorAll("#sources li");
  let visible = 0;

  items.forEach((item) => {
    const name = (item.querySelector("img")?.alt || "").toLowerCase();
    const url = (item.querySelector(".source-url")?.textContent || "").toLowerCase();
    const match = name.includes(query) || url.includes(query);
    item.style.display = match ? "" : "none";
    if (match) visible++;
  });

  updateCount(visible);
  showMessage(visible === 0 && items.length > 0 ? "Nenhuma fonte encontrada" : "");
}

async function loadSources() {
  const list = document.getElementById("sources");
  showMessage("Carregando fontes…");
  try {
    const [response, statuses] = await Promise.all([
      fetch("index.min.json", { cache: "no-cache" }),
      // O status é opcional: sem ele a lista aparece normalmente.
      fetch("status.json", { cache: "no-cache" })
        .then((r) => (r.ok ? r.json() : {}))
        .catch(() => ({})),
    ]);
    if (!response.ok) throw new Error("HTTP " + response.status);
    const data = await response.json();
    const sources = (data.sources || [])
      .slice()
      .sort((a, b) => a.name.localeCompare(b.name, "pt-BR"));

    list.replaceChildren(...sources.map((source) => renderSource(source, statuses[source.id])));
    lucide.createIcons();
    filterSources();
  } catch (error) {
    console.error(error);
    updateCount(0);
    showMessage("Não foi possível carregar a lista de fontes.");
  }
}

// Copiar o endereço da lista: clique no campo (desktop) ou no botão "Copiar" (celular).
async function copyText(text) {
  try {
    // Alguns navegadores deixam o pedido pendurado esperando permissão em vez
    // de recusar; depois de 1 s, segue para o método antigo.
    await Promise.race([
      navigator.clipboard.writeText(text),
      new Promise((_, reject) => setTimeout(() => reject(new Error("timeout")), 1000)),
    ]);
    return true;
  } catch {
    // Sem a API de área de transferência (ex.: página fora de HTTPS):
    // seleciona um campo temporário e usa o comando antigo.
    const field = document.createElement("textarea");
    field.value = text;
    field.setAttribute("readonly", "");
    field.style.position = "fixed";
    field.style.opacity = "0";
    document.body.appendChild(field);
    field.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {}
    field.remove();
    return ok;
  }
}

function setupCopyField() {
  const button = document.getElementById("copy-field");
  const label = button.querySelector(".copy-label");
  const status = document.getElementById("copy-status");
  const url = button.querySelector("code").textContent.trim();
  let timer;

  button.addEventListener("click", async () => {
    const ok = await copyText(url);
    if (!ok) {
      // Não deu para copiar: deixa o endereço selecionado para copiar à mão.
      window.getSelection().selectAllChildren(button.querySelector("code"));
      return;
    }
    button.classList.add("copied");
    label.textContent = "Copiado!";
    status.textContent = "Endereço copiado.";
    clearTimeout(timer);
    timer = setTimeout(() => {
      button.classList.remove("copied");
      label.textContent = "Copiar";
      status.textContent = "";
    }, 2000);
  });
}

lucide.createIcons();
setupCopyField();
loadSources();
