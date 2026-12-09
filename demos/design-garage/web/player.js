// Design Garage web front end: fetches the content packs, drives the wasm player and draws the
// original's ribbon interface (Scene, Vehicle, Environment, Camera, Lighting, Customize).
import init, { WebPlayer } from './pkg/design_garage.js';

const $ = (id) => document.getElementById(id);
const canvas = $('view');
let player, catalog, assets, state = {};
const thumb = (p) => `local/thumbs/${p.split('/').map(encodeURIComponent).join('/')}`;
const ui = (n) => `local/ui/ui-${String(n).padStart(2, '0')}.png`;

function fail(msg) {
  $('loading').classList.add('hidden');
  $('errmsg').textContent = msg;
  $('err').classList.remove('hidden');
}

async function fetchParts(name, parts, onBytes) {
  const chunks = [];
  for (let i = 0; i < parts; i++) {
    const r = await fetch(`local/${name}-${i}.xz?v=${assets.version}`);
    if (!r.ok) throw new Error(`missing content part ${name}-${i}`);
    const reader = r.body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      chunks.push(value);
      onBytes?.(value.length);
    }
  }
  return new Uint8Array(await new Blob(chunks).arrayBuffer());
}

// The original ran on Windows, where paths ignore case: Scene 9 names
// vehicles/rocketsled/ for the folder RocketSled.
let byLowerPath;
function model(p) {
  byLowerPath ??= new Map(Object.entries(assets.models).map(([k, v]) => [k.toLowerCase(), v]));
  return assets.models[p] ?? byLowerPath.get(p.toLowerCase());
}

function busy(text) {
  $('busy').textContent = text || '';
  $('busy').classList.toggle('hidden', !text);
}

// Fetch the baked models a selection needs, then run `apply`.
async function withModels(missing, apply) {
  const total = missing.reduce((s, p) => s + (model(p)?.bytes || 0), 0);
  let got = 0;
  for (const p of missing) {
    const m = model(p);
    if (!m) throw new Error(`no baked model for ${p}`);
    const pct = () => total ? ` ${Math.round(100 * got / total)}%` : '';
    busy(`Loading…${pct()}`);
    const bytes = await fetchParts(m.file, m.parts, (n) => { got += n; busy(`Loading…${pct()}`); });
    busy('Processing…');
    await new Promise((r) => setTimeout(r, 0));
    player.provide_model(p, bytes);
  }
  apply();
  refresh(true);
}

let loadingQueue = Promise.resolve();
function loadSelection(findMissing, apply) {
  loadingQueue = loadingQueue.then(async () => {
    try {
      await withModels(findMissing(), apply);
    } catch (error) {
      console.error(error);
      alert(error.message || error);
    } finally {
      busy('');
    }
  });
}

function select(kind, index) {
  loadSelection(() => player.missing(kind, index), () => {
    if (kind === 'scene') player.load_scene(index);
    else if (kind === 'vehicle') player.set_vehicle(index);
    else player.set_environment(index);
  });
}

// --- ribbon -------------------------------------------------------------------------------

const TABS = ['Scene', 'Vehicle', 'Environment', 'Camera', 'Lighting', 'Customize'];
let tab = -1;
let renderingBeforePanel = true;

function el(tag, cls, text) { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; }

function group(label, wide) {
  const g = el('div', 'group' + (wide ? ' wide' : ''));
  const body = el('div', 'body');
  g.append(body, el('div', 'label', label));
  $('panel').append(g);
  return body;
}

function gallery(body, items, current, onPick) {
  const g = el('div', 'gallery');
  items.forEach((it, i) => {
    const d = el('div', 'item' + (i === current ? ' on' : ''));
    const img = el('img');
    img.alt = '';
    img.addEventListener('error', () => { img.src = ui(19); }, { once: true });
    img.src = thumb(it.thumb);
    d.append(img, el('div', '', it.name));
    d.title = 'Double-click to load';
    d.ondblclick = () => onPick(i);
    g.append(d);
  });
  body.append(g);
}

