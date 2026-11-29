<script>
  import { hub, home, device, value, since, nameOf, act, num, clock, relative, reachable } from '../lib/home.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import { openNow, reportsOpenings, TYRES, chargeEnds, parsed, ORDER_KEYS, orderWord, inFlight, elapsed } from '../lib/car.js';
  import Icon from './Icon.svelte';
  import CarSchedule from './CarSchedule.svelte';
  import CarTrips from './CarTrips.svelte';

  /** One car (Hyundai Bluelink): its state at a glance, the orders it
   *  takes, the climate and charging settings, what is open, the tyres, the
   *  warnings, where it is parked, its departures and its trips. Every
   *  value is the car's last report: its age is said at the top. */
  let { id } = $props();

  const d = $derived(device(id));
  const v = (k) => value(id, k);
  const has = (k) => d?.points.some((p) => p.key === k) ?? false;
  const can = (k) => d?.points.some((p) => p.key === k && p.access?.write) ?? false;
  const ok = $derived(reachable(id));
  const name = $derived(nameOf(id));

  const reported = $derived(since(id, 'updated') ?? since(id, 'battery') ?? since(id, 'locked'));
  const battery = $derived(v('battery'));
  const locked = $derived(v('locked'));
  const charging = $derived(v('charging') === true);
  const plugged = $derived(v('plugged') === true);
  const climate = $derived(v('climate') === true);
  const ends = $derived(charging ? chargeEnds(v('charge_remaining'), reported ?? home.now) : null);
  const open = $derived(openNow(v));
  const warnings = $derived(v('alert') === true ? String(v('detail') ?? '') : '');
  const located = $derived(Number.isFinite(v('latitude')) && Number.isFinite(v('longitude')));

  const label = (key) => d?.points.find((p) => p.key === key)?.label ?? key;
  const order = (key, val, what) => act(`${id}/${key}`, val, t(what, { nom: name }));

  // The climate settings of the next start (kept by Moli, sent with it).
  const SEATS = ['off', 'heat_low', 'heat_medium', 'heat_high', 'cool_low', 'cool_medium', 'cool_high'];
  const seatWord = (s) => t(`salon.voiture.siege.${s}`);
  function setting(key, val) {
    act(`${id}/${key}`, val, t('salon.voiture.act_reglage', { nom: name }));
  }
  function stepTemp(delta) {
    const now = Number(v('climate_temperature') ?? 21);
    setting('climate_temperature', Math.min(30, Math.max(14, Math.round((now + delta) * 2) / 2)));
  }
  const LIMITS = [50, 60, 70, 80, 90, 100];

  // The order on its way: one at a time (Hyundai refuses a second one while
  // the first runs), its progress said under the buttons.
  const last = $derived(parsed(v('last_order')));
  const asking = $derived(
    Object.keys(hub.pending).find((p) => p.startsWith(`${id}/`) && ORDER_KEYS.has(p.slice(id.length + 1)))?.slice(id.length + 1) ?? null,
  );
  let tick = $state(Date.now());
  const busy = $derived(asking != null || inFlight(last, tick));
  const going = $derived(inFlight(last, tick) ? last.key : asking);
  $effect(() => {
    if (!busy && !(last && tick - (last.at ?? 0) < 120_000)) return;
    const timer = setInterval(() => (tick = Date.now()), 1000);
    return () => clearInterval(timer);
  });
  const lastWord = $derived(last ? t(`salon.voiture.ordre.${orderWord(last.key, last.value)}`) : '');

  let more = $state(false);
  let horn = $state(false);
</script>

