// The cars of the house (a connected car's driver: Hyundai Bluelink), for
// the Voiture page and the map. Pure helpers: no store, no network.

/** The driver kinds whose devices are cars. */
export const CAR_KINDS = ['hyundai'];

/** Whether a device is a car: its instance runs a car driver. */
export function isCar(device, drivers) {
  if (!device || typeof device.instance !== 'string') return false;
  return (drivers ?? []).some((d) => d?.instance === device.instance && CAR_KINDS.includes(d.kind));
}

/** The cars, by name. */
export function carsOf(devices, drivers) {
  return Object.values(devices ?? {})
    .filter((d) => isCar(d, drivers))
    .sort((a, b) => String(a.native_name ?? a.id).localeCompare(String(b.native_name ?? b.id)));
}

/** A point's value that the driver gives as JSON text; `fallback` when absent or unreadable. */
export function parsed(text, fallback = null) {
  if (typeof text !== 'string' || !text) return fallback;
  try {
    return JSON.parse(text);
  } catch {
    return fallback;
  }
}

/** What is open on the car (keys of the points that say `true`), in a stable order. */
export const OPENINGS = [
  'door_front_left',
  'door_front_right',
  'door_rear_left',
  'door_rear_right',
  'trunk_open',
  'hood_open',
  'window_front_left',
  'window_front_right',
  'window_rear_left',
  'window_rear_right',
  'sunroof_open',
  'charge_port_open',
];

export function openNow(value) {
  return OPENINGS.filter((k) => value(k) === true);
}

/** Whether the car reports any opening at all (some cars report none). */
export function reportsOpenings(points) {
  return OPENINGS.some((k) => points.some((p) => p.key === k));
}

/** The four tyres, front left first: [key, pressure in bar or null]. */
export const TYRES = ['tyre_front_left', 'tyre_front_right', 'tyre_rear_left', 'tyre_rear_right'];

/** When a charge ends, from its minutes left (`now` in ms). */
export function chargeEnds(minutes, now) {
  return typeof minutes === 'number' && minutes > 0 ? now + minutes * 60_000 : null;
}

/** Hyundai's day order: 0 = Sunday … 6 = Saturday; shown Monday first. */
export const WEEK = [1, 2, 3, 4, 5, 6, 0];

const time = /^([01]\d|2[0-3]):[0-5]\d$/;

/** A plan as the page edits it, filled where the car said nothing. */
export function editable(plan) {
  const departure = (d) => ({
    enabled: d?.enabled === true,
    time: time.test(d?.time ?? '') ? d.time : '07:00',
    days: Array.isArray(d?.days) ? d.days.filter((x) => Number.isInteger(x) && x >= 0 && x <= 6) : [],
    climate: d?.climate === true,
    temperature: typeof d?.temperature === 'number' ? d.temperature : 21,
    defrost: d?.defrost === true,
  });
  const p = plan ?? {};
  return {
    charging: p.charging === true,
    offpeak_only: p.offpeak_only === true,
    offpeak_start: time.test(p.offpeak_start ?? '') ? p.offpeak_start : '22:00',
    offpeak_end: time.test(p.offpeak_end ?? '') ? p.offpeak_end : '06:00',
    departures: [departure(p.departures?.[0]), departure(p.departures?.[1])],
  };
}

/** Why a plan cannot be sent (a catalogue key), or null. */
export function planProblem(plan) {
  for (const t of [plan.offpeak_start, plan.offpeak_end, ...plan.departures.map((d) => d.time)]) {
    if (!time.test(t)) return 'salon.voiture.depart.heure_invalide';
  }
  if (plan.departures.some((d) => d.enabled && d.days.length === 0)) return 'salon.voiture.depart.aucun_jour';
  return null;
}

/** The plan as the driver takes it (JSON text), days in Hyundai's order. */
export function planText(plan) {
  return JSON.stringify({
    ...plan,
    departures: plan.departures.map((d) => ({ ...d, days: [...new Set(d.days)].sort((a, b) => a - b), temperature: Math.min(27, Math.max(17, Math.round(d.temperature * 2) / 2)) })),
  });
}

/** kWh/100 km from a day's row, or null. */
export function per100(row) {
  return typeof row?.kwh === 'number' && typeof row?.km === 'number' && row.km > 0 ? (row.kwh / row.km) * 100 : null;
}

/** The orders the car page sends (its settings are not orders: Moli keeps them). */
export const ORDER_KEYS = new Set([
  'locked',
  'climate',
  'climate_max',
  'charging',
  'refresh',
  'hazard',
  'charge_port_open',
  'valet',
  'charge_limit_ac',
  'charge_limit_dc',
  'charging_current',
  'windows',
  'v2l_limit',
  'schedule',
]);

/** The words of an order (a catalogue key under `salon.voiture.ordre.`). */
export function orderWord(key, value) {
  const yes = value === true || value === 'true';
  switch (key) {
    case 'locked':
      return yes ? 'verrouiller' : 'deverrouiller';
    case 'climate':
      return yes ? 'clim' : 'clim_arret';
    case 'charging':
      return yes ? 'charge' : 'charge_arret';
    case 'charge_port_open':
      return yes ? 'trappe_ouvrir' : 'trappe_fermer';
    case 'hazard':
      return value === 'lights_horn' ? 'detresse_klaxon' : 'detresse';
    case 'valet':
      return value === 'on' ? 'voiturier_on' : 'voiturier_off';
    case 'windows':
      return `vitres_${value}`;
    case 'charge_limit_ac':
    case 'charge_limit_dc':
      return 'limite';
    case 'charging_current':
      return 'intensite';
    case 'climate_max':
      return 'clim_max';
    case 'refresh':
      return 'reveil';
    case 'schedule':
      return 'programme';
    case 'v2l_limit':
      return 'v2l';
    default:
      return 'autre';
  }
}

/** How long Moli may follow an order (Hyundai's record: 90 s, then a read). */
export const ORDER_WINDOW = 150_000;

/** Whether the car's last order is still on its way at `now` (ms). */
export function inFlight(order, now) {
  return Boolean(order) && ['sending', 'sent'].includes(order.state) && now - (order.since ?? 0) < ORDER_WINDOW;
}

/** « 0:25 », the time since an order went. */
export function elapsed(since, now) {
  const s = Math.max(0, Math.round((now - since) / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}