// QML Slider: value = min + (max - min) * t^stepsPower.
function slider(body, label, min, max, steps, get, set, fmt = (v) => v.toFixed(2)) {
  const row = el('div', 'prop');
  const s = el('div', 'slider'), knob = el('i'), v = el('span', 'v');
  s.append(knob);
  row.append(el('span', '', label), s, v);
  const show = () => {
    const val = get();
    const t = Math.pow(Math.min(Math.max((val - min) / (max - min), 0), 1), 1 / steps);
    knob.style.left = `${t * 100}%`;
    v.textContent = fmt(val);
  };
  const drag = (e, end) => {
    const r = s.getBoundingClientRect();
    const t = Math.min(Math.max((e.clientX - r.left) / r.width, 0), 1);
    set(Math.min(Math.max((max - min) * Math.pow(t, steps) + min, min), max), end);
    show();
  };
  s.onpointerdown = (e) => { s.setPointerCapture(e.pointerId); drag(e); s.onpointermove = drag; };
  s.onpointerup = (e) => { s.onpointermove = null; drag(e, true); };
  show();
  body.append(row);
  return show;
}

let refreshers = [];
function openTab(i) {
  const panel = $('panel');
  // Opening a panel pauses rendering (space forces it on); closing restores it.
  if (tab === -1 && i !== -1) { renderingBeforePanel = state.rendering; if (state.rendering) player.toggle('rendering'); }
  if (i === -1 && tab !== -1 && renderingBeforePanel && !player_state().rendering) player.toggle('rendering');
  tab = i;
  [...$('tabs').children].forEach((t, k) => t.classList.toggle('on', k === tab));
  panel.classList.toggle('hidden', tab === -1);
  panel.innerHTML = '';
  refreshers = [];
  if (tab === -1) return;
  const s = player_state();
  if (TABS[tab] === 'Scene') {
    gallery(group('Scenes', true), catalog.scenes, s.scene, (k) => select('scene', k));
  } else if (TABS[tab] === 'Vehicle') {
    gallery(group('Vehicles', true), catalog.vehicles, s.vehicle, (k) => select('vehicle', k));
    const v = catalog.vehicles[s.vehicle];
    if (v) gallery(group('Styles', true), v.styles, v.styles.findIndex((x) => x.mf.toLowerCase() === s.style.toLowerCase()), (k) => { player.set_style(v.styles[k].mf); openTab(tab); });
  } else if (TABS[tab] === 'Environment') {
    gallery(group('Environments', true), catalog.environments, s.environment, (k) => select('environment', k));
  } else if (TABS[tab] === 'Camera') {
    const r = group('Resolution');
    refreshers.push(slider(r, 'Resolution', 0.1, 1, 1, () => player_state().scale, (v) => player.set('scale', v), (v) => `${Math.round(v * 100)}%`));
    const sz = el('div', '', ''); r.append(sz);
    refreshers.push(() => { const [w, h] = player.render_size() ?? []; if (w) sz.textContent = `${w}x${h}`; });
    const lens = group('Lens');
    refreshers.push(slider(lens, 'Depth of Field', 0.95, 65, 3.5, () => player_state().dof, (v) => player.set('dof', v)));
    refreshers.push(slider(lens, 'Field of View', 1.4, 30, 4, () => player_state().fov, (v) => player.set('fov', v)));
    const post = group('Post Processing');
    refreshers.push(slider(post, 'Bloom', 0, 0.2, 1, () => player_state().bloom, (v) => player.set('bloom', v)));
    refreshers.push(slider(post, 'Vignetting', 0, 1, 1, () => player_state().vignetting, (v) => player.set('vignetting', v)));
    refreshers.push(slider(post, 'Gamma', 1.2, 5.2, 1, () => player_state().gamma, (v) => player.set('gamma', v)));
    refreshers.push(slider(post, 'Exposure', 0, 6, 1, () => player_state().exposure, (v) => player.set('exposure', v)));
  } else if (TABS[tab] === 'Lighting') {
    const g = group('Sun');
    const sun = el('div'); sun.id = 'sun';
    const handle = el('div', 'handle');
    sun.append(el('div', 'caret'), handle);
    const place = () => {
      const st = player_state(), w = 114;
      handle.style.left = `${0.5 * (w + w * Math.sin(st.sunPhi) * st.sunTheta / (Math.PI * 0.5))}px`;
      handle.style.top = `${0.5 * (w + w * Math.cos(st.sunPhi) * st.sunTheta / (Math.PI * 0.5))}px`;
    };
    // SunWidget.qml updatePhiTheta.
    const move = (e) => {
      const r = sun.getBoundingClientRect(), max = r.width / 2;
      const X = (e.clientX - r.left - max) / max, Y = (e.clientY - r.top - max) / max;
      const len = Math.hypot(X, Y);
      if (len > 1) return;
      let phi = Math.atan2(X, Y); if (phi < 0) phi += Math.PI * 2;
      player.set('sunPhi', phi); player.set('sunTheta', Math.PI / 2 * len); place();
    };
    sun.onpointerdown = (e) => { sun.setPointerCapture(e.pointerId); move(e); sun.onpointermove = move; };
    sun.onpointerup = (e) => { sun.onpointermove = null; move(e); };
    g.append(sun); place(); refreshers.push(place);
    const a = group('Atmosphere');
    refreshers.push(slider(a, 'Turbidity', 2, 16, 1, () => player_state().turbidity, (v) => player.set('turbidity', v)));
    refreshers.push(slider(a, 'Overcast', 0, 1, 1, () => player_state().overcast, (v) => player.set('overcast', v)));
  } else if (TABS[tab] === 'Customize') {
    const m = s.material;
    if (!m) { group('Use the eyedropper to select the material to customize', true); return; }
    const nums = m.params.filter((p) => p.kind === 'float');
    const cols = m.params.filter((p) => p.kind === 'color');
    if (nums.length) {
      const g = group(`Misc — ${m.name}`);
      for (const p of nums) {
        const get = () => (player_state().material?.params.find((q) => q.name === p.name)?.value[0] ?? p.value[0]);
        refreshers.push(slider(g, p.label, p.min, p.max, p.steps, get, (v) => player.set_material_param(p.name, new Float32Array([v]))));
      }
    }
    if (cols.length) {
      const g = group('Colors', true);
      const row = el('div', 'colors');
      for (const p of cols) row.append(colorEditor(p));
      g.append(row);
    }
  }
}

