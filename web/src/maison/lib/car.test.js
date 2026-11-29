import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isCar, carsOf, parsed, openNow, editable, planProblem, planText, per100, chargeEnds } from './car.js';

const drivers = [{ instance: 'hyundai', kind: 'hyundai' }, { instance: 'z2m', kind: 'z2m' }];
const car = { id: 'hyundai:car_1', instance: 'hyundai', native_name: 'IONIQ 5', points: [] };
const lamp = { id: 'z2m:0x1', instance: 'z2m', native_name: 'Lampe', points: [] };

test('a car is a device of a car driver', () => {
  assert.equal(isCar(car, drivers), true);
  assert.equal(isCar(lamp, drivers), false);
  assert.equal(isCar(car, []), false);
  assert.equal(isCar(null, drivers), false);
  assert.deepEqual(carsOf({ a: lamp, b: car }, drivers).map((d) => d.id), ['hyundai:car_1']);
});

test('json values from the driver are read, never thrown', () => {
  assert.deepEqual(parsed('[1,2]'), [1, 2]);
  assert.equal(parsed('{bad', 'x'), 'x');
  assert.equal(parsed(null), null);
});

test('what is open, in order', () => {
  const values = { trunk_open: true, door_front_left: true, hood_open: false };
  assert.deepEqual(openNow((k) => values[k] ?? null), ['door_front_left', 'trunk_open']);
});

test('a plan the car gave is completed, checked and sent in its order', () => {
  const plan = editable({ charging: true, departures: [{ enabled: true, time: '07:30', days: [5, 1], temperature: 30 }] });
  assert.equal(plan.offpeak_start, '22:00');
  assert.equal(plan.departures[1].time, '07:00');
  assert.equal(planProblem(plan), null);
  const sent = JSON.parse(planText(plan));
  assert.deepEqual(sent.departures[0].days, [1, 5]);
  assert.equal(sent.departures[0].temperature, 27, 'Hyundai warms a departure to 27 °C at most');
  plan.departures[1].enabled = true;
  assert.equal(planProblem(plan), 'salon.voiture.depart.aucun_jour');
  plan.departures[1].days = [0];
  plan.offpeak_end = '25:00';
  assert.equal(planProblem(plan), 'salon.voiture.depart.heure_invalide');
});

test('figures of a day and of a charge', () => {
  assert.ok(Math.abs(per100({ kwh: 5.4, km: 30 }) - 18) < 1e-9);
  assert.equal(per100({ kwh: 5.4, km: 0 }), null);
  assert.equal(chargeEnds(30, 0), 1_800_000);
  assert.equal(chargeEnds(0, 0), null);
});

test('an order is named and followed while it travels', async () => {
  const { orderWord, inFlight, elapsed } = await import('./car.js');
  assert.equal(orderWord('locked', true), 'verrouiller');
  assert.equal(orderWord('locked', false), 'deverrouiller');
  assert.equal(orderWord('hazard', 'lights_horn'), 'detresse_klaxon');
  assert.equal(orderWord('windows', 'vent'), 'vitres_vent');
  assert.equal(inFlight({ state: 'sent', since: 0 }, 60_000), true);
  assert.equal(inFlight({ state: 'sent', since: 0 }, 200_000), false, 'never stuck');
  assert.equal(inFlight({ state: 'done', since: 0 }, 1000), false);
  assert.equal(elapsed(0, 85_000), '1:25');
});
