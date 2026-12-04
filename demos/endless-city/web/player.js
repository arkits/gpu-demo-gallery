import init, { WebPlayer } from "./pkg/endless_city.js";

const canvas = document.querySelector("canvas");
const byId = (id) => document.getElementById(id);
const status = byId("status");
const navigation = byId("navigation");
const daylight = byId("day");
const sound = byId("sound");
const fullscreen = byId("fullscreen");
const help = byId("help");
const controls = byId("controls");
const tracks = ["city_music_loop.mp3", "dronemachine02.mp3", "preload_dronemystery.mp3",
  "preload_dronesci-fi01.mp3", "preload_dronewind03.mp3"].map((name) => {
  const audio = new Audio(new URL(`./local/${name}`, import.meta.url));
  audio.loop = true;
  audio.volume = 0;
  audio.preload = "none";
  return audio;
});
let soundPlaying = false;

function resizeCanvas() {
  const dpr = Math.min(devicePixelRatio || 1, 1.5);
  const width = Math.max(1, Math.round(canvas.clientWidth * dpr));
  const height = Math.max(1, Math.round(canvas.clientHeight * dpr));
  canvas.width = width;
  canvas.height = height;
}

async function content(name) {
  const response = await fetch(new URL(`./local/${name}`, import.meta.url));
  if (!response.ok) throw new Error(`Could not load ${name} (HTTP ${response.status}).`);
  return new Uint8Array(await response.arrayBuffer());
}

async function loadDetailMaps(player) {
  if (!player.needs_detail_maps()) return;
  const text = new TextDecoder().decode(await content("detail-parts.txt"));
  for (const name of text.trim().split(/\r?\n/)) {
    if (!/^detail-\d\d\.bin$/.test(name)) throw new Error("Invalid texture detail manifest.");
    player.load_detail_maps(await content(name));
    await new Promise(requestAnimationFrame);
  }
  if (player.needs_detail_maps()) throw new Error("Incomplete surface mip chains.");
}

async function boot() {
  if (!navigator.gpu) throw new Error("A browser with WebGPU enabled is required.");
  resizeCanvas();
  const [, scene, normals, displacement] = await Promise.all([
    init(), content("scene.bin"), content("norm.bin"), content("disp.bin"),
  ]);
  status.textContent = "Building the city…";
  const player = guarded(await WebPlayer.create(canvas, scene, normals, displacement));
  const handled = new Set(["f1", "f2", "f3", "0", "1", "2", "3", "6", "7", "9",
    "h", "j", "p", "w", "a", "s", "d", "x", "c", " ", "shift",
    "arrowup", "arrowdown", "arrowleft", "arrowright"]);

  function send(key, down) {
    player.key(key, down);
    if (down && /^f[123]$/i.test(key)) navigation.value = key.toUpperCase();
    if (down && key.toLowerCase() === "j") {
      daylight.setAttribute("aria-pressed", String(daylight.getAttribute("aria-pressed") !== "true"));
    }
  }
  function action(key) {
    send(key, true);
    send(key, false);
    canvas.focus();
  }
  navigation.addEventListener("change", () => action(navigation.value));
  daylight.addEventListener("click", () => action("j"));
  sound.addEventListener("click", async () => {
    sound.disabled = true;
    if (!soundPlaying) {
      try {
        await Promise.all(tracks.map((track) => track.play()));
        soundPlaying = true;
      } catch {
        tracks.forEach((track) => track.pause());
        sound.title = "Audio could not be started";
      }
    } else {
      tracks.forEach((track) => track.pause());
      soundPlaying = false;
    }
    sound.setAttribute("aria-pressed", String(soundPlaying));
    sound.disabled = false;
  });
  fullscreen.hidden = !document.fullscreenEnabled;
  fullscreen.addEventListener("click", async () => {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await document.documentElement.requestFullscreen();
    } catch (error) {
      fullscreen.title = error.message;
    }
  });
  document.addEventListener("fullscreenchange", () => {
    fullscreen.setAttribute("aria-pressed", String(!!document.fullscreenElement));
  });
  help.addEventListener("click", () => {
    controls.hidden = !controls.hidden;
    help.setAttribute("aria-expanded", String(!controls.hidden));
  });
  addEventListener("keydown", (event) => {
    const key = event.key.toLowerCase();
    if (!handled.has(key) || event.altKey || event.ctrlKey || event.metaKey
        || event.target?.matches?.("button,select")) return;
    event.preventDefault();
    if (!event.repeat) send(key, true);
  });
  addEventListener("keyup", (event) => { if (handled.has(event.key.toLowerCase())) send(event.key, false); });
  addEventListener("blur", () => player.release_all());
  canvas.addEventListener("pointerdown", (event) => {
    canvas.focus();
    canvas.setPointerCapture(event.pointerId);
  });
  canvas.addEventListener("pointermove", (event) => {
    if (canvas.hasPointerCapture(event.pointerId)) player.look(event.movementX / Math.max(1, canvas.clientWidth),
      event.movementY / Math.max(1, canvas.clientHeight));
  });
  canvas.addEventListener("wheel", (event) => {
    if (player.navigation() !== 1) return;
    event.preventDefault();
    player.zoom(event.deltaY);
  }, { passive: false });

  const observer = new ResizeObserver(() => {
    resizeCanvas();
    player.resize(canvas.width, canvas.height);
    player.set_ui_scale(canvas.width / Math.max(1, canvas.clientWidth));
  });
  observer.observe(canvas);
  const draw = (now) => {
    player.frame(now * 0.001);
    if (soundPlaying) player.audio_levels().forEach((level, index) => { tracks[index].volume = level; });
    requestAnimationFrame(draw);
  };
  requestAnimationFrame((now) => {
    draw(now);
    byId("loading").hidden = true;
    byId("rail").hidden = false;
    loadDetailMaps(player).catch((error) => console.warn("Surface detail could not be loaded.", error));
  });
}

boot().catch((error) => {
  status.textContent = error.message || String(error);
  console.error(error);
});