// --- HSV colour editing (ColorPicker.qml / Colour.js) -------------------------------------
function hsv2rgb(h, s, v) {
  const i = Math.floor(h * 6) % 6, f = h * 6 - Math.floor(h * 6);
  const p = v * (1 - s), q = v * (1 - f * s), t = v * (1 - (1 - f) * s);
  return [[v, t, p], [q, v, p], [p, v, t], [p, q, v], [t, p, v], [v, p, q]][i];
}
function rgb2hsv(r, g, b) {
  const mx = Math.max(r, g, b), mn = Math.min(r, g, b), d = mx - mn;
  let h = 0;
  if (d) h = mx === r ? ((g - b) / d + 6) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [h / 6, mx ? d / mx : 0, mx];
}
const css = (c) => `rgb(${c.slice(0, 3).map((x) => Math.round(Math.min(Math.max(x, 0), 1) * 255)).join(',')})`;

function showHsv(info, h, s, v) {
  info.replaceChildren(
    el('span', '', `H:${(h * 360).toFixed(0)}`),
    el('span', '', `S:${(s * 100).toFixed(0)}`),
    el('span', '', `V:${(v * 100).toFixed(0)}`),
  );
}

function colorEditor(p) {
  const d = el('div', 'color');
  const sw = el('div', 'swatch'); sw.style.background = css(p.value);
  const [h, s, v] = rgb2hsv(...p.value);
  const info = el('div', 'hsv');
  showHsv(info, h, s, v);
  d.append(sw, el('div', '', p.label), info);
  sw.onclick = (e) => openPicker(e, p, sw, info);
  return d;
}

function openPicker(e, p, sw, info) {
  document.getElementById('picker')?.remove();
  const box = el('div'); box.id = 'picker';
  const c = el('canvas'); c.width = 164; c.height = 120;
  const hue = el('div', 'hue');
  box.append(c, hue);
  document.body.append(box);
  const r = sw.getBoundingClientRect();
  box.style.left = `${Math.min(r.left, innerWidth - 190)}px`; box.style.top = `${r.bottom + 4}px`;
  let [h, s, v] = rgb2hsv(...p.value);
  const alpha = p.value[3] ?? 1;
  const draw = () => {
    const g = c.getContext('2d');
    for (let y = 0; y < 120; y += 4) for (let x = 0; x < 164; x += 4) { g.fillStyle = css(hsv2rgb(h, 1 - y / 120, x / 164)); g.fillRect(x, y, 4, 4); }
  };
  const apply = () => {
    const rgb = hsv2rgb(h, s, v);
    sw.style.background = css(rgb);
    showHsv(info, h, s, v);
    player.set_material_param(p.name, new Float32Array([...rgb, alpha]));
  };
  draw();
  const pick = (ev) => { const b = c.getBoundingClientRect(); v = Math.min(Math.max((ev.clientX - b.left) / b.width, 0), 1); s = 1 - Math.min(Math.max((ev.clientY - b.top) / b.height, 0), 1); apply(); };
  const pickHue = (ev) => { const b = hue.getBoundingClientRect(); h = Math.min(Math.max((ev.clientX - b.left) / b.width, 0), 0.999); draw(); apply(); };
  for (const [t, f] of [[c, pick], [hue, pickHue]]) {
    t.onpointerdown = (ev) => { t.setPointerCapture(ev.pointerId); f(ev); t.onpointermove = f; };
    t.onpointerup = () => { t.onpointermove = null; };
  }
  setTimeout(() => document.addEventListener('pointerdown', function out(ev) { if (!box.contains(ev.target)) { box.remove(); document.removeEventListener('pointerdown', out); } }), 0);
}

