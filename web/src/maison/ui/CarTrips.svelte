<script>
  import { value, since, num, relative, home, act, nameOf } from '../lib/home.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { parsed, per100 } from '../lib/car.js';
  import Icon from './Icon.svelte';

  /** Everything Hyundai's history gives, read only (read every 6 hours):
   *  the sum and the average of a day driven, month by month, day by day,
   *  this month's and today's trips. A touch on a day asks Hyundai for its
   *  trips (one call, then). The car's logbook will be its own page. */
  let { id } = $props();

  const v = (k) => value(id, k);
  const summary = $derived(parsed(v('driving_summary')));
  const months = $derived(parsed(v('driving_months'), []).slice().reverse());
  const days = $derived(parsed(v('driving_days'), []).slice().reverse());
  const month = $derived(parsed(v('trips_month')));
  const today = $derived(parsed(v('trips_today')));
  const asked = $derived(parsed(v('trips_day')));
  const read = $derived(since(id, 'trips_month') ?? since(id, 'driving_days') ?? since(id, 'driving_summary'));
  /** Trips per day of this month, by date. */
  const counts = $derived(Object.fromEntries((month?.days ?? []).map((d) => [d.date, d.trips])));
  const canAsk = $derived(value(id, 'trips_month') != null);

  let open = $state(null);
  let loading = $state(null);
  async function ask(date) {
    if (open === date) {
      open = null;
      return;
    }
    open = date;
    if (asked?.date === date) return;
    loading = date;
    await act(`${id}/trips_day`, date, t('salon.voiture.trajets.act', { nom: nameOf(id) }));
    loading = null;
  }

  const day = (iso) => new Date(`${iso}T12:00:00`).toLocaleDateString(locale(), { weekday: 'short', day: 'numeric', month: 'short' });
  const monthName = (ym) => new Date(`${ym}-15T12:00:00`).toLocaleDateString(locale(), { month: 'long', year: 'numeric' });
  const hours = (m) => (typeof m === 'number' ? `${Math.floor(m / 60)} h ${String(Math.round(m % 60)).padStart(2, '0')}` : '—');
  const kwh = (x) => (typeof x === 'number' ? `${num(x, 1)} kWh` : '—');
  const PARTS = ['motor_kwh', 'climate_kwh', 'electronics_kwh', 'battery_care_kwh', 'regen_kwh'];
</script>