<section class="card car" data-state={charging ? 'charging' : climate ? 'climate' : 'idle'}>
  <div class="head">
    <span class="logo"><Icon name="car" size={22} /></span>
    <div class="title">
      <h2>{name}</h2>
      <span class="muted">{d?.model ?? d?.manufacturer ?? ''}{reported ? ` · ${t('salon.voiture.releve', { quand: relative(reported, home.now) })}` : ''}</span>
    </div>
    {#if !ok}
      <span class="chip alert">{t('salon.voiture.injoignable')}</span>
    {:else if warnings}
      <span class="chip alert"><Icon name="warning" size={14} />{t('salon.voiture.alerte')}</span>
    {/if}
  </div>

  <!-- At a glance -->
  <div class="glance">
    {#if has('battery')}
      <div class="gauge">
        <small>{t('salon.voiture.batterie')}</small>
        <strong class="num">{num(battery)} %</strong>
        <div class="bar" role="progressbar" aria-valuenow={battery ?? 0} aria-valuemin="0" aria-valuemax="100"><i style:width="{Math.min(100, Number(battery ?? 0))}%"></i></div>
      </div>
    {/if}
    {#if has('range')}
      <div class="fact"><small>{t('salon.voiture.autonomie')}</small><strong class="num">{num(v('range'))} km</strong></div>
    {/if}
    {#if has('fuel_level')}
      <div class="fact"><small>{label('fuel_level')}</small><strong class="num">{num(v('fuel_level'))} %</strong></div>
    {/if}
    {#if has('odometer')}
      <div class="fact"><small>{label('odometer')}</small><strong class="num">{num(v('odometer'))} km</strong></div>
    {/if}
  </div>

  <div class="chips">
    <span class="chip" class:good={locked === true} class:alert={locked === false}>
      <Icon name={locked === false ? 'lock-open' : 'lock'} size={14} />{locked === true ? t('salon.voiture.verrouillee') : locked === false ? t('salon.voiture.deverrouillee') : t('salon.voiture.verrou_inconnu')}
    </span>
    {#if charging}
      <span class="chip warm"><Icon name="bolt" size={14} />{t('salon.voiture.en_charge')}{typeof v('charge_power') === 'number' && v('charge_power') > 0 ? ` · ${num(v('charge_power') / 1000, 1)} kW` : ''}{ends ? ` · ${t('salon.voiture.fin_vers', { heure: clock(ends) })}` : ''}</span>
    {:else if plugged}
      <span class="chip cool"><Icon name="flash" size={14} />{t('salon.voiture.branchee')}</span>
    {/if}
    {#if climate}<span class="chip warm"><Icon name="fan" size={14} />{t('salon.voiture.clim_en_marche')}</span>{/if}
    {#if v('ready') === true}<span class="chip">{label('ready')}</span>{/if}
  </div>

  <!-- The orders -->
  <div class="controls">
    {#if can('locked')}
      <button class="act" class:going={going === 'locked'} disabled={busy} onclick={() => order('locked', locked !== true, locked === true ? 'salon.voiture.act_deverrouiller' : 'salon.voiture.act_verrouiller')}>
        <Icon name={locked === true ? 'lock-open' : 'lock'} size={18} />{locked === true ? t('salon.voiture.deverrouiller') : t('salon.voiture.verrouiller')}
      </button>
    {/if}
    {#if can('climate')}
      <button class="act" class:lit={climate} class:going={going === 'climate'} disabled={busy} onclick={() => order('climate', !climate, climate ? 'salon.voiture.act_clim_arret' : 'salon.voiture.act_clim')}>
        <Icon name="fan" size={18} />{climate ? t('salon.voiture.clim_arreter') : t('salon.voiture.clim_demarrer')}
      </button>
    {/if}
    {#if can('climate_max')}
      <button class="act" class:going={going === 'climate_max'} disabled={busy} onclick={() => order('climate_max', 'start', 'salon.voiture.act_clim_max')}><Icon name="fire" size={18} />{t('salon.voiture.clim_max')}</button>
    {/if}
    {#if can('charging')}
      <button class="act" class:lit={charging} class:going={going === 'charging'} disabled={busy} onclick={() => order('charging', !charging, charging ? 'salon.voiture.act_charge_arret' : 'salon.voiture.act_charge')}>
        <Icon name="bolt" size={18} />{charging ? t('salon.voiture.charge_arreter') : t('salon.voiture.charge_demarrer')}
      </button>
    {/if}
    {#if can('refresh')}
      <button class="act" class:going={going === 'refresh'} disabled={busy} onclick={() => order('refresh', 'wake', 'salon.voiture.act_reveil')} title={t('salon.voiture.reveiller_aide')}><Icon name="repeat" size={18} />{t('salon.voiture.reveiller')}</button>
    {/if}
    {#if can('hazard') || can('valet') || can('charge_port_open')}
      <button class="act" aria-expanded={more} onclick={() => (more = !more)}><Icon name="dots" size={18} />{t('salon.voiture.plus')}</button>
    {/if}
  </div>
  {#if more}
    <div class="controls more">
      {#if can('hazard')}
        <button class="act" class:going={going === 'hazard'} disabled={busy} onclick={() => order('hazard', horn ? 'lights_horn' : 'lights', 'salon.voiture.act_detresse')}><Icon name="warning" size={18} />{t('salon.voiture.detresse')}</button>
        <label class="check"><input type="checkbox" bind:checked={horn} />{t('salon.voiture.avec_klaxon')}</label>
      {/if}
      {#if can('charge_port_open')}
        <button class="act" class:going={going === 'charge_port_open'} disabled={busy} onclick={() => order('charge_port_open', v('charge_port_open') !== true, 'salon.voiture.act_trappe')}>
          {v('charge_port_open') === true ? t('salon.voiture.trappe_fermer') : t('salon.voiture.trappe_ouvrir')}
        </button>
      {/if}
      {#if can('valet')}
        <button class="act" class:going={going === 'valet'} disabled={busy} onclick={() => order('valet', 'on', 'salon.voiture.act_voiturier')}>{t('salon.voiture.voiturier_on')}</button>
        <button class="act" class:going={going === 'valet'} disabled={busy} onclick={() => order('valet', 'off', 'salon.voiture.act_voiturier')}>{t('salon.voiture.voiturier_off')}</button>
      {/if}
      <p class="muted note">{t('salon.voiture.essai')}</p>
    </div>
  {/if}

  {#if inFlight(last, tick)}
    <p class="order" data-state="going" role="status">
      <span class="spin"></span>{lastWord} · {last.state === 'sending' ? t('salon.voiture.ordre.envoi') : `${t('salon.voiture.ordre.transmis')} ${elapsed(last.since, tick)}`}
    </p>
  {:else if asking}
    <p class="order" data-state="going" role="status"><span class="spin"></span>{t(`salon.voiture.ordre.${orderWord(asking, hub.pending[`${id}/${asking}`])}`)} · {t('salon.voiture.ordre.envoi')}</p>
  {:else if last}
    <p class="order" data-state={last.state} role="status">
      {#if last.state === 'done'}
        <Icon name="ok" size={16} />{lastWord} · {t('salon.voiture.ordre.fait', { heure: clock(last.at) })}
      {:else if last.state === 'failed'}
        <Icon name="ko" size={16} />{lastWord} · {t('salon.voiture.ordre.echoue')}{last.message ? ` : ${last.message}` : ''}
      {:else if last.state === 'no_answer'}
        <Icon name="ko" size={16} />{lastWord} · {t('salon.voiture.ordre.sans_reponse')}
      {:else if last.state === 'refused'}
        <Icon name="ko" size={16} />{lastWord} · {t('salon.voiture.ordre.refuse', { why: last.message ?? '' })}
      {:else}
        <Icon name="clock" size={16} />{lastWord} · {t('salon.voiture.ordre.sans_nouvelles')}
      {/if}
    </p>
  {/if}

  <!-- Climate at the next start -->
  {#if can('climate_temperature')}
    <details class="block">
      <summary><Icon name="fan" size={16} />{t('salon.voiture.clim_reglages')} <span class="muted">{num(v('climate_temperature'), 1)} °C · {t('salon.voiture.minutes', { n: num(v('climate_minutes')) })}</span></summary>
      <div class="rows">
        <div class="row">
          <span>{t('salon.voiture.temperature')}</span>
          <span class="stepper">
            <button onclick={() => stepTemp(-0.5)} aria-label="−">−</button>
            <b class="num">{num(v('climate_temperature'), 1)} °C</b>
            <button onclick={() => stepTemp(0.5)} aria-label="+">+</button>
          </span>
        </div>
        <label class="row"><span>{t('salon.voiture.duree')}</span>
          <select value={v('climate_minutes')} onchange={(e) => setting('climate_minutes', Number(e.currentTarget.value))}>
            {#each [5, 10, 15, 20, 25, 30] as m (m)}<option value={m}>{t('salon.voiture.minutes', { n: m })}</option>{/each}
          </select>
        </label>
        <label class="row"><span>{t('salon.voiture.degivrage')}</span><input type="checkbox" checked={v('climate_defrost') === true} onchange={(e) => setting('climate_defrost', e.currentTarget.checked)} /></label>
        <label class="row"><span>{t('salon.voiture.lunette')}</span><input type="checkbox" checked={v('climate_heating') === true} onchange={(e) => setting('climate_heating', e.currentTarget.checked)} /></label>
        <label class="row"><span>{t('salon.voiture.volant')}</span>
          <select value={v('climate_steering_wheel') ?? 'off'} onchange={(e) => setting('climate_steering_wheel', e.currentTarget.value)}>
            {#each ['off', 'low', 'high'] as w (w)}<option value={w}>{t(`salon.voiture.volant_${w}`)}</option>{/each}
          </select>
        </label>
        {#each ['front_left', 'front_right', 'rear_left', 'rear_right'] as seat (seat)}
          <label class="row"><span>{t(`salon.voiture.siege_${seat}`)}</span>
            <select value={v(`climate_seat_${seat}`) ?? 'off'} onchange={(e) => setting(`climate_seat_${seat}`, e.currentTarget.value)}>
              {#each SEATS as s (s)}<option value={s}>{seatWord(s)}</option>{/each}
            </select>
          </label>
        {/each}
        <p class="muted note">{t('salon.voiture.clim_aide')}</p>
      </div>
    </details>
  {/if}

  <!-- Charging -->
  {#if can('charge_limit_ac')}
    <details class="block">
      <summary><Icon name="bolt" size={16} />{t('salon.voiture.charge')} <span class="muted">{num(v('charge_limit_ac'))} % · {num(v('charge_limit_dc'))} %</span></summary>
      <div class="rows">
        {#each ['charge_limit_ac', 'charge_limit_dc'] as key (key)}
          <label class="row"><span>{label(key)}</span>
            <select value={v(key)} disabled={busy} onchange={(e) => order(key, Number(e.currentTarget.value), 'salon.voiture.act_limite')}>
              {#if !LIMITS.includes(v(key))}<option value={v(key)}>—</option>{/if}
              {#each LIMITS as l (l)}<option value={l}>{l} %</option>{/each}
            </select>
          </label>
        {/each}
        {#if can('charging_current')}
          <label class="row"><span>{label('charging_current')}</span>
            <select value={v('charging_current') ?? ''} disabled={busy} onchange={(e) => order('charging_current', e.currentTarget.value, 'salon.voiture.act_intensite')}>
              {#if v('charging_current') == null}<option value="">—</option>{/if}
              {#each ['100', '90', '60'] as c (c)}<option value={c}>{c} %</option>{/each}
            </select>
          </label>
        {/if}
        {#if typeof v('charge_remaining') === 'number' && charging}
          <div class="row"><span>{label('charge_remaining')}</span><b class="num">{t('salon.voiture.minutes', { n: num(v('charge_remaining')) })}</b></div>
        {/if}
        {#if has('battery_12v')}<div class="row"><span>{label('battery_12v')}</span><b class="num">{num(v('battery_12v'))} %</b></div>{/if}
        {#if has('battery_health')}<div class="row"><span>{label('battery_health')}</span><b class="num">{num(v('battery_health'))} %</b></div>{/if}
      </div>
    </details>
  {/if}

  <!-- What is open, the tyres, the warnings -->
  <div class="state">
    {#if reportsOpenings(d?.points ?? [])}
      <p>
        <Icon name={open.length ? 'door-open' : 'door-closed'} size={16} />
        {open.length ? t('salon.voiture.ouvert', { liste: open.map(label).join(', ') }) : t('salon.voiture.tout_ferme')}
      </p>
    {/if}
    {#if TYRES.some(has)}
      <p class="tyres">
        <span class="muted">{t('salon.voiture.pneus')}</span>
        {#each TYRES.filter(has) as k (k)}<span class="num" title={label(k)}>{typeof v(k) === 'number' ? `${num(v(k), 1)} bar` : '—'}</span>{/each}
        {#if v('tyre_warning') === true}<span class="chip alert">{label('tyre_warning')}</span>{/if}
      </p>
    {:else if v('tyre_warning') === true}
      <p><span class="chip alert">{label('tyre_warning')}</span></p>
    {/if}
    {#if warnings}<p class="warn"><Icon name="warning" size={16} />{warnings}</p>{/if}
    {#if located}
      <p>
        <Icon name="map" size={16} />{t('salon.voiture.garee', { quand: since(id, 'latitude') ? relative(since(id, 'latitude'), home.now) : '—' })}
        <a href="#/carte">{t('salon.voiture.voir_carte')}</a>
      </p>
    {/if}
  </div>

  {#if has('schedule')}<CarSchedule {id} {busy} />{/if}
  {#if has('driving_days') || has('driving_summary') || has('trips_month') || has('trips_today')}<CarTrips {id} />{/if}
</section>

<style>
  .car {
    display: grid;
    gap: 16px;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }

  .logo {
    width: 44px;
    height: 44px;
    border-radius: 14px;
    display: grid;
    place-items: center;
    background: var(--surface-2);
    color: var(--ink-2);
  }

  [data-state='charging'] .logo {
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .title {
    display: grid;
    flex: 1;
    min-width: 0;
  }

  .title h2 {
    font-size: 18px;
    font-weight: 700;
  }

  .title .muted {
    font-size: 13px;
  }

  .glance {
    display: flex;
    flex-wrap: wrap;
    gap: 12px 28px;
    align-items: end;
  }

  .gauge {
    display: grid;
    gap: 4px;
    min-width: 160px;
    flex: 1;
  }

  .fact {
    display: grid;
    gap: 4px;
  }

  .glance small {
    color: var(--ink-3);
    font-size: 12px;
    font-weight: 600;
  }

  .glance strong {
    font-size: 26px;
    font-weight: 300;
    letter-spacing: -0.02em;
  }

  .bar {
    height: 10px;
    border-radius: 999px;
    background: var(--surface-2);
    overflow: hidden;
  }

  .bar i {
    display: block;
    height: 100%;
    border-radius: 999px;
    background: var(--good);
    transition: width 0.8s var(--ease);
  }

  [data-state='charging'] .bar i {
    background: var(--warm);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .controls {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    align-items: center;
  }

  .act {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    border: 0;
    border-radius: 999px;
    padding: 10px 18px;
    font: inherit;
    font-weight: 650;
    background: var(--surface-2);
    color: var(--ink);
    cursor: pointer;
  }

  .act:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .act.going {
    opacity: 1;
    box-shadow: inset 0 0 0 2px var(--cool);
  }

  .order {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 14px;
    font-weight: 600;
    padding: 8px 12px;
    border-radius: var(--r-sm);
    background: var(--surface-2);
  }

  .order[data-state='done'] {
    background: var(--good-soft);
    color: var(--good);
  }

  .order[data-state='failed'],
  .order[data-state='no_answer'],
  .order[data-state='refused'] {
    background: var(--alert-soft);
    color: var(--alert);
  }

  .spin {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid var(--cool);
    border-right-color: transparent;
    animation: spin 0.9s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .act.lit {
    background: var(--warm);
    color: var(--on-warm);
  }

  .check {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    font-size: 14px;
  }

  .note {
    margin: 0;
    font-size: 12px;
    flex-basis: 100%;
  }

  .block {
    border-radius: var(--r-md);
    background: var(--surface-2);
    padding: 10px 14px;
  }

  .block summary {
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 650;
    flex-wrap: wrap;
  }

  .block summary .muted {
    font-weight: 500;
    font-size: 13px;
  }

  .rows {
    display: grid;
    gap: 8px;
    margin-top: 12px;
  }

  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    font-size: 14px;
  }

  .row select {
    font: inherit;
    padding: 6px 8px;
    border-radius: var(--r-sm);
    border: 1px solid var(--line, var(--surface-3));
    background: var(--surface);
    color: var(--ink);
  }

  .stepper {
    display: inline-flex;
    align-items: center;
    gap: 10px;
  }

  .stepper button {
    width: 34px;
    height: 34px;
    border: 0;
    border-radius: 50%;
    background: var(--surface);
    color: var(--ink);
    font-size: 18px;
    cursor: pointer;
  }

  .state {
    display: grid;
    gap: 8px;
  }

  .state p {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 14px;
  }

  .tyres .num {
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--surface-2);
  }

  .warn {
    color: var(--alert);
  }
</style>
