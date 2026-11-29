import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

// Render the car card with a synthetic hub: no API, no car.
let vite;
let hub;
let render;
let CarCard;
const localStorageDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
before(async () => {
  delete globalThis.localStorage;
  globalThis.document = { querySelector: () => null, documentElement: {} };
  vite = await createServer({ root: fileURLToPath(new URL('../../../', import.meta.url)), server: { middlewareMode: true, watch: null }, logLevel: 'error' });
  ({ render } = await vite.ssrLoadModule('svelte/server'));
  ({ hub } = await vite.ssrLoadModule('/src/lib/hub.svelte.js'));
  CarCard = (await vite.ssrLoadModule('/src/maison/ui/CarCard.svelte')).default;
});
after(async () => {
  await vite?.close();
  delete globalThis.document;
  if (localStorageDescriptor) Object.defineProperty(globalThis, 'localStorage', localStorageDescriptor);
});

const id = 'hyundai:car_1';
const point = (key, write = true, kind = 'binary') => ({ key, label: key, kind: { type: kind }, access: { read: true, write }, semantic: 'other' });
function car(lastOrder) {
  const state = { battery: { value: 80, ts: Date.now() }, locked: { value: true, ts: Date.now() } };
  if (lastOrder) state.last_order = { value: JSON.stringify(lastOrder), ts: Date.now() };
  hub.drivers = [{ instance: 'hyundai', kind: 'hyundai' }];
  hub.devices = {
    [id]: {
      id,
      instance: 'hyundai',
      native_name: 'IONIQ 5',
      model: 'IONIQ 5',
      online: true,
      points: [point('battery', false, 'numeric'), point('locked'), point('climate'), point('refresh', true, 'enum'), point('last_order', false, 'text')],
      state,
    },
  };
}

test('an order on its way greys the buttons and says where it is', () => {
  car({ key: 'locked', value: true, state: 'sent', since: Date.now() - 25_000, at: Date.now() });
  const html = render(CarCard, { props: { id } }).body;
  assert.match(html, /Verrouiller · transmis, la voiture exécute… 0:2[45]/);
  assert.match(html, /<button class="act[^"]*going[^"]*"[^>]*disabled/);
});

test('the last outcome stays under the buttons, which take orders again', () => {
  car({ key: 'locked', value: false, state: 'refused', since: Date.now() - 5000, at: Date.now(), message: 'Un ordre est déjà en cours' });
  const html = render(CarCard, { props: { id } }).body;
  assert.match(html, /Déverrouiller · non envoyé : Un ordre est déjà en cours/);
  assert.doesNotMatch(html, /disabled/);
  car({ key: 'climate', value: true, state: 'done', since: Date.now() - 60_000, at: Date.now() });
  assert.match(render(CarCard, { props: { id } }).body, /Démarrer la clim · fait à/);
});
