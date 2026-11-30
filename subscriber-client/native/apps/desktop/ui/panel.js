// The desktop panel. Everything shown comes from the shared core (stargrain-core), worded as in
// the extension popup; this file only lays it out. Values are set with textContent, never HTML.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

/** Render core rows ({type: value|heading|sub|note}) like the popup's markup. */
function renderRows(rows) {
  const frag = document.createDocumentFragment();
  for (const r of rows) {
    if (r.type === "heading") frag.append(el("div", "sublabel", r.text));
    else if (r.type === "note") frag.append(el("p", "note", r.text));
    else {
      const row = el("div", r.type === "sub" ? "row sub" : "row");
      row.append(el("span", null, r.label), el("span", null, r.value));
      frag.append(row);
    }
  }
  return frag;
}

function withMore(target, rows, more) {
  target.replaceChildren(renderRows(rows));
  const d = el("details", "more");
  d.append(el("summary", null, "More detail"), renderRows(more));
  target.append(d);
}

async function refresh() {
  const p = await invoke("panel_state");
  $("version").textContent = `v${p.version}`;
  const code = $("code");
  if (p.last) {
    code.textContent = p.last.code;
    code.dataset.grade = p.last.code[0];
    $("sji").textContent = p.last.sji;
    withMore($("breakdown"), p.last.rows, p.last.more);
    $("breakdown").className = "";
  }
  if (p.error) {
    code.textContent = "!";
    $("breakdown").textContent = p.error;
    $("breakdown").className = "note err";
  }
  const api = $("api");
  if (document.activeElement !== api) {
    api.value = p.core ?? "";
    api.placeholder = p.default_core;
  }
  $("outbox").textContent = p.outbox
    ? `${p.outbox} ${p.outbox === 1 ? "event is" : "events are"} waiting to be sent.${p.outbox_dropped ? ` ${p.outbox_dropped} dropped while the queue was full.` : ""}`
    : "";
  renderGateway(p.gateway);
}

function renderGateway(g) {
  $("gateway-toggle").checked = g.running;
  const h = g.health;
  $("gateway-status").textContent = g.running
    ? `Running on 127.0.0.1:${g.port}: ${h.measured} API responses and ${h.otlp_records} Claude Code requests measured.`
    : "Off.";
  $("gateway-setup-box").hidden = !g.running;
}

async function renderSetup() {
  const s = await invoke("gateway_setup");
  const box = $("gateway-setup");
  box.replaceChildren();
  for (const a of s.apps) {
    box.append(el("div", "setup-name", a.name), el("pre", "setup", a.setting));
    if (a.note) box.append(el("p", "note", a.note));
  }
  box.append(el("div", "setup-name", "Claude Code (environment or settings.json \"env\")"), el("pre", "setup", s.claude_code.join("\n")));
  box.append(el("p", "note", s.claude_code_note));
}

async function refreshSummary() {
  const s = await invoke("summary");
  if (s.error) {
    $("summary").textContent = s.error;
    $("summary").className = "note err";
    return;
  }
  $("summary").className = "";
  withMore($("summary"), s.rows, s.more);
  const fmtRow = (label) => s.rows.find((r) => r.label === label)?.value ?? "";
  $("ta-co2e").textContent = `${fmtRow("CO₂e")} CO₂e`;
  $("ta-water").textContent = `${fmtRow("Water")} water`;
  $("ta-energy").textContent = fmtRow("Electricity");
}

$("test").addEventListener("click", async () => {
  const b = $("test");
  b.disabled = true;
  b.textContent = "Sending…";
  const r = await invoke("send_test");
  b.disabled = false;
  b.textContent = "Test";
  if (!r.ok) {
    $("breakdown").textContent = r.error;
    $("breakdown").className = "note err";
  }
  await Promise.all([refresh(), refreshSummary()]);
});

$("gateway-toggle").addEventListener("change", async (e) => {
  try {
    await invoke("set_gateway", { on: e.target.checked });
    await renderSetup();
  } catch (err) {
    $("gateway-status").textContent = String(err);
  }
  await refresh();
});

$("api-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  try {
    await invoke("set_core", { url: $("api").value });
    $("api-error").hidden = true;
    $("api").blur();
    await Promise.all([refresh(), refreshSummary()]);
  } catch (err) {
    $("api-error").textContent = String(err);
    $("api-error").hidden = false;
  }
});

listen("stargrain://updated", () => {
  refresh();
  refreshSummary();
});

refresh().then(() => ($("gateway-toggle").checked ? renderSetup() : null));
refreshSummary();