// --- toolbar --------------------------------------------------------------------------------
function tbButton(w, g, title, onClick) {
  const b = el('div', 'tb');
  b.title = title;
  if (w !== null) { const a = el('img', 'w'); a.src = ui(w); const c = el('img', 'g'); c.src = ui(g); b.append(a, c); }
  b.onclick = onClick;
  $('toolbar').append(b);
  return b;
}

function menu(btn, entries) {
  document.querySelector('.menu')?.remove();
  const m = el('div', 'menu');
  for (const [label, f, hint] of entries) {
    const d = el('div', '', label);
    if (hint) d.append(' ', el('small', '', hint));
    d.onclick = (e) => { e.stopPropagation(); m.remove(); f(e); };
    m.append(d);
  }
  btn.style.position = 'relative'; btn.append(m);
  setTimeout(() => document.addEventListener('pointerdown', function out(ev) { if (!m.contains(ev.target)) { m.remove(); document.removeEventListener('pointerdown', out); } }), 0);
}

function download(name, text) {
  const a = el('a'); a.href = URL.createObjectURL(new Blob([text], { type: 'text/xml' })); a.download = name; a.click();
}

function openFile(accept, then) {
  const i = el('input'); i.type = 'file'; i.accept = accept;
  i.onchange = async () => { const f = i.files[0]; if (f) then(await f.text()); };
  i.click();
}

let modeButtons = {}, hqButton;
function buildToolbar() {
  const load = tbButton(8, 12, 'Load', () => menu(load, [
    ['Load Scene…', () => openFile('.sf', (t) => loadSelection(() => player.missing_for_scene_text(t), () => player.load_scene_text(t)))],
    ['Load Style…', () => openFile('.mf', (t) => { try { player.load_style_text(t); } catch (e) { alert(e.message || e); } })],
  ]));
  const save = tbButton(4, 34, 'Save', () => menu(save, [
    ['Save Scene…', () => download('scene.sf', player.scene_file())],
    ['Save Style…', () => download('style.mf', player.style_file())],
  ]));
  const cams = tbButton(10, 29, 'Cameras', () => menu(cams, [1, 2, 3, 4].map((n) => [`Camera ${n}`, (e) => player.camera(n - 1, e.shiftKey), '(Shift stores)'])));
  tbButton(13, 33, 'Save Image', () => { snapshot = true; });
  modeButtons.material = tbButton(7, 9, 'Get Material', () => setPick('material'));
  modeButtons.focus = tbButton(5, 15, 'Set Focus', () => setPick('focus'));
  modeButtons.pivot = tbButton(20, 6, 'Set Pivot', () => setPick('pivot'));
  hqButton = tbButton(null, null, 'Toggle Photorealism', () => player.toggle('hq'));
  hqButton.append(el('b', '', 'HQ'));
}

function setPick(m) { player.set_pick(player_state().pick === m ? '' : m); refresh(true); }

// --- status, input --------------------------------------------------------------------------
let lastState = 0, frames = 0, fpsT = performance.now(), snapshot = false, stats = true;
// After the player has thrown, guarded() skips calls and they return undefined;
// keep the last state then.
function player_state() {
  if (!state.__fresh) { const json = player.state(); if (json !== undefined) state = JSON.parse(json); state.__fresh = true; }
  return state;
}
function refresh(rebuild) {
  state.__fresh = false;
  const s = player_state();
  $('iters').textContent = s.iteration;
  $('indicator').classList.toggle('off', !s.rendering);
  $('mode').textContent = s.photoreal ? 'Photorealistic' : 'Interactive';
  hqButton?.classList.toggle('on', s.hq);
  for (const [k, b] of Object.entries(modeButtons)) b.classList.toggle('on', s.pick === k);
  canvas.style.cursor = s.pick ? 'crosshair' : '';
  if (rebuild && tab !== -1) openTab(tab);
  else refreshers.forEach((f) => f());
}

function resize() {
  const w = Math.max(1, Math.round(canvas.clientWidth)), h = Math.max(1, Math.round(canvas.clientHeight));
  if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; player?.resize(w, h); }
}

