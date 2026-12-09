import init, { WebPlayer } from './pkg/gsync_pendulum.js';

const canvas = document.querySelector('#scene');
const stage = document.querySelector('#stage');
const status = document.querySelector('#status');
const controls = document.querySelector('#controls');
const syncButtons = [...document.querySelectorAll('[data-sync]')];
const rateButtons = [...document.querySelectorAll('[data-rate]')];
const toggles = new Map([...document.querySelectorAll('[data-toggle]')].map(button => [button.dataset.toggle, button]));
const low = document.querySelector('#low');
const high = document.querySelector('#high');
const spin = document.querySelector('#spin');
let player;

async function asset(name) {
  const response = await fetch(`./local/${name}.bin`);
  if (!response.ok) throw new Error(`Could not load ${name} (HTTP ${response.status})`);
  return new Uint8Array(await response.arrayBuffer());
}

function select(buttons, selected) {
  for (const button of buttons) button.setAttribute('aria-pressed', button === selected);
}

function pressed(toggle, value) {
  toggles.get(toggle).setAttribute('aria-pressed', value);
}

function range(min, max) {
  low.value = min;
  high.value = max;
  document.querySelector('#min-value').value = min;
  document.querySelector('#max-value').value = max;
}

function command(name) {
  if (toggles.has(name)) pressed(name, toggles.get(name).getAttribute('aria-pressed') !== 'true');
  if (name === 'focus' || name === 'orbit') spin.value = name === 'focus' ? 0 : 0.5;
  if (name === 'orbit') pressed('zoom', true);
  const sync = syncButtons.find(button => button.dataset.sync === name);
  if (sync) select(syncButtons, sync);
  const rate = rateButtons.find(button => button.dataset.rate === name);
  if (rate) {
    select(rateButtons, rate);
    const [min, max = min] = name.split('–').map(Number);
    range(min, max);
  }
  player?.command(name);
}

for (const button of controls.querySelectorAll('button')) {
  button.addEventListener('click', () => command(button.dataset.sync ?? button.dataset.rate ??
    button.dataset.action ?? button.dataset.toggle));
}
for (const slider of [low, high]) {
  slider.addEventListener('input', () => {
    if (+low.value > +high.value) (slider === low ? high : low).value = slider.value;
    range(+low.value, +high.value);
    select(rateButtons, null);
    player?.rates(+low.value, +high.value);
  });
}
spin.addEventListener('input', () => player?.spin(+spin.value));

async function fullscreen() {
  try {
    if (document.fullscreenElement) await document.exitFullscreen();
    else await stage.requestFullscreen();
  } catch (error) {
    status.textContent = error.message;
    status.hidden = false;
    setTimeout(() => { if (player) status.hidden = true; }, 3500);
  }
}
document.querySelector('#fullscreen').addEventListener('click', fullscreen);
document.querySelector('#exit-fullscreen').addEventListener('click', fullscreen);

let pointer;
canvas.addEventListener('pointerdown', event => {
  if (!player || event.button !== 0 || pointer !== undefined) return;
  pointer = event.pointerId;
  canvas.setPointerCapture(pointer);
});
canvas.addEventListener('pointermove', event => {
  if (event.pointerId === pointer) player?.look(event.movementX, event.movementY);
});
canvas.addEventListener('lostpointercapture', event => {
  if (event.pointerId === pointer) pointer = undefined;
});
canvas.addEventListener('wheel', event => {
  if (player && toggles.get('zoom').getAttribute('aria-pressed') === 'true') {
    event.preventDefault();
    player?.zoom(event.deltaY * (event.deltaMode === 1 ? 16 : 1));
  }
}, { passive: false });

const keys = {
  '1': 'off', '2': 'fixed', '3': 'variable', '4': '40', '5': '50', '6': '60',
  '7': '40–60', '8': '35–50', '0': 'sign', ' ': 'reset',
  f: 'focus', o: 'orbit', t: 'pattern', m: 'zoom', s: 'samples'
};
window.addEventListener('keydown', event => {
  if (!player || event.repeat || event.altKey || event.ctrlKey || event.metaKey ||
      event.target.closest('button, input, textarea, select, summary, a')) return;
  const action = keys[event.key.toLowerCase()];
  if (action) {
    event.preventDefault();
    command(action);
  }
});

function resize() {
  const rect = canvas.getBoundingClientRect();
  const scale = Math.min(window.devicePixelRatio, 1.5, 1920 / Math.max(1, rect.width),
    1200 / Math.max(1, rect.height));
  const width = Math.max(1, Math.round(rect.width * scale));
  const height = Math.max(1, Math.round(rect.height * scale));
  if (canvas.width === width && canvas.height === height) return;
  canvas.width = width;
  canvas.height = height;
  player?.resize(width, height);
}

try {
  if (!navigator.gpu) throw new Error('This demo requires a browser with WebGPU enabled.');
  const [, meshes, textures] = await Promise.all([init(), asset('meshes'), asset('textures')]);
  resize();
  player = guarded(await WebPlayer.create(canvas, meshes, textures));
  new ResizeObserver(resize).observe(canvas);
  resize();
  controls.inert = false;
  status.hidden = true;
  let labelAt = 0;
  const fps = document.querySelector('#fps');
  function frame(now) {
    try {
      player.frame(now);
      if (now >= labelAt) {
        fps.value = `${player.fps().toFixed(1)} fps`;
        labelAt = now + 200;
      }
      requestAnimationFrame(frame);
    } catch (error) {
      status.hidden = false;
      status.textContent = plainError(error);
      controls.inert = true;
    }
  }
  requestAnimationFrame(frame);
} catch (error) {
  status.hidden = false;
  status.textContent = plainError(error);
}
