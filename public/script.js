// A lista de fontes é montada a partir do index.min.json que o build publica,
// então versões, ícones e links de download nunca ficam desatualizados.

const BADGES = {
  1: { text: "17+", className: "badge-17" },
  2: { text: "18+", className: "badge-18" },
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

function renderSource(source) {
  const li = document.createElement("li");

  const icon = element("img");
  icon.src = source.iconURL;
  icon.alt = source.name;
  icon.loading = "lazy";
  li.append(icon);

  const info = document.createElement("div");
  const name = element("span", "source-name", source.name + " ");
  name.append(element("span", "source-version", "v" + source.version));
  const badge = BADGES[source.contentRating];
  if (badge) {
    name.append(" ", element("span", "badge " + badge.className, badge.text));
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
    const response = await fetch("index.min.json", { cache: "no-cache" });
    if (!response.ok) throw new Error("HTTP " + response.status);
    const data = await response.json();
    const sources = (data.sources || [])
      .slice()
      .sort((a, b) => a.name.localeCompare(b.name, "pt-BR"));

    list.replaceChildren(...sources.map(renderSource));
    lucide.createIcons();
    filterSources();
  } catch (error) {
    console.error(error);
    updateCount(0);
    showMessage("Não foi possível carregar a lista de fontes.");
  }
}

lucide.createIcons();
loadSources();