let started = performance.now();
function frame(now) {
  resize();
  player.frame(now);
  if (snapshot) {
    snapshot = false;
    canvas.toBlob((b) => { const a = el('a'); a.href = URL.createObjectURL(b); a.download = 'screenshot.png'; a.click(); });
  }
  frames++;
  if (now - lastState > 250) {
    lastState = now;
    const prevIter = state.iteration;
    refresh(false);
    if (state.iteration < prevIter || state.iteration <= 1) started = now;
    $('elapsed').textContent = ((now - started) / 1000).toFixed(1);
    if (now - fpsT > 1000) { $('fps').textContent = (frames * 1000 / (now - fpsT)).toFixed(1); frames = 0; fpsT = now; }
  }
  requestAnimationFrame(frame);
}

function input() {
  canvas.addEventListener('contextmenu', (e) => e.preventDefault());
  canvas.addEventListener('pointerdown', (e) => {
    canvas.focus();
    canvas.setPointerCapture(e.pointerId);
    player.pointer_down(e.button, e.offsetX, e.offsetY, e.ctrlKey || e.metaKey, e.shiftKey, e.altKey);
    refresh(e.button !== 0 || !!state.pick);
  });
  canvas.addEventListener('pointermove', (e) => player.pointer_move(e.offsetX, e.offsetY));
  canvas.addEventListener('pointerup', () => player.pointer_up());
  canvas.addEventListener('pointercancel', () => player.pointer_up());
  canvas.addEventListener('wheel', (e) => {
    e.preventDefault();
    const n = e.deltaMode === 1 ? -e.deltaY / 3 : -e.deltaY / 100;
    player.wheel(n, e.shiftKey, e.ctrlKey || e.metaKey);
  }, { passive: false });
  addEventListener('keydown', (e) => {
    if (e.target.tagName === 'INPUT') return;
    const k = e.key, ctrl = e.ctrlKey || e.metaKey;
    if (k === 'Escape') { $('ui').classList.toggle('hidden'); $('help').classList.add('hidden'); }
    else if (k === 'F1') { e.preventDefault(); $('help').classList.toggle('hidden'); }
    else if (k === 'F2') { e.preventDefault(); player.toggle('cycle'); }
    else if (k === 'F3') { e.preventDefault(); stats = !stats; $('status').style.opacity = stats ? 1 : 0; }
    else if (k === ' ') { e.preventDefault(); player.toggle('rendering'); }
    else if (k === 'a' || k === 'A') player.zoom_all();
    else if (k === 'w' || k === 'W') player.speed(true);
    else if (k === 's' || k === 'S') player.speed(false);
    else if (k === 'f' || k === 'F') { if (document.fullscreenElement) document.exitFullscreen(); else document.documentElement.requestFullscreen?.(); }
    else if (/^[1-4]$/.test(k)) { e.preventDefault(); player.camera(Number(k) - 1, ctrl); }
    else return;
    refresh(false);
  });
}

async function main() {
  if (!navigator.gpu) return fail('This port needs WebGPU (Chrome, Edge, or Safari 26 or newer).');
  try {
    await init();
    assets = await (await fetch('local/assets.json', { cache: 'no-cache' })).json();
    $('progress').textContent = 'Loading Design Garage…';
    const base = await fetchParts('base', assets.base);
    resize();
    $('progress').textContent = 'Compiling the ray tracing programs…';
    await new Promise((r) => setTimeout(r, 30));
    player = guarded(await WebPlayer.create(canvas, base));
    catalog = JSON.parse(player.catalog());
    const first = Math.max(0, catalog.scenes.findIndex((s) => s.name === 'Default'));
    const missing = player.missing('scene', first);
    const total = missing.reduce((s, p) => s + model(p).bytes, 0);
    let got = 0;
    for (const p of missing) {
      const m = model(p);
      const bytes = await fetchParts(m.file, m.parts, (n) => { got += n; $('progress').textContent = `Loading the first scene… ${Math.round(100 * got / total)}%`; });
      player.provide_model(p, bytes);
    }
    player.load_scene(first);
  } catch (e) {
    console.error(e);
    return fail(e.message || String(e));
  }
  TABS.forEach((t, i) => { const d = el('div', 'tab', t); d.onclick = () => openTab(tab === i ? -1 : i); $('tabs').append(d); });
  buildToolbar();
  input();
  $('loading').classList.add('hidden');
  $('ui').classList.remove('hidden');
  canvas.focus();
  requestAnimationFrame(frame);
}

main();