{#snippet energy(row)}
  <span><small>{t('salon.voiture.trajets.distance')}</small><b class="num">{num(row.km)} km</b></span>
  <span><small>{t('salon.voiture.trajets.energie')}</small><b class="num">{kwh(row.kwh)}</b></span>
  <span><small>kWh/100 km</small><b class="num">{num(per100(row), 1)}</b></span>
  {#each PARTS as part (part)}
    <span><small>{t(`salon.voiture.trajets.${part}`)}</small><b class="num">{kwh(row[part])}</b></span>
  {/each}
{/snippet}

{#snippet tripsTable(trips, total)}
  {#if trips.length}
    <table>
      <thead>
        <tr>
          <th>{t('salon.voiture.trajets.depart')}</th><th>{t('salon.voiture.trajets.fin')}</th><th>{t('salon.voiture.trajets.distance')}</th>
          <th>{t('salon.voiture.trajets.conduite')}</th><th>{t('salon.voiture.trajets.arret')}</th><th>{t('salon.voiture.trajets.moyenne')}</th><th>{t('salon.voiture.trajets.maxi')}</th>
        </tr>
      </thead>
      <tbody>
        {#each trips as trip, i (i)}
          <tr>
            <td>{trip.time}</td><td title={t('salon.voiture.trajets.fin_estimee')}>{trip.end ? `≈ ${trip.end}` : '—'}</td><td class="num">{num(trip.km, 1)} km</td>
            <td class="num">{num(trip.drive_min)} min</td><td class="num">{num(trip.idle_min)} min</td><td class="num">{num(trip.avg_kmh)} km/h</td><td class="num">{num(trip.max_kmh)} km/h</td>
          </tr>
        {/each}
        {#if total}
          <tr class="sum">
            <td colspan="2">{t('salon.voiture.trajets.total_jour')}</td><td class="num">{num(total.km, 1)} km</td>
            <td class="num">{num(total.drive_min)} min</td><td class="num">{num(total.idle_min)} min</td><td class="num">{num(total.avg_kmh)} km/h</td><td class="num">{num(total.max_kmh)} km/h</td>
          </tr>
        {/if}
      </tbody>
    </table>
  {:else}
    <p class="muted">{t('salon.voiture.trajets.aucun_trajet')}</p>
  {/if}
{/snippet}

<details class="block">
  <summary><Icon name="history" size={16} />{t('salon.voiture.trajets.titre')}{#if read}<span class="muted"> · {t('salon.voiture.trajets.lu', { quand: relative(read, home.now) })}</span>{/if}</summary>
  <div class="content">
    {#if summary?.total}
      <h3>{summary.from && summary.to ? t('salon.voiture.trajets.cumul_de', { de: monthName(summary.from), a: monthName(summary.to) }) : t('salon.voiture.trajets.cumul')}</h3>
      <div class="facts">{@render energy(summary.total)}</div>
    {/if}
    {#if summary?.average_day}
      <h3>{t('salon.voiture.trajets.moyenne_jour')}</h3>
      <div class="facts">{@render energy(summary.average_day)}</div>
    {/if}

    {#if month}
      <h3>{t('salon.voiture.trajets.mois')}</h3>
      <div class="facts">
        <span><small>{t('salon.voiture.trajets.distance')}</small><b class="num">{num(month.km)} km</b></span>
        <span><small>{t('salon.voiture.trajets.conduite')}</small><b class="num">{hours(month.drive_min)}</b></span>
        <span><small>{t('salon.voiture.trajets.arret')}</small><b class="num">{hours(month.idle_min)}</b></span>
        <span><small>{t('salon.voiture.trajets.moyenne')}</small><b class="num">{num(month.avg_kmh)} km/h</b></span>
        <span><small>{t('salon.voiture.trajets.maxi')}</small><b class="num">{num(month.max_kmh)} km/h</b></span>
        <span><small>{t('salon.voiture.trajets.jours_roules')}</small><b class="num">{num(month.days?.length ?? 0)}</b></span>
      </div>
    {/if}

    {#if today}
      <h3>{t('salon.voiture.trajets.aujourdhui')}</h3>
      {@render tripsTable(today.trips ?? [], today.day)}
    {/if}

    {#if days.length}
      <h3>{t('salon.voiture.trajets.jours')}</h3>
      {#if canAsk}<p class="muted note">{t('salon.voiture.trajets.toucher_jour')}</p>{/if}
      <table class="days">
        <thead>
          <tr>
            <th>{t('salon.voiture.trajets.jour')}</th><th>{t('salon.voiture.trajets.distance')}</th><th>{t('salon.voiture.trajets.energie')}</th><th>kWh/100 km</th>
            {#each PARTS as part (part)}<th>{t(`salon.voiture.trajets.${part}`)}</th>{/each}
            <th>{t('salon.voiture.trajets.trajets')}</th>
          </tr>
        </thead>
        <tbody>
          {#each days as row (row.date)}
            <tr class:open={open === row.date}>
              <td>
                {#if canAsk}
                  <button class="day" aria-expanded={open === row.date} onclick={() => ask(row.date)}><Icon name={open === row.date ? 'chevron-down' : 'chevron-right'} size={14} />{day(row.date)}</button>
                {:else}{day(row.date)}{/if}
              </td>
              <td class="num">{num(row.km)} km</td><td class="num">{kwh(row.kwh)}</td><td class="num">{num(per100(row), 1)}</td>
              {#each PARTS as part (part)}<td class="num">{kwh(row[part])}</td>{/each}
              <td class="num">{counts[row.date] != null ? num(counts[row.date]) : ''}</td>
            </tr>
            {#if open === row.date}
              <tr class="detail">
                <td colspan={PARTS.length + 5}>
                  {#if loading === row.date}
                    <p class="muted">{t('salon.voiture.trajets.chargement')}</p>
                  {:else if asked?.date === row.date}
                    {@render tripsTable(asked.trips ?? [], asked.day)}
                  {:else}
                    <p class="muted">{t('salon.voiture.trajets.pas_de_reponse')}</p>
                  {/if}
                </td>
              </tr>
            {/if}
          {/each}
        </tbody>
      </table>
    {/if}

    {#if months.length}
      <h3>{t('salon.voiture.trajets.par_mois')}</h3>
      <table>
        <thead>
          <tr>
            <th>{t('salon.voiture.trajets.mois_col')}</th><th>{t('salon.voiture.trajets.distance')}</th><th>{t('salon.voiture.trajets.energie')}</th><th>kWh/100 km</th>
            {#each PARTS as part (part)}<th>{t(`salon.voiture.trajets.${part}`)}</th>{/each}
          </tr>
        </thead>
        <tbody>
          {#each months as row (row.month)}
            <tr>
              <td>{monthName(row.month)}</td><td class="num">{num(row.km)} km</td><td class="num">{kwh(row.kwh)}</td><td class="num">{num(per100(row), 1)}</td>
              {#each PARTS as part (part)}<td class="num">{kwh(row[part])}</td>{/each}
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    <p class="muted note">{t('salon.voiture.trajets.aide')}</p>
  </div>
</details>

<style>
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

  .content {
    display: grid;
    gap: 10px;
    margin-top: 12px;
    overflow-x: auto;
  }

  h3 {
    margin: 6px 0 0;
    font-size: 14px;
    font-weight: 650;
    color: var(--ink-2);
  }

  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 24px;
  }

  .facts span {
    display: grid;
    gap: 2px;
  }

  .facts small {
    color: var(--ink-3);
    font-size: 12px;
    font-weight: 600;
  }

  .facts b {
    font-size: 16px;
    font-weight: 650;
  }

  table {
    border-collapse: collapse;
    font-size: 13px;
    width: 100%;
  }

  th,
  td {
    text-align: left;
    padding: 4px 8px;
    border-bottom: 1px solid var(--surface-3);
    white-space: nowrap;
  }

  th {
    color: var(--ink-3);
    font-weight: 600;
  }

  td :global(svg) {
    display: inline-block;
    vertical-align: -2px;
    margin-right: 4px;
  }

  tr.open {
    background: var(--surface);
  }

  .day {
    border: 0;
    background: none;
    padding: 0;
    font: inherit;
    color: var(--ink);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
  }

  tr.detail > td {
    background: var(--surface);
    padding: 8px 12px 12px;
  }

  tr.sum td {
    font-weight: 650;
  }

  .note {
    margin: 0;
    font-size: 12px;
  }
</style>
